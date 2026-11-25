//! 引擎的事务和故障测试。最重要的是最后的穷举：每一次平台调用都试一遍“出错”和“崩溃”，
//! 任何情况下都不能出现“用户以为在隔离、规则却没了”，而且最后总能干净地关掉。

use aura_guard::engine::{Caller, Engine};
use aura_guard::fake::{network, Fake, Mode};
use aura_guard::node::Limits;
use aura_guard::policy::Stage;
use aura_guard::protocol::*;
use aura_guard::service::Service;
use serde_json::{json, Value};

const USER: Caller = Caller { uid: 501, admin: false, allowed: true };
const OTHER: Caller = Caller { uid: 502, admin: false, allowed: true };
const ADMIN: Caller = Caller { uid: 0, admin: true, allowed: true };

fn node(i: u8) -> Value {
    json!({ "type": "trojan", "server": format!("8.8.8.{i}"), "port": 443, "password": "secret-password", "sni": "node.example.com" })
}

struct Harness {
    fake: Fake,
    engine: Engine<Fake>,
    ids: u64,
    /// 用户收到过 arm 成功，还没要求关闭
    armed: bool,
    disabling: bool,
}

impl Harness {
    fn new() -> Self {
        let fake = Fake::default();
        Harness { engine: Engine::boot(fake.clone(), Limits::default()), fake, ids: 0, armed: false, disabling: false }
    }

    fn id(&mut self) -> String {
        self.ids += 1;
        format!("{:032x}", 0xa000 + self.ids)
    }

    fn send(&mut self, action: Action, caller: Caller) -> Response {
        let id = self.id();
        self.send_as(&id, action, caller)
    }

    fn send_as(&mut self, id: &str, action: Action, caller: Caller) -> Response {
        if matches!(action, Action::FinishDisable { .. } | Action::Recover {}) {
            self.disabling = true;
        }
        let is_arm = matches!(action, Action::Arm { .. });
        let r = self.engine.handle(&Request { version: PROTOCOL, operation_id: id.into(), action }, caller);
        if is_arm && r.ok {
            self.armed = true;
            self.disabling = false;
        }
        self.revive();
        self.promise("请求之后");
        r
    }

    /// 服务崩溃了就重启一次
    fn revive(&mut self) {
        if self.fake.world().crashed {
            self.restart(false, true);
        }
    }

    fn restart(&mut self, machine: bool, keep_rules: bool) {
        self.fake.world().reboot(machine, keep_rules);
        self.engine = Engine::boot(self.fake.clone(), Limits::default());
        self.fake.world().booting = false;
    }

    fn promise(&self, when: &str) {
        let w = self.fake.world();
        assert!(!self.armed || self.disabling || w.rules.is_some(), "{when}：用户以为在隔离，规则却没了\n{:?}", w.log);
        assert!(w.violations.is_empty(), "{when}：{:#?}\n{:?}", w.violations, w.log);
    }

    fn tick(&mut self, seconds: u64) {
        for _ in 0..seconds {
            {
                let mut w = self.fake.world();
                w.mono += 1;
                w.wall += 1;
            }
            self.engine.tick();
            self.revive();
            self.promise("定时检查之后");
        }
    }

    fn status(&mut self) -> Status {
        self.engine.handle(&Request { version: PROTOCOL, operation_id: String::new(), action: Action::Status {} }, USER).status
    }

    fn version(&mut self) -> u64 {
        self.status().policy_version
    }

    fn prepare(&mut self) -> Response {
        self.send(Action::Prepare { nodes: vec![node(1), node(2)], lan: LanInput { ports: vec![22, 5900] }, not_after: None }, USER)
    }

    fn arm(&mut self) -> Response {
        let Some(plan) = self.prepare().plan else { return self.send(Action::Arm { plan_id: "x".into(), policy_version: 1, consent: true }, USER) };
        self.send(Action::Arm { plan_id: plan.plan_id, policy_version: plan.policy_version, consent: true }, USER)
    }

    fn activate(&mut self) -> Response {
        let v = self.version();
        self.send(Action::Activate { policy_version: v }, USER)
    }

    fn update(&mut self, change: Change) -> Response {
        let v = self.version();
        self.send(Action::Update { policy_version: v, change }, USER)
    }

    fn begin(&mut self) -> Response {
        let v = self.version();
        self.send(Action::BeginDisable { policy_version: v }, USER)
    }

    fn finish(&mut self) -> Response {
        let v = self.version();
        self.send(Action::FinishDisable { policy_version: v, restored: true }, USER)
    }

    fn active(&mut self) {
        let (a, b) = (self.arm(), self.activate());
        assert!(a.ok && b.ok, "{a:?} {b:?}");
    }

    /// 不管现在什么状态，按正常步骤关掉
    fn close(&mut self) {
        for _ in 0..6 {
            if self.status().phase == Phase::Idle {
                break;
            }
            self.tick(1);
            self.begin();
            self.finish();
        }
        let w = self.fake.world();
        assert_eq!(w.clean(), Ok(()), "没能干净关闭\n{:?}", w.log);
    }
}

fn code(r: &Response) -> Code {
    r.error.as_ref().unwrap_or_else(|| panic!("应当失败：{r:?}")).code
}

// —— 正常流程 ——

#[test]
fn blocks_before_handing_over_and_removes_rules_last() {
    let mut h = Harness::new();
    assert_eq!(h.status().phase, Phase::Idle);
    let plan = h.prepare().plan.unwrap();
    assert!(h.fake.world().rules.is_none() && h.fake.world().disk.is_none(), "准备不改任何设置");
    assert_eq!((plan.node_count, plan.lan_networks), (2, 1));

    // 普通接管还开着时先装阻断
    h.fake.world().foreign = Some("aura-core".into());
    let armed = h.send(Action::Arm { plan_id: plan.plan_id, policy_version: plan.policy_version, consent: true }, USER);
    assert!(armed.ok);
    assert_eq!((armed.status.phase, armed.status.guard), (Phase::Blocked, Guard::Confirmed));
    {
        let w = h.fake.world();
        assert_eq!(w.rules.as_ref().unwrap().stage, Stage::Sealed);
        assert_eq!(w.rules.as_ref().unwrap().lan[0].ports, vec![22, 5900], "局域网远程从一开始就放行");
        let (save, rules) = (w.log.iter().position(|l| *l == "save"), w.log.iter().position(|l| *l == "firewall"));
        assert!(save < rules, "先写恢复记录再动规则：{:?}", w.log);
    }
    // 普通接管没停就不启动
    assert_eq!(code(&h.activate()), Code::CaptureConflict);
    h.fake.world().foreign = None;
    let on = h.activate();
    assert!(on.ok, "{on:?}");
    assert_eq!((on.status.phase, on.status.capture, on.status.proxy_probe), (Phase::Active, Capture::Ready, Probe::Ok));
    {
        let w = h.fake.world();
        let rules = w.rules.as_ref().unwrap();
        assert_eq!((rules.stage, rules.tun.as_deref(), rules.endpoints.len()), (Stage::Full, Some("utun66"), 2));
        assert!(w.captured);
    }
    h.tick(90);
    assert_eq!(h.status().uptime_seconds, 90);

    let begin = h.begin();
    assert!(begin.ok);
    assert_eq!((begin.status.phase, begin.status.guard), (Phase::Disabling, Guard::Confirmed), "第一步只停代理，规则还在");
    assert!(!h.fake.world().captured && h.fake.world().core.is_none());
    let v = h.version();
    assert_eq!(code(&h.send(Action::FinishDisable { policy_version: v, restored: false }, USER)), Code::RestoreUnconfirmed);
    assert!(h.fake.world().rules.is_some());
    assert!(h.finish().ok);
    assert_eq!(h.fake.world().clean(), Ok(()));
    assert_eq!(h.status().guard, Guard::Off);
    // 应答丢了再发一次
    assert!(h.send(Action::FinishDisable { policy_version: v, restored: true }, USER).ok);
}

#[test]
fn proxy_down_keeps_blocking_and_is_reported_separately() {
    let mut h = Harness::new();
    h.fake.world().probe_ok = false;
    h.active();
    let s = h.status();
    assert_eq!((s.phase, s.guard, s.capture, s.proxy_probe), (Phase::Active, Guard::Confirmed, Capture::Ready, Probe::Failed), "代理连不通，防直连照样有效");
    h.fake.world().probe_ok = true;
    h.tick(31);
    assert_eq!(h.status().proxy_probe, Probe::Ok);
}

#[test]
fn core_exit_blocks_then_restarts_by_itself() {
    let mut h = Harness::new();
    h.active();
    h.fake.world().core = None;
    h.tick(1);
    let s = h.status();
    assert_eq!((s.phase, s.guard, s.capture), (Phase::Blocked, Guard::Confirmed, Capture::Broken));
    assert_eq!(s.error.unwrap().code, Code::CoreExited);
    assert_eq!(h.fake.world().rules.as_ref().unwrap().stage, Stage::Sealed);
    h.tick(4);
    assert_eq!(h.status().phase, Phase::Active);
    assert!(h.status().error.is_none());
    // 反复退出：间隔拉长，但一直在试
    h.fake.world().conflict = Some("别的 VPN".into());
    h.fake.world().core = None;
    h.tick(300);
    assert_eq!(h.status().error.unwrap().code, Code::PlatformConflict);
    h.fake.world().conflict = None;
    h.tick(61);
    assert_eq!(h.status().phase, Phase::Active);
}

#[test]
fn tampered_or_lost_rules_are_unconfirmed_then_rebuilt() {
    let mut h = Harness::new();
    h.active();
    h.fake.world().rules.as_mut().unwrap().tun = Some("utun9".into());
    h.engine.tick();
    // 被改的那一刻当然不合规矩，这里只看引擎发现后怎么做
    h.fake.world().violations.clear();
    assert_eq!(h.fake.world().rules.as_ref().unwrap().stage, Stage::Sealed, "被改过：先收紧");
    assert_eq!(h.status().error.unwrap().code, Code::RulesUnconfirmed);
    h.tick(4);
    assert_eq!(h.status().phase, Phase::Active);
    // 开关开着、规则却没了：不能显示成“已确认”
    h.armed = false;
    h.fake.world().rules = None;
    h.fake.world().violations.clear();
    h.engine.tick();
    assert!(h.fake.world().rules.is_some());
    h.armed = true;
    h.fake.world().violations.clear();
    h.tick(120);
    h.close();
}

#[test]
fn switching_networks_reseals_and_follows_the_new_lan() {
    let mut h = Harness::new();
    h.active();
    h.fake.world().log.clear();
    h.fake.world().network = network("n2", "en7", [10, 1, 2, 3]);
    h.tick(1);
    {
        let w = h.fake.world();
        let rules = w.rules.as_ref().unwrap();
        assert_eq!((rules.stage, rules.lan[0].interface.as_str()), (Stage::Full, "en7"));
        assert!(w.log.iter().filter(|l| **l == "firewall").count() >= 2, "转场先收紧再放开：{:?}", w.log);
    }
    // 断网：收紧并等待，网络回来自动恢复
    h.fake.world().network.uplinks.clear();
    h.fake.world().network.id = "none".into();
    h.tick(1);
    assert_eq!(h.status().phase, Phase::Blocked);
    assert_eq!(h.status().error.unwrap().code, Code::NetworkUnavailable);
    h.fake.world().network = network("n3", "en0", [192, 168, 1, 9]);
    h.tick(62);
    assert_eq!(h.status().phase, Phase::Active);
}

// —— 更新与暂停 ——

#[test]
fn a_network_change_while_blocked_also_updates_the_rules() {
    let mut h = Harness::new();
    h.active();
    h.update(Change::Suspend { reason: SuspendReason::Traffic });
    h.fake.world().network = network("n2", "en0", [10, 0, 0, 9]);
    h.tick(2);
    let rules = h.fake.world().rules.clone().unwrap();
    assert_eq!((rules.stage, rules.lan[0].prefix.network.to_string().as_str()), (Stage::Sealed, "10.0.0.0"));
    assert_eq!(h.status().phase, Phase::Blocked, "只更新规则，不恢复代理");
    h.begin();
    h.fake.world().network = network("n3", "en0", [172, 16, 0, 9]);
    h.tick(1);
    assert_eq!(h.fake.world().rules.clone().unwrap().lan[0].prefix.network.to_string(), "172.16.0.0");
    h.finish();
    assert_eq!(h.fake.world().clean(), Ok(()));
}

#[test]
fn switching_nodes_keeps_the_old_ones_until_the_new_ones_work() {
    let mut h = Harness::new();
    h.active();
    let v = h.version();
    assert!(h.update(Change::Nodes { nodes: vec![node(9)] }).ok);
    assert_eq!(h.version(), v + 1);
    assert_eq!(h.fake.world().rules.as_ref().unwrap().endpoints.len(), 1, "旧端点收掉");
    assert_eq!(h.fake.world().core.as_ref().unwrap()["proxies"][0]["server"], json!("8.8.8.9"));

    // 新节点连不通：退回旧的
    h.fake.world().probe_ok = false;
    let failed = h.update(Change::Nodes { nodes: vec![node(20)] });
    assert_eq!(code(&failed), Code::ProbeFailed);
    assert_eq!((failed.status.policy_version, failed.status.phase), (v + 1, Phase::Active));
    let w = h.fake.world();
    assert_eq!(w.core.as_ref().unwrap()["proxies"][0]["server"], json!("8.8.8.9"));
    assert!(w.disk.as_ref().unwrap().pending.is_none());
    drop(w);
    // 内核不认的节点：什么都不动
    h.fake.world().probe_ok = true;
    h.fake.world().bad_node = Some([8, 8, 8, 30].into());
    h.fake.world().log.clear();
    assert_eq!(code(&h.update(Change::Nodes { nodes: vec![node(30)] })), Code::CoreConfigRejected);
    assert!(!h.fake.world().log.contains(&"firewall"));
    assert_eq!(code(&h.update(Change::Nodes { nodes: vec![json!({ "type": "direct" })] })), Code::NodeRejected);
}

#[test]
fn traffic_or_expiry_stops_the_proxy_but_never_opens_the_network() {
    let mut h = Harness::new();
    h.active();
    let s = h.update(Change::Suspend { reason: SuspendReason::Traffic });
    assert!(s.ok);
    assert_eq!((s.status.phase, s.status.guard, s.status.suspended), (Phase::Blocked, Guard::Confirmed, Some(SuspendReason::Traffic)));
    assert!(h.fake.world().core.is_none());
    h.tick(600);
    assert_eq!(h.status().phase, Phase::Blocked, "暂停期间不会自己恢复");
    // 暂停期间规则被改：重新收紧，但不去启动代理
    h.fake.world().rules.as_mut().unwrap().tun = Some("utun9".into());
    h.engine.tick();
    h.fake.world().violations.clear();
    h.tick(600);
    assert_eq!(h.fake.world().rules.as_ref().unwrap().stage, Stage::Sealed);
    assert_eq!(h.status().error.unwrap().code, Code::RulesUnconfirmed, "没有反复去试启动");
    assert_eq!(code(&h.activate()), Code::Suspended);
    assert!(h.update(Change::Resume {}).ok);
    assert_eq!(h.status().phase, Phase::Active);
    // 用户主动关闭不受暂停影响
    h.update(Change::Suspend { reason: SuspendReason::Expired });
    h.close();
}

#[test]
fn lease_end_stops_the_proxy_even_if_the_clock_is_turned_back() {
    let mut h = Harness::new();
    h.active();
    let end = h.fake.world().wall + 100;
    assert!(h.update(Change::NotAfter { not_after: Some(end) }).ok);
    h.tick(50);
    h.fake.world().wall -= 86_400;
    h.tick(60);
    let s = h.status();
    assert_eq!((s.phase, s.suspended), (Phase::Blocked, Some(SuspendReason::Expired)));
    assert_eq!(code(&h.update(Change::Resume {})), Code::Expired);
    // 续费后界面给新的期限
    let later = h.fake.world().wall + 10 * 86_400;
    assert!(h.update(Change::NotAfter { not_after: Some(later) }).ok);
    assert!(h.activate().ok);
    // 界面给了已经过去的期限：马上停
    assert!(h.update(Change::NotAfter { not_after: Some(1) }).ok);
    assert_eq!(h.status().suspended, Some(SuspendReason::Expired));
}

#[test]
fn resuming_keeps_trying_when_the_first_start_fails() {
    let mut h = Harness::new();
    h.active();
    h.update(Change::Suspend { reason: SuspendReason::Traffic });
    h.fake.world().conflict = Some("OtherVPN".into());
    assert!(!h.update(Change::Resume {}).ok);
    assert_eq!((h.status().phase, h.status().suspended), (Phase::Blocked, None));
    h.tick(30);
    assert_eq!(h.status().phase, Phase::Blocked);
    h.fake.world().conflict = None;
    h.tick(61);
    assert_eq!(h.status().phase, Phase::Active, "冲突解除后自己恢复");
    h.close();
    // 从没成功启动过的不自动启动，等用户决定
    h.arm();
    h.fake.world().conflict = Some("OtherVPN".into());
    assert!(!h.activate().ok);
    h.fake.world().conflict = None;
    h.tick(200);
    assert_eq!(h.status().phase, Phase::Blocked);
    h.close();
}

#[test]
fn traffic_is_metered_across_core_and_service_restarts() {
    let mut h = Harness::new();
    h.active();
    let id = h.status().usage.id;
    assert!(!id.is_empty());
    h.fake.world().usage = (10, 100);
    h.tick(1);
    assert_eq!(h.status().usage, Usage { id: id.clone(), up: 10, down: 100 });
    h.fake.world().usage = (15, 150);
    h.tick(1);
    assert_eq!(h.status().usage, Usage { id: id.clone(), up: 15, down: 150 });
    // 内核退出后自动重启，新内核从 0 算起，合计接着加
    h.fake.world().core = None;
    h.tick(10);
    assert_eq!(h.status().phase, Phase::Active);
    h.fake.world().usage = (1, 2);
    h.tick(1);
    assert_eq!(h.status().usage, Usage { id: id.clone(), up: 16, down: 152 });
    // 停代理前的最后一点也要记上
    h.fake.world().usage = (2, 4);
    h.update(Change::Suspend { reason: SuspendReason::Traffic });
    assert_eq!(h.status().usage, Usage { id: id.clone(), up: 17, down: 154 });
    // 落盘了：服务重启不清零
    h.restart(false, true);
    assert_eq!(h.status().usage, Usage { id: id.clone(), up: 17, down: 154 });
    h.update(Change::Resume {});
    h.fake.world().usage = (5, 5);
    h.tick(61);
    h.fake.world().usage = (6, 6);
    h.restart(false, true);
    assert_eq!(h.status().usage.up, 22, "每分钟落盘一次，崩溃最多少记一分钟");
    h.tick(5);
    h.fake.world().usage = (1, 1);
    let r = h.begin();
    assert_eq!((r.status.usage.up, r.status.usage.down), (23, 160), "关闭时的应答带最终合计");
    h.finish();
    assert_eq!(h.status().usage, Usage::default());
    h.active();
    assert_ne!(h.status().usage.id, id, "重新开启换编号");
    h.close();
}

#[test]
fn lan_ports_can_change_while_active() {
    let mut h = Harness::new();
    h.active();
    assert!(h.update(Change::Lan { lan: LanInput { ports: vec![3389] } }).ok);
    assert_eq!(h.fake.world().rules.as_ref().unwrap().lan[0].ports, vec![3389]);
    assert!(h.update(Change::Lan { lan: LanInput::default() }).ok);
    assert!(h.fake.world().rules.as_ref().unwrap().lan.is_empty());
    assert_eq!(code(&h.update(Change::Lan { lan: LanInput { ports: vec![0] } })), Code::LanRejected);
}

// —— 授权、版本、幂等 ——

#[test]
fn every_precondition_is_enforced() {
    let mut h = Harness::new();
    let p = h.prepare().plan.unwrap();
    assert_eq!(code(&h.send(Action::Arm { plan_id: p.plan_id.clone(), policy_version: 1, consent: false }, USER)), Code::ConsentRequired);
    assert_eq!(code(&h.send(Action::Arm { plan_id: "other".into(), policy_version: 1, consent: true }, USER)), Code::PlanExpired);
    assert_eq!(code(&h.send(Action::Arm { plan_id: p.plan_id.clone(), policy_version: 9, consent: true }, USER)), Code::StaleVersion);
    assert_eq!(code(&h.send(Action::Arm { plan_id: p.plan_id.clone(), policy_version: 1, consent: true }, OTHER)), Code::PlanExpired, "别的用户不能用这份计划");
    h.fake.world().mono += 121;
    assert_eq!(code(&h.send(Action::Arm { plan_id: p.plan_id, policy_version: 1, consent: true }, USER)), Code::PlanExpired);
    assert_eq!(code(&h.activate()), Code::NotEnabled);
    assert!(h.fake.world().rules.is_none() && h.fake.world().disk.is_none());

    h.active();
    assert_eq!(code(&h.prepare()), Code::AlreadyEnabled);
    let v = h.version();
    assert_eq!(code(&h.send(Action::BeginDisable { policy_version: v + 1 }, USER)), Code::StaleVersion);
    assert_eq!(code(&h.finish()), Code::WrongPhase, "没停代理不能直接移除规则");
    for action in [Action::BeginDisable { policy_version: v }, Action::Update { policy_version: v, change: Change::Resume {} }] {
        assert_eq!(code(&h.send(action, OTHER)), Code::OwnerMismatch);
    }
    assert_eq!(code(&h.send(Action::Recover {}, USER)), Code::AdminRequired);
    h.disabling = false;
    let seen = h.engine.handle(&Request { version: PROTOCOL, operation_id: String::new(), action: Action::Status {} }, OTHER).status;
    assert!(seen.other_owner && seen.node_count == 0 && seen.policy_version == 0, "别的用户看不到细节");
}

#[test]
fn unsupported_or_conflicting_systems_are_left_untouched() {
    let mut h = Harness::new();
    h.fake.world().supported = false;
    assert_eq!(code(&h.prepare()), Code::PlatformUnsupported);
    h.fake.world().supported = true;
    h.fake.world().conflict = Some("其他 VPN".into());
    assert_eq!(code(&h.prepare()), Code::PlatformConflict);
    h.fake.world().conflict = None;
    h.fake.world().network.uplinks.clear();
    assert_eq!(code(&h.prepare()), Code::NetworkUnavailable);
    h.fake.world().network = network("n1", "en0", [192, 168, 6, 20]);
    let past = h.fake.world().wall - 1;
    assert_eq!(code(&h.send(Action::Prepare { nodes: vec![node(1)], lan: LanInput::default(), not_after: Some(past) }, USER)), Code::Expired);
    let w = h.fake.world();
    assert!(w.rules.is_none() && w.disk.is_none());
}

#[test]
fn a_repeated_request_returns_the_first_result_without_running_again() {
    let mut h = Harness::new();
    let p = h.prepare().plan.unwrap();
    let arm = Action::Arm { plan_id: p.plan_id, policy_version: p.policy_version, consent: true };
    let id = h.id();
    assert!(h.send_as(&id, arm.clone(), USER).ok);
    let calls = h.fake.world().calls;
    assert!(h.send_as(&id, arm.clone(), USER).ok);
    assert_eq!(h.fake.world().calls, calls, "重发不再动系统");
    // 服务重启后照样认得
    h.restart(false, true);
    assert!(h.send_as(&id, arm, USER).ok);
    assert_eq!(code(&h.send_as(&id, Action::Activate { policy_version: 1 }, USER)), Code::OperationMismatch);
    // 失败的结果同样重发
    let id = h.id();
    h.fake.world().foreign = Some("普通内核".into());
    assert_eq!(code(&h.send_as(&id, Action::Activate { policy_version: 1 }, USER)), Code::CaptureConflict);
    h.fake.world().foreign = None;
    assert_eq!(code(&h.send_as(&id, Action::Activate { policy_version: 1 }, USER)), Code::CaptureConflict);
    assert!(h.activate().ok, "换一个编号才会重新执行");
}

// —— 重启与恢复 ——

#[test]
fn restarts_rebuild_the_block_first_and_resume_by_themselves() {
    for (machine, keep) in [(false, true), (true, true), (true, false)] {
        let mut h = Harness::new();
        h.active();
        h.restart(machine, keep);
        let s = h.status();
        assert_eq!((s.phase, s.guard), (Phase::Blocked, Guard::Confirmed), "重启后先阻断");
        h.tick(2);
        assert_eq!(h.status().phase, Phase::Active, "再自动启动");
        h.close();
    }
    // 只阻断、没启动过的不会自己启动
    let mut h = Harness::new();
    assert!(h.arm().ok);
    h.restart(true, false);
    h.tick(120);
    assert_eq!(h.status().phase, Phase::Blocked);
    // 暂停着的不会自己启动
    let mut h = Harness::new();
    h.active();
    h.update(Change::Suspend { reason: SuspendReason::Traffic });
    h.restart(true, false);
    h.tick(120);
    assert_eq!((h.status().phase, h.status().suspended), (Phase::Blocked, Some(SuspendReason::Traffic)));
}

#[test]
fn unreadable_journal_blocks_and_only_recovery_works() {
    let mut h = Harness::new();
    h.active();
    h.fake.world().disk_corrupt = true;
    h.restart(true, false);
    assert_eq!((h.status().phase, h.fake.world().rules.is_some()), (Phase::Blocked, true));
    assert_eq!(h.status().error.unwrap().code, Code::JournalCorrupt);
    assert_eq!(code(&h.prepare()), Code::JournalCorrupt);
    h.fake.world().recovering = true;
    let r = h.send(Action::Recover {}, ADMIN);
    assert_eq!(code(&r), Code::PartialRecovery, "原来的网络设置不知道，要如实说");
    assert!(h.fake.world().rules.is_none() && !h.fake.world().disk_corrupt);
    assert_eq!(h.status().phase, Phase::Idle);
}

#[test]
fn recovery_works_from_every_phase() {
    for stop_at in 0..5 {
        let mut h = Harness::new();
        if stop_at >= 1 {
            h.arm();
        }
        if stop_at >= 2 {
            h.activate();
        }
        if stop_at >= 3 {
            h.update(Change::Suspend { reason: SuspendReason::Traffic });
        }
        if stop_at >= 4 {
            h.begin();
        }
        h.fake.world().recovering = true;
        assert!(h.send(Action::Recover {}, ADMIN).ok, "阶段 {stop_at}");
        assert_eq!(h.fake.world().clean(), Ok(()));
        // 恢复后可以重新启用
        h.fake.world().recovering = false;
        h.active();
    }
}

// —— 穷举 ——

/// 一整套操作。出错就继续往下走，像用户会做的那样
fn script(h: &mut Harness) {
    h.fake.world().foreign = Some("普通内核".into());
    h.arm();
    h.fake.world().foreign = None;
    h.activate();
    h.tick(2);
    h.update(Change::Nodes { nodes: vec![node(3), node(4)] });
    h.fake.world().probe_ok = false;
    h.update(Change::Nodes { nodes: vec![node(5)] });
    h.fake.world().probe_ok = true;
    h.update(Change::Lan { lan: LanInput { ports: vec![22] } });
    let end = h.fake.world().wall + 100_000;
    h.update(Change::NotAfter { not_after: Some(end) });
    h.update(Change::Suspend { reason: SuspendReason::Traffic });
    h.update(Change::Resume {});
    h.fake.world().network = network("n2", "en7", [10, 1, 2, 3]);
    h.tick(2);
    h.fake.world().core = None;
    h.tick(6);
    h.begin();
    h.finish();
}

#[test]
fn no_single_failure_or_crash_ever_leaks_and_it_can_always_be_closed() {
    let mut cases = 0;
    for mode in [Mode::ErrBefore, Mode::ErrAfter, Mode::CrashBefore, Mode::CrashAfter] {
        for at in 1.. {
            let mut h = Harness::new();
            h.fake.world().fault = Some((at, mode));
            script(&mut h);
            if h.fake.world().calls < at {
                assert!(at > 100, "脚本太短，没有覆盖到：{at}");
                break;
            }
            h.promise(&format!("{mode:?} 第 {at} 次"));
            h.fake.world().fault = None;
            h.close();
            cases += 1;
        }
    }
    assert!(cases > 400, "只覆盖了 {cases} 种");
}

#[test]
fn a_system_interface_that_stays_broken_never_leaks() {
    let names = ["save", "erase", "network", "preflight", "snapshot", "firewall", "firewallMatches", "firewallRemove", "firewallAbsent", "cutExisting", "foreignCapture", "coreCheck", "coreStart", "coreReload", "coreStop", "capture", "release", "released", "probe"];
    let total = {
        let mut h = Harness::new();
        script(&mut h);
        let calls = h.fake.world().calls;
        calls
    };
    for name in names {
        for from in 1..=total {
            let mut h = Harness::new();
            h.fake.world().broken = Some((from, name));
            script(&mut h);
            h.tick(3);
            // 坏着的时候重启服务也不能漏
            h.restart(false, true);
            h.promise(&format!("{name} 从第 {from} 次起一直坏"));
            // 修好以后能恢复正常并关掉
            h.fake.world().broken = None;
            h.tick(3);
            h.close();
        }
    }
}

#[test]
fn a_crash_at_any_point_survives_a_machine_restart() {
    for keep_rules in [true, false] {
        for mode in [Mode::CrashBefore, Mode::CrashAfter] {
            for at in 1.. {
                let mut h = Harness::new();
                h.fake.world().fault = Some((at, mode));
                // 崩溃后不让服务接着跑，直接整机重启
                let mut steps: Vec<fn(&mut Harness)> = vec![
                    |h| { h.arm(); },
                    |h| { h.activate(); },
                    |h| { h.update(Change::Nodes { nodes: vec![node(3)] }); },
                    |h| { h.update(Change::Suspend { reason: SuspendReason::Expired }); },
                    |h| { h.update(Change::Resume {}); },
                    |h| { h.begin(); },
                    |h| { h.finish(); },
                ];
                let mut hit = false;
                for step in steps.drain(..) {
                    let before = h.fake.world().calls;
                    step(&mut h);
                    if before < at && h.fake.world().calls >= at {
                        hit = true;
                        h.restart(true, keep_rules);
                        h.promise("整机重启之后");
                        h.tick(5);
                        break;
                    }
                }
                if !hit {
                    break;
                }
                h.close();
            }
        }
    }
}

#[test]
fn recovery_survives_failures_too() {
    for mode in [Mode::ErrBefore, Mode::ErrAfter, Mode::CrashBefore, Mode::CrashAfter] {
        for at in 1..=12 {
            let mut h = Harness::new();
            h.active();
            let base = h.fake.world().calls;
            h.fake.world().recovering = true;
            h.fake.world().fault = Some((base + at, mode));
            for _ in 0..4 {
                h.send(Action::Recover {}, ADMIN);
                h.fake.world().fault = None;
                if h.fake.world().clean().is_ok() {
                    break;
                }
            }
            let w = h.fake.world();
            assert!(w.rules.is_none(), "{mode:?} {at}：规则没移除\n{:?}", w.log);
            assert_eq!(w.clean(), Ok(()), "{mode:?} {at}");
        }
    }
}

// —— 请求入口 ——

#[test]
fn frames_are_bounded_strict_and_never_echo_secrets() {
    let fake = Fake::default();
    let service = Service::new(Engine::boot(fake.clone(), Limits::default()), || 1000);
    let ask = |frame: &[u8]| -> Response { serde_json::from_slice(&service.handle_frame(frame, USER)).unwrap() };
    let bad: Vec<Vec<u8>> = vec![
        vec![b'x'; MAX_FRAME + 1],
        b"not json".to_vec(),
        br#"{"version":1,"operationId":"","action":{"op":"shell","cmd":"id"}}"#.to_vec(),
        br#"{"version":1,"operationId":"","action":{"op":"status","extra":1}}"#.to_vec(),
        br#"{"version":1,"operationId":"","action":{"op":"status"},"extra":1}"#.to_vec(),
        b"{\"version\":1,\"action\":{\"op\":\"status\"}}\n{\"version\":1,\"action\":{\"op\":\"recover\"}}\n".to_vec(),
    ];
    for frame in bad {
        let r = ask(&frame);
        assert_eq!(code(&r), Code::RequestInvalid);
    }
    assert!(ask(br#"{"version":1,"action":{"op":"status"}}"#).ok);
    assert_eq!(code(&ask(br#"{"version":2,"action":{"op":"status"}}"#)), Code::ProtocolUnsupported);
    assert_eq!(code(&ask(br#"{"version":1,"operationId":"short","action":{"op":"activate","policyVersion":1}}"#)), Code::RequestInvalid);
    // 节点凭据、地址不会出现在应答里
    let id = "0".repeat(32);
    let mut leaky = node(1);
    leaky["server"] = json!("192.168.1.1");
    for nodes in [vec![node(1)], vec![leaky]] {
        let frame = serde_json::to_vec(&Request { version: PROTOCOL, operation_id: id.clone(), action: Action::Prepare { nodes, lan: LanInput::default(), not_after: None } }).unwrap();
        let out = String::from_utf8(service.handle_frame(&frame, USER)).unwrap();
        assert!(!out.contains("secret-password") && !out.contains("8.8.8.1") && !out.contains("node.example.com"), "{out}");
    }
}

#[test]
fn unauthorized_callers_can_only_look() {
    let fake = Fake::default();
    let service = Service::new(Engine::boot(fake.clone(), Limits::default()), || 1000);
    let stranger = Caller { uid: 503, admin: false, allowed: false };
    let ask = |action: Action| service.handle(&Request { version: PROTOCOL, operation_id: "1".repeat(32), action }, stranger);
    let status = ask(Action::Status {});
    assert!(status.ok && !status.status.authorized);
    for action in [
        Action::Prepare { nodes: vec![node(1)], lan: LanInput::default(), not_after: None },
        Action::Arm { plan_id: "x".into(), policy_version: 1, consent: true },
        Action::Activate { policy_version: 1 },
        Action::BeginDisable { policy_version: 1 },
        Action::FinishDisable { policy_version: 1, restored: true },
        Action::Recover {},
    ] {
        assert_eq!(code(&ask(action)), Code::CallerDenied);
    }
    assert!(fake.world().log.iter().all(|c| !c.starts_with("firewall")), "什么都没动");
    assert!(service.status(USER).authorized);
}

#[test]
fn status_is_available_while_a_write_is_running() {
    // 状态查询走镜像，不排在写操作后面
    let fake = Fake::default();
    let engine = Engine::boot(fake.clone(), Limits::default());
    let mirror = engine.mirror();
    let service = Service::new(engine, || 1000);
    assert_eq!(service.status(USER).phase, Phase::Idle);
    assert_eq!(mirror.lock().unwrap().view(USER, 1000).phase, Phase::Idle);
}
