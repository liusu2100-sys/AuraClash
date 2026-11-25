//! 启停事务。
//!
//! 规矩：
//! - 动系统之前先写恢复记录，动完再改成下一阶段；任何时刻崩溃，重启后都能接着走或退回去。
//! - `arm` 返回成功之后，直到 `finishDisable` 或 `recover` 确认移除，规则一直在。中间任何失败只会收紧，不会放开。
//! - `arm` 没成功时普通网络还在用，这时失败就把规则撤干净；撤不干净才保留记录并报“未确认”。
//! - 不拿“开关开着”当证据：每次都读回系统规则，对不上就是“未确认”。

use crate::config;
use crate::node::{validate_all, Limits};
use crate::platform::{Clock, Journal, Loaded, Operation, Outcome, Platform, Snapshot, Tun};
use crate::policy::{lan_ports, Network, Policy, RuleSet, Stage};
use crate::protocol::*;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

const JOURNAL_VERSION: u32 = 1;
const PLAN_TTL: u64 = 120;
const MAX_OPERATIONS: usize = 16;
const PROBE_INTERVAL: u64 = 30;
/// 内核自己退出后的自动重启：次数和间隔
const RESTART_DELAYS: [u64; 4] = [3, 10, 30, 60];
/// 重启后稳定这么久，重新计数
const RESTART_RESET: u64 = 600;
const SEEN_SAVE: i64 = 600;
/// 流量有变化时最多隔这么久落盘一次，服务崩溃最多少记这么久
const USAGE_SAVE: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caller {
    pub uid: u32,
    pub admin: bool,
    /// 管理员授权过、身份核验过。没有的只能查状态
    pub allowed: bool,
}

struct Plan {
    id: String,
    policy: Policy,
    snapshot: Snapshot,
    owner: u32,
    expires: u64,
}

/// 给状态查询用的镜像。写操作进行中也能马上答，不用等引擎空下来
#[derive(Clone, Default)]
pub struct Mirror {
    pub status: Status,
    owner: Option<u32>,
    started: Option<u64>,
    active_since: Option<u64>,
}

pub type SharedMirror = Arc<Mutex<Mirror>>;

pub struct Engine<P: Platform> {
    platform: P,
    limits: Limits,
    journal: Option<Journal>,
    corrupt: bool,
    plan: Option<Plan>,
    guard: Guard,
    capture: Capture,
    probe: Probe,
    rules: Option<RuleSet>,
    tun: Option<Tun>,
    network: Option<Network>,
    active_since: Option<u64>,
    usage: Usage,
    /// 这次内核启动以来已经记过的
    metered: (u64, u64),
    usage_saved: u64,
    last_probe: u64,
    restarts: usize,
    next_restart: Option<u64>,
    error: Option<Failure>,
    last_operation: Option<String>,
    /// 空闲时也要认得重发的请求
    recent: Vec<Operation>,
    boot_mono: u64,
    boot_seen: i64,
    running: Option<(String, &'static str, u64)>,
    mirror: SharedMirror,
}

impl<P: Platform> Engine<P> {
    /// 服务启动时调用：按恢复记录重新建立阻断，没做完的启用退回去，没做完的移除做完。
    pub fn boot(platform: P, limits: Limits) -> Self {
        let mirror: SharedMirror = Arc::default();
        let mut e = Engine {
            platform,
            limits,
            journal: None,
            corrupt: false,
            plan: None,
            guard: Guard::Off,
            capture: Capture::Off,
            probe: Probe::Unknown,
            rules: None,
            tun: None,
            network: None,
            active_since: None,
            usage: Usage::default(),
            metered: (0, 0),
            usage_saved: 0,
            last_probe: 0,
            restarts: 0,
            next_restart: None,
            error: None,
            last_operation: None,
            recent: vec![],
            boot_mono: 0,
            boot_seen: 0,
            running: None,
            mirror,
        };
        let clock = e.platform.clock();
        e.boot_mono = clock.mono;
        e.startup();
        e.publish("");
        e
    }

    pub fn mirror(&self) -> SharedMirror {
        self.mirror.clone()
    }

    pub fn platform(&self) -> &P {
        &self.platform
    }

    fn startup(&mut self) {
        match self.platform.load() {
            Ok(Loaded::None) => {}
            Ok(Loaded::Journal(j)) => {
                self.boot_seen = j.seen;
                self.usage = j.usage.clone();
                let phase = j.phase;
                self.journal = Some(*j);
                match phase {
                    // 启用没完成，调用方没收到成功：退回去
                    Phase::Arming => {
                        if let Err(e) = self.rollback_arm() {
                            self.error = Some(e);
                        }
                    }
                    // 已经开始移除：做完
                    Phase::Removing => {
                        if let Err(e) = self.remove_rules() {
                            self.error = Some(e);
                        }
                    }
                    Phase::Idle => {
                        let _ = self.platform.erase();
                        self.journal = None;
                    }
                    Phase::Disabling => {
                        if let Err(e) = self.seal() {
                            self.error = Some(e);
                        }
                        let _ = self.platform.core_stop();
                    }
                    Phase::Blocked | Phase::Activating | Phase::Active => {
                        let sealed = self.seal();
                        // 上一个服务进程留下的内核不再认，重新来
                        let _ = self.platform.core_stop();
                        self.demote();
                        match sealed {
                            Err(e) => self.error = Some(e),
                            Ok(()) if self.journal.as_ref().is_some_and(|j| j.want_active && j.policy.suspended.is_none()) => {
                                self.next_restart = Some(self.platform.clock().mono);
                            }
                            Ok(()) => {}
                        }
                    }
                }
            }
            Ok(Loaded::Corrupt) | Err(_) => {
                // 有记录却读不出来，不能当成没启用
                self.corrupt = true;
                self.error = Some(Code::JournalCorrupt.into());
                let _ = self.seal();
            }
        }
    }

    // —— 请求 ——

    pub fn handle(&mut self, request: &Request, caller: Caller) -> Response {
        let op = request.action.name();
        let write = !matches!(request.action, Action::Status {});
        if !write {
            return self.reply(request, caller, Ok(None));
        }
        let digest = digest(&request.action);
        if let Some(done) = self.find_operation(&request.operation_id) {
            let result = if done.digest != digest { Err(Code::OperationMismatch.into()) } else { done.error.map_or(Ok(None), Err) };
            return self.reply(request, caller, result);
        }
        let started = self.platform.clock().mono;
        self.running = Some((request.operation_id.clone(), op, started));
        self.publish("checking");
        let result = self.authorize(&request.action, caller).and_then(|()| self.run(&request.action, caller));
        self.running = None;
        self.last_operation = Some(request.operation_id.clone());
        self.error = match &result {
            Err(e) if e.code != Code::StaleVersion && e.code != Code::OwnerMismatch => Some(e.clone()),
            // 成功的写操作不清掉“规则未确认”这类仍然成立的问题
            Ok(_) if self.guard != Guard::Unconfirmed => None,
            _ => self.error.clone(),
        };
        // 计划有时效又只在内存里，重发时再算一遍没有副作用，不记
        if !matches!(request.action, Action::Prepare { .. }) {
            self.record_operation(Operation { id: request.operation_id.clone(), digest, error: result.as_ref().err().cloned() });
        }
        self.publish("");
        self.reply(request, caller, result)
    }

    fn reply(&mut self, request: &Request, caller: Caller, result: Result<Option<PlanReceipt>, Failure>) -> Response {
        let status = self.status_for(caller);
        match result {
            Ok(plan) => Response { version: PROTOCOL, ok: true, operation_id: request.operation_id.clone(), error: None, plan, status },
            Err(e) => Response { version: PROTOCOL, ok: false, operation_id: request.operation_id.clone(), error: Some(e), plan: None, status },
        }
    }

    fn authorize(&self, action: &Action, caller: Caller) -> Outcome<()> {
        if matches!(action, Action::Recover {}) {
            return if caller.admin { Ok(()) } else { Err(Code::AdminRequired.into()) };
        }
        match &self.journal {
            Some(j) if j.owner != caller.uid && !caller.admin => Err(Code::OwnerMismatch.into()),
            _ if self.corrupt => Err(Code::JournalCorrupt.into()),
            _ => Ok(()),
        }
    }

    fn run(&mut self, action: &Action, caller: Caller) -> Result<Option<PlanReceipt>, Failure> {
        match action {
            Action::Status {} => Ok(None),
            Action::Prepare { nodes, lan, not_after } => self.prepare(nodes, lan, *not_after, caller).map(Some),
            Action::Arm { plan_id, policy_version, consent } => self.arm(plan_id, *policy_version, *consent, caller).map(|()| None),
            Action::Activate { policy_version } => self.expect_version(*policy_version).and_then(|()| self.activate()).map(|()| None),
            Action::Update { policy_version, change } => self.expect_version(*policy_version).and_then(|()| self.update(change)).map(|()| None),
            Action::BeginDisable { policy_version } => self.expect_version(*policy_version).and_then(|()| self.begin_disable()).map(|()| None),
            Action::FinishDisable { policy_version, restored } => self.finish_disable(*policy_version, *restored).map(|()| None),
            Action::Recover {} => self.recover().map(|()| None),
        }
    }

    fn expect_version(&self, version: u64) -> Outcome<()> {
        let j = self.journal.as_ref().ok_or(Failure::from(Code::NotEnabled))?;
        if j.policy.version == version { Ok(()) } else { Err(Code::StaleVersion.into()) }
    }

    // —— 启用 ——

    fn prepare(&mut self, nodes: &[serde_json::Value], lan: &LanInput, not_after: Option<i64>, caller: Caller) -> Outcome<PlanReceipt> {
        if !self.platform.supported() {
            return Err(Code::PlatformUnsupported.into());
        }
        if self.journal.is_some() {
            return Err(Code::AlreadyEnabled.into());
        }
        let nodes = validate_all(nodes, self.limits).map_err(|(i, e)| Failure::with(Code::NodeRejected, format!("第 {i} 个节点：{e}")))?;
        let lan_ports = lan_ports(lan)?;
        if not_after.is_some_and(|t| t <= self.now()) {
            return Err(Code::Expired.into());
        }
        let network = self.platform.preflight()?;
        if network.uplinks.is_empty() {
            return Err(Code::NetworkUnavailable.into());
        }
        let policy = Policy { version: 1, nodes, lan_ports, not_after, suspended: None };
        // 内核不认的节点在动系统之前就拒绝
        self.platform.core_check(&config::build(&policy.nodes, &self.platform.layout()))?;
        let snapshot = self.platform.snapshot()?;
        let plan = Plan { id: self.platform.random_id(), policy, snapshot, owner: caller.uid, expires: self.platform.clock().mono + PLAN_TTL };
        let receipt = PlanReceipt {
            plan_id: plan.id.clone(),
            policy_version: plan.policy.version,
            expires_in_seconds: PLAN_TTL,
            node_count: plan.policy.nodes.len() as u32,
            lan_networks: network.uplinks.iter().map(|u| u.prefixes.len() as u32).sum(),
        };
        self.network = Some(network);
        self.plan = Some(plan);
        Ok(receipt)
    }

    fn arm(&mut self, plan_id: &str, version: u64, consent: bool, caller: Caller) -> Outcome<()> {
        if !consent {
            return Err(Code::ConsentRequired.into());
        }
        if self.journal.is_some() {
            return Err(Code::AlreadyEnabled.into());
        }
        let now = self.platform.clock().mono;
        match &self.plan {
            Some(p) if p.id == plan_id && p.owner == caller.uid && now < p.expires => {
                if p.policy.version != version {
                    return Err(Code::StaleVersion.into());
                }
            }
            _ => return Err(Code::PlanExpired.into()),
        }
        self.step("preflight");
        let network = self.platform.preflight()?;
        let plan = self.plan.take().expect("上面刚确认过");
        self.network = Some(network);
        let journal = Journal {
            version: JOURNAL_VERSION,
            phase: Phase::Arming,
            owner: plan.owner,
            policy: plan.policy,
            pending: None,
            snapshot: plan.snapshot,
            want_active: false,
            seen: self.now(),
            usage: Usage { id: plan.id, ..Usage::default() },
            operations: vec![],
        };
        if let Err(e) = self.platform.save(&journal) {
            // 写没写进去不确定：删掉；删不掉也只是一份“没完成的启用”，下次启动会退回去
            let _ = self.platform.erase();
            return Err(e);
        }
        self.boot_seen = journal.seen;
        self.usage = journal.usage.clone();
        self.boot_mono = self.platform.clock().mono;
        self.journal = Some(journal);
        let done: Outcome<()> = (|| {
            self.step("sealing");
            self.seal()?;
            self.step("cutting");
            self.platform.cut_existing()?;
            self.set_phase(Phase::Blocked)
        })();
        match done {
            Ok(()) => Ok(()),
            Err(e) => match self.rollback_arm() {
                Ok(()) => Err(e),
                Err(left) => Err(left),
            },
        }
    }

    /// 启用没成功：规则撤干净并确认，才能当作没启用过。
    /// 先把记录写回“启用中”：上一次写“已阻断”可能报了错却已经落盘，不改回来就撤规则，撤到一半崩溃的话，
    /// 重启后会把用户以为没启用的隔离又建起来。写不回来就先不撤，留着阻断等重试。
    fn rollback_arm(&mut self) -> Outcome<()> {
        if self.set_phase(Phase::Arming).is_err() {
            return Err(Failure::with(Code::ArmUnconfirmed, "恢复记录写不进去"));
        }
        let removed = self.platform.firewall_remove();
        match self.platform.firewall_absent() {
            Ok(true) => {
                self.rules = None;
                self.guard = Guard::Off;
                // 记录删不掉也没关系：它停在“启用中”，下次启动再退一次
                let _ = self.platform.erase();
                self.journal = None;
                Ok(())
            }
            _ => {
                self.guard = Guard::Unconfirmed;
                Err(Failure { code: Code::ArmUnconfirmed, detail: removed.err().and_then(|e| e.detail) })
            }
        }
    }

    /// 启动代理。以前启动成功过的，这次没成也会过一会儿自动再试
    fn activate(&mut self) -> Outcome<()> {
        let result = self.try_activate();
        if result.is_err() {
            self.schedule_restart(self.platform.clock());
        }
        result
    }

    fn try_activate(&mut self) -> Outcome<()> {
        let j = self.journal.as_ref().ok_or(Failure::from(Code::NotEnabled))?;
        match j.phase {
            Phase::Active if self.platform.core_alive() && self.guard == Guard::Confirmed => return Ok(()),
            Phase::Blocked | Phase::Activating | Phase::Active | Phase::Disabling => {}
            _ => return Err(Code::WrongPhase.into()),
        }
        if j.policy.suspended.is_some() {
            return Err(Code::Suspended.into());
        }
        if j.policy.not_after.is_some_and(|t| t <= self.now()) {
            return Err(Code::Expired.into());
        }
        // 之前的内核还在就先停，规则收紧后重新来
        self.step("sealing");
        self.seal()?;
        self.meter();
        if self.platform.core_alive() {
            self.platform.core_stop()?;
        }
        if let Some(name) = self.platform.foreign_capture()? {
            return Err(Failure::with(Code::CaptureConflict, name));
        }
        // 上面确认收紧了，切换到一半的节点可以划掉
        let j = self.journal.clone().ok_or(Failure::from(Code::NotEnabled))?;
        self.commit(Journal { phase: Phase::Activating, pending: None, ..j })?;
        match self.bring_up() {
            Ok(()) => {
                self.next_restart = None;
                Ok(())
            }
            Err(e) => {
                self.fall_back();
                Err(e)
            }
        }
    }

    fn bring_up(&mut self) -> Outcome<()> {
        self.step("preflight");
        let network = self.platform.preflight()?;
        self.network = Some(network.clone());
        let policy = self.journal.as_ref().ok_or(Failure::from(Code::NotEnabled))?.policy.clone();
        let config = config::build(&policy.nodes, &self.platform.layout());
        if config::has_direct_path(&config) {
            return Err(Failure::with(Code::CoreConfigRejected, "配置里有直连路径"));
        }
        self.step("checkingConfig");
        self.platform.core_check(&config)?;
        self.step("openingDial");
        self.apply(RuleSet::dial(policy.endpoints(), &policy.lan_ports, &network))?;
        self.step("startingCore");
        let tun = self.platform.core_start(&config)?;
        self.metered = (0, 0);
        self.tun = Some(tun.clone());
        self.step("capturing");
        self.platform.capture(&tun)?;
        self.capture = Capture::Ready;
        self.step("openingTun");
        self.apply(RuleSet::full(policy.endpoints(), &tun.name, &policy.lan_ports, &network))?;
        self.step("probing");
        // 连不通不算失败：流量只能走代理，没有泄漏；节点恢复后自然可用
        self.run_probe();
        let mut next = self.journal.clone().ok_or(Failure::from(Code::NotEnabled))?;
        next.phase = Phase::Active;
        next.want_active = true;
        self.commit(next)?;
        self.active_since = Some(self.platform.clock().mono);
        Ok(())
    }

    // —— 更新 ——

    fn update(&mut self, change: &Change) -> Outcome<()> {
        let j = self.journal.clone().ok_or(Failure::from(Code::NotEnabled))?;
        if !matches!(j.phase, Phase::Blocked | Phase::Activating | Phase::Active) {
            return Err(Code::WrongPhase.into());
        }
        // 系统规则对不上时，记录不能往前走：规则里可能还是上一版的端点
        if self.guard != Guard::Confirmed && !matches!(change, Change::Suspend { .. } | Change::NotAfter { .. }) {
            return Err(Code::RulesUnconfirmed.into());
        }
        match change {
            Change::Nodes { nodes } => {
                let nodes = validate_all(nodes, self.limits).map_err(|(i, e)| Failure::with(Code::NodeRejected, format!("第 {i} 个节点：{e}")))?;
                let policy = Policy { version: j.policy.version + 1, nodes, ..j.policy.clone() };
                if j.phase == Phase::Active { self.switch_nodes(j, policy) } else { self.commit(Journal { policy, pending: None, ..j }) }
            }
            Change::Lan { lan } => {
                let ports = lan_ports(lan)?;
                let next = Journal { policy: Policy { version: j.policy.version + 1, lan_ports: ports, ..j.policy.clone() }, ..j.clone() };
                // 先改规则再记；记不下来就按旧的改回去
                let result = self.reapply(&next.policy).and_then(|()| self.commit(next));
                if result.is_err() && self.reapply(&j.policy).is_err() {
                    self.fall_back();
                }
                result
            }
            Change::NotAfter { not_after } => {
                if not_after.is_some_and(|t| t <= self.now()) {
                    return self.suspend(SuspendReason::Expired);
                }
                self.commit(Journal { policy: Policy { version: j.policy.version + 1, not_after: *not_after, ..j.policy.clone() }, ..j })
            }
            Change::Suspend { reason } => self.suspend(*reason),
            Change::Resume {} => {
                if j.policy.suspended.is_none() {
                    return Ok(());
                }
                self.commit(Journal { policy: Policy { version: j.policy.version + 1, suspended: None, ..j.policy.clone() }, ..j })?;
                self.activate()
            }
        }
    }

    /// 换节点：先同时放行新旧端点，内核切过去并验证出网，再收掉旧的；任何一步不行就退回旧的。
    fn switch_nodes(&mut self, old: Journal, policy: Policy) -> Outcome<()> {
        let layout = self.platform.layout();
        let config = config::build(&policy.nodes, &layout);
        self.step("checkingConfig");
        self.platform.core_check(&config)?;
        let tun = self.tun.clone().ok_or(Failure::from(Code::CoreFailed))?;
        let network = self.platform.network()?;
        self.network = Some(network.clone());
        let pending = Journal { pending: Some(policy.clone()), ..old.clone() };
        if let Err(e) = self.commit(pending) {
            // 写没写进去不确定，按旧的再写一次
            let _ = self.commit(old);
            return Err(e);
        }
        let mut union = old.policy.endpoints();
        union.extend(policy.endpoints());
        union.sort();
        union.dedup();
        let done: Outcome<()> = (|| {
            self.step("openingDial");
            self.apply(RuleSet::full(union, &tun.name, &policy.lan_ports, &network))?;
            self.step("reloading");
            self.platform.core_reload(&config)?;
            self.step("probing");
            self.run_probe();
            if self.probe != Probe::Ok {
                return Err(Code::ProbeFailed.into());
            }
            self.step("closingOld");
            self.apply(RuleSet::full(policy.endpoints(), &tun.name, &policy.lan_ports, &network))?;
            self.commit(Journal { policy: policy.clone(), pending: None, ..old.clone() })
        })();
        let Err(e) = done else { return Ok(()) };
        self.step("reverting");
        let back: Outcome<()> = (|| {
            // 上面最后一次写可能已经落盘成只有新节点。先写回“新旧都认”，再切回旧的
            self.commit(Journal { pending: Some(policy.clone()), ..old.clone() })?;
            self.platform.core_reload(&config::build(&old.policy.nodes, &layout))?;
            self.apply(RuleSet::full(old.policy.endpoints(), &tun.name, &old.policy.lan_ports, &network))?;
            self.commit(Journal { pending: None, ..old.clone() })
        })();
        if back.is_err() {
            self.fall_back();
        } else {
            self.run_probe();
        }
        Err(e)
    }

    /// 停代理、保持阻断。记录写不下来也照样停。
    fn suspend(&mut self, reason: SuspendReason) -> Outcome<()> {
        let j = self.journal.clone().ok_or(Failure::from(Code::NotEnabled))?;
        self.step("sealing");
        let sealed = self.seal();
        self.meter();
        let stopped = self.platform.core_stop();
        self.core_gone();
        let saved = self.commit(Journal {
            phase: Phase::Blocked,
            pending: if sealed.is_ok() { None } else { j.pending.clone() },
            policy: Policy { version: j.policy.version + 1, suspended: Some(reason), ..j.policy.clone() },
            ..j
        });
        self.next_restart = None;
        sealed.and(stopped).and(saved)
    }

    // —— 关闭 ——

    fn begin_disable(&mut self) -> Outcome<()> {
        match self.journal.as_ref().map(|j| j.phase) {
            Some(Phase::Blocked | Phase::Activating | Phase::Active | Phase::Disabling) => {}
            Some(_) => return Err(Code::WrongPhase.into()),
            None => return Err(Code::NotEnabled.into()),
        }
        self.next_restart = None;
        // 先收紧再动别的
        self.step("sealing");
        self.seal()?;
        self.set_phase(Phase::Disabling)?;
        self.step("stoppingCore");
        self.meter();
        self.platform.core_stop()?;
        self.core_gone();
        self.step("releasing");
        let snapshot = self.snapshot();
        self.platform.release(&snapshot)?;
        if !self.platform.released(&snapshot)? {
            return Err(Code::ReleaseFailed.into());
        }
        self.capture = Capture::Off;
        Ok(())
    }

    fn finish_disable(&mut self, version: u64, restored: bool) -> Outcome<()> {
        // 已经关完了：应答丢了重发，直接算成功
        if self.journal.is_none() {
            return Ok(());
        }
        self.expect_version(version)?;
        match self.journal.as_ref().map(|j| j.phase) {
            Some(Phase::Disabling | Phase::Removing) => {}
            _ => return Err(Code::WrongPhase.into()),
        }
        if !restored {
            return Err(Code::RestoreUnconfirmed.into());
        }
        let snapshot = self.snapshot();
        if self.platform.core_alive() || !self.platform.released(&snapshot)? {
            return Err(Code::RestoreUnconfirmed.into());
        }
        self.remove_rules()
    }

    /// 记下“正在移除”再动规则：这之后崩溃，重启会接着移除，不会又把网断掉。
    fn remove_rules(&mut self) -> Outcome<()> {
        self.step("removing");
        self.set_phase(Phase::Removing)?;
        let removed = self.platform.firewall_remove();
        if !self.platform.firewall_absent()? {
            self.guard = Guard::Unconfirmed;
            return Err(removed.err().unwrap_or(Code::RulesFailed.into()));
        }
        self.rules = None;
        self.guard = Guard::Off;
        // 离线恢复时没还原成的，在这里接着还原
        let snapshot = self.snapshot();
        if !self.platform.released(&snapshot)? {
            self.platform.release(&snapshot)?;
            if !self.platform.released(&snapshot)? {
                return Err(Code::ReleaseFailed.into());
            }
        }
        self.platform.erase()?;
        self.forget();
        Ok(())
    }

    /// 离线恢复：尽量还原，最要紧的是把规则移除并确认。路由和 DNS 还原不了时留着记录，可以再试。
    fn recover(&mut self) -> Outcome<()> {
        self.step("stoppingCore");
        let mut stopped = self.platform.core_stop();
        self.core_gone();
        let mut restored = Ok(true);
        if let Some(mut j) = self.journal.clone() {
            self.step("releasing");
            restored = self.platform.release(&j.snapshot).and_then(|()| self.platform.released(&j.snapshot));
            // 写不下来也继续，内存里一定要改：恢复是用户明确要的，定时检查不能又把网断掉
            j.phase = Phase::Removing;
            let _ = self.platform.save(&j);
            self.journal = Some(j);
        }
        // 停不掉再试一次，规则移除之后不该还留着隔离内核
        if stopped.is_err() || self.platform.core_alive() {
            stopped = self.platform.core_stop();
        }
        self.step("removing");
        let removed = self.platform.firewall_remove();
        if !self.platform.firewall_absent()? {
            self.guard = Guard::Unconfirmed;
            return Err(removed.err().unwrap_or(Code::RulesFailed.into()));
        }
        self.rules = None;
        self.guard = Guard::Off;
        let mut partial = vec![];
        if stopped.is_err() {
            partial.push("内核没能停下");
        }
        if self.corrupt {
            self.platform.archive_corrupt()?;
            partial.push("原来的网络设置未知（记录损坏）");
        } else if restored != Ok(true) {
            return Err(Failure::with(Code::PartialRecovery, "规则已移除，路由和 DNS 没能还原，可以再试"));
        } else {
            self.platform.erase()?;
        }
        self.forget();
        if partial.is_empty() { Ok(()) } else { Err(Failure::with(Code::PartialRecovery, partial.join("、"))) }
    }

    fn forget(&mut self) {
        if let Some(j) = self.journal.take() {
            self.recent = j.operations;
        }
        self.corrupt = false;
        self.plan = None;
        self.capture = Capture::Off;
        self.probe = Probe::Unknown;
        self.next_restart = None;
        self.restarts = 0;
        self.error = None;
    }

    // —— 定时检查 ——

    /// 服务每秒调用一次。
    pub fn tick(&mut self) {
        let Some(j) = self.journal.clone() else {
            if self.corrupt && self.check_rules().is_err() {
                let _ = self.seal();
                self.publish("");
            }
            return;
        };
        match j.phase {
            Phase::Arming => {
                // 上次没撤干净，再试
                if self.rollback_arm().is_ok() {
                    self.error = None;
                }
            }
            Phase::Removing => {
                if self.remove_rules().is_ok() {
                    self.error = None;
                }
            }
            Phase::Idle => {}
            Phase::Disabling => {
                if self.check_rules().is_err() || self.network_moved() {
                    let _ = self.seal();
                }
            }
            Phase::Blocked | Phase::Activating | Phase::Active => self.tick_enabled(&j),
        }
        self.publish("");
    }

    fn tick_enabled(&mut self, j: &Journal) {
        let clock = self.platform.clock();
        if j.policy.suspended.is_none() && j.policy.not_after.is_some_and(|t| t <= self.now()) {
            if let Err(e) = self.suspend(SuspendReason::Expired) {
                self.error = Some(e);
            }
            return;
        }
        if self.check_rules().is_err() {
            // 规则被改过或者读不到：收紧，停代理，再重来
            self.error = Some(Code::RulesUnconfirmed.into());
            self.fall_back();
            self.schedule_restart(clock);
            return;
        }
        if j.phase == Phase::Active {
            self.meter();
            if !self.platform.core_alive() {
                self.error = Some(Code::CoreExited.into());
                self.fall_back();
                self.schedule_restart(clock);
                return;
            }
            if let Ok(network) = self.platform.network() {
                if Some(&network) != self.network.as_ref() {
                    self.network_changed(network);
                    return;
                }
            }
            if clock.mono >= self.last_probe + PROBE_INTERVAL {
                self.run_probe();
            }
            if self.active_since.is_some_and(|t| clock.mono >= t + RESTART_RESET) {
                self.restarts = 0;
            }
        } else if self.network_moved() {
            // 阻断着也要跟着网络变：网桥接上了外部网卡、换了网段，放行范围都不一样了
            if let Err(e) = self.seal() {
                self.error = Some(e);
            }
        } else if self.next_restart.is_some_and(|t| clock.mono >= t) {
            self.next_restart = None;
            if let Err(e) = self.activate() {
                self.error = Some(e);
            } else {
                self.error = None;
            }
        }
        let grown = self.journal.as_ref().is_some_and(|j| j.usage != self.usage) && clock.mono >= self.usage_saved + USAGE_SAVE;
        if grown || self.now() > j.seen + SEEN_SAVE {
            if let Some(j) = self.journal.clone() {
                let _ = self.commit(Journal { seen: self.now(), ..j });
            }
        }
    }

    fn network_moved(&mut self) -> bool {
        self.platform.network().is_ok_and(|n| Some(&n) != self.network.as_ref())
    }

    /// 换了网卡、网段：局域网回包的范围要跟着变，路由要重新接管。
    fn network_changed(&mut self, network: Network) {
        self.network = Some(network.clone());
        let (Some(j), Some(tun)) = (self.journal.clone(), self.tun.clone()) else { return };
        let done: Outcome<()> = (|| {
            // 转场期间先收紧
            self.seal()?;
            if network.uplinks.is_empty() {
                return Err(Code::NetworkUnavailable.into());
            }
            self.platform.capture(&tun)?;
            self.apply(RuleSet::full(j.policy.endpoints(), &tun.name, &j.policy.lan_ports, &network))
        })();
        match done {
            Ok(()) => self.run_probe(),
            Err(e) => {
                self.error = Some(e);
                self.fall_back();
                self.schedule_restart(self.platform.clock());
            }
        }
    }

    fn schedule_restart(&mut self, clock: Clock) {
        // 暂停中（流量用完、到期）不自动启动，恢复以后由界面重新启动
        if !self.journal.as_ref().is_some_and(|j| j.want_active && j.policy.suspended.is_none()) {
            return;
        }
        // 次数用完后按最长间隔继续试：网络恢复、节点恢复后要能自己好
        let delay = RESTART_DELAYS[self.restarts.min(RESTART_DELAYS.len() - 1)];
        self.restarts += 1;
        self.next_restart = Some(clock.mono + delay);
    }

    // —— 基础操作 ——

    fn now(&self) -> i64 {
        let c = self.platform.clock();
        // 系统时间被往回调时，按见过的时间加上运行时长算
        c.wall.max(self.boot_seen.saturating_add(c.mono.saturating_sub(self.boot_mono) as i64))
    }

    fn snapshot(&self) -> Snapshot {
        self.journal.as_ref().map(|j| j.snapshot.clone()).unwrap_or_default()
    }

    fn apply(&mut self, rules: RuleSet) -> Outcome<()> {
        rules.check(self.limits)?;
        let done = self.platform.firewall(&rules);
        let confirmed = self.platform.firewall_matches(&rules);
        self.rules = Some(rules);
        match (done, confirmed) {
            (_, Ok(true)) => {
                self.guard = Guard::Confirmed;
                Ok(())
            }
            (done, confirmed) => {
                self.guard = Guard::Unconfirmed;
                Err(done.err().or(confirmed.err()).unwrap_or(Code::RulesUnconfirmed.into()))
            }
        }
    }

    /// 收紧到公网全断。拿不到网段信息时，局域网回包也不放。
    fn seal(&mut self) -> Outcome<()> {
        let ports = self.journal.as_ref().map(|j| j.policy.lan_ports.clone()).unwrap_or_default();
        if let Ok(network) = self.platform.network() {
            self.network = Some(network);
        }
        self.apply(RuleSet::sealed(&ports, self.network.as_ref()))
    }

    /// 同一阶段换成新策略的局域网范围
    fn reapply(&mut self, policy: &Policy) -> Outcome<()> {
        let network = self.platform.network()?;
        self.network = Some(network.clone());
        let stage = self.rules.as_ref().map(|r| r.stage);
        match (stage, &self.tun) {
            (Some(Stage::Full), Some(tun)) => {
                let name = tun.name.clone();
                self.apply(RuleSet::full(policy.endpoints(), &name, &policy.lan_ports, &network))
            }
            _ => self.apply(RuleSet::sealed(&policy.lan_ports, Some(&network))),
        }
    }

    fn check_rules(&mut self) -> Outcome<()> {
        let Some(rules) = self.rules.clone() else { return Err(Code::RulesUnconfirmed.into()) };
        match self.platform.firewall_matches(&rules) {
            Ok(true) => {
                self.guard = Guard::Confirmed;
                Ok(())
            }
            other => {
                self.guard = Guard::Unconfirmed;
                Err(other.err().unwrap_or(Code::RulesUnconfirmed.into()))
            }
        }
    }

    /// 收紧规则、停内核、退回“已阻断”。每一步都尽力做，谁失败都不放开。
    fn fall_back(&mut self) {
        if let Err(e) = self.seal() {
            self.error = Some(e);
        }
        self.meter();
        let _ = self.platform.core_stop();
        self.core_gone();
        self.demote();
    }

    fn demote(&mut self) {
        if let Some(j) = self.journal.clone() {
            if matches!(j.phase, Phase::Activating | Phase::Active) || j.pending.is_some() {
                // 没确认收紧时，规则里可能还有切换到一半的端点，记录不能先把它们划掉
                let pending = if self.guard == Guard::Confirmed { None } else { j.pending.clone() };
                let next = Journal { phase: Phase::Blocked, pending, usage: self.usage.clone(), ..j };
                // 写不下来时内存里也按“已阻断”算；磁盘上还是旧阶段，重启后同样先阻断
                if self.platform.save(&next).is_err() {
                    self.error = Some(Code::JournalFailed.into());
                }
                self.journal = Some(next);
            }
        }
    }

    fn core_gone(&mut self) {
        self.tun = None;
        self.active_since = None;
        self.probe = Probe::Unknown;
        if self.capture == Capture::Ready {
            self.capture = Capture::Broken;
        }
    }

    /// 读一次隔离内核的流量。读不到不影响保护，下次再读；内核换过就从 0 接着加
    fn meter(&mut self) {
        if self.tun.is_none() {
            return;
        }
        let Ok((up, down)) = self.platform.core_usage() else { return };
        let grown = |now: u64, last: u64| if now >= last { now - last } else { now };
        self.usage.up = self.usage.up.saturating_add(grown(up, self.metered.0));
        self.usage.down = self.usage.down.saturating_add(grown(down, self.metered.1));
        self.metered = (up, down);
    }

    fn run_probe(&mut self) {
        self.last_probe = self.platform.clock().mono;
        self.probe = match &self.tun {
            Some(tun) => {
                let tun = tun.clone();
                if self.platform.probe(&tun) == Ok(true) { Probe::Ok } else { Probe::Failed }
            }
            None => Probe::Unknown,
        };
    }

    fn set_phase(&mut self, phase: Phase) -> Outcome<()> {
        let j = self.journal.clone().ok_or(Failure::from(Code::NotEnabled))?;
        self.commit(Journal { phase, ..j })
    }

    fn commit(&mut self, next: Journal) -> Outcome<()> {
        let next = Journal { usage: self.usage.clone(), ..next };
        self.platform.save(&next)?;
        self.usage_saved = self.platform.clock().mono;
        self.journal = Some(next);
        Ok(())
    }

    // —— 幂等 ——

    fn find_operation(&self, id: &str) -> Option<Operation> {
        let saved = self.journal.as_ref().map(|j| j.operations.as_slice()).unwrap_or_default();
        saved.iter().chain(&self.recent).rev().find(|o| o.id == id).cloned()
    }

    fn record_operation(&mut self, op: Operation) {
        // 有些失败是“现在还不行”，同一编号重发应当重试
        if op.error.as_ref().is_some_and(|e| matches!(e.code, Code::PlanExpired | Code::StaleVersion | Code::OwnerMismatch | Code::AdminRequired)) {
            return;
        }
        match self.journal.clone() {
            Some(mut j) => {
                j.operations.push(op);
                let extra = j.operations.len().saturating_sub(MAX_OPERATIONS);
                j.operations.drain(..extra);
                // 记不下来只是重发时会再执行一遍，每个操作本身都能重复执行
                let _ = self.commit(j);
            }
            None => {
                self.recent.push(op);
                let extra = self.recent.len().saturating_sub(MAX_OPERATIONS);
                self.recent.drain(..extra);
            }
        }
    }

    // —— 状态 ——

    fn step(&mut self, step: &str) {
        self.publish(step);
    }

    fn publish(&mut self, step: &str) {
        let j = self.journal.as_ref();
        let status = Status {
            supported: self.platform.supported(),
            phase: if self.corrupt { Phase::Blocked } else { j.map_or(Phase::Idle, |j| j.phase) },
            guard: self.guard,
            capture: self.capture,
            proxy_probe: self.probe,
            uptime_seconds: 0,
            policy_version: j.map_or(0, |j| j.policy.version),
            node_count: j.map_or(0, |j| j.policy.nodes.len() as u32),
            lan_ports: j.map(|j| j.policy.lan_ports.clone()).unwrap_or_default(),
            not_after: j.and_then(|j| j.policy.not_after),
            suspended: j.and_then(|j| j.policy.suspended),
            usage: if j.is_some() { self.usage.clone() } else { Usage::default() },
            running: self.running.as_ref().map(|(id, op, _)| Running { operation_id: id.clone(), op: (*op).into(), step: step.into(), elapsed_seconds: 0 }),
            last_operation_id: self.last_operation.clone(),
            error: self.error.clone(),
            other_owner: false,
            authorized: false,
            coverage: self.platform.coverage(),
        };
        *self.mirror.lock().unwrap() = Mirror {
            status,
            owner: j.map(|j| j.owner),
            started: self.running.as_ref().map(|(_, _, t)| *t),
            active_since: self.active_since,
        };
    }

    fn status_for(&self, caller: Caller) -> Status {
        self.mirror.lock().unwrap().view(caller, self.platform.clock().mono)
    }
}

impl Mirror {
    /// 给某个用户看的状态。保护属于别人时只说有，不给细节。
    pub fn view(&self, caller: Caller, mono: u64) -> Status {
        let mut s = self.status.clone();
        if self.owner.is_some_and(|o| o != caller.uid) && !caller.admin {
            return Status { supported: s.supported, phase: s.phase, guard: s.guard, other_owner: true, authorized: caller.allowed, coverage: s.coverage, ..Status::default() };
        }
        s.authorized = caller.allowed || caller.admin;
        s.uptime_seconds = self.active_since.map_or(0, |t| mono.saturating_sub(t));
        if let (Some(r), Some(t)) = (s.running.as_mut(), self.started) {
            r.elapsed_seconds = mono.saturating_sub(t);
        }
        s
    }
}

fn digest(action: &Action) -> String {
    let bytes = serde_json::to_vec(action).unwrap_or_default();
    Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect()
}
