//! 用进程里的假服务（真实协议和引擎）测客户端这一侧：重发、状态新旧、联系不上、版本冲突、账号暂停。

use super::*;
use aura_guard::engine::{Caller, Engine};
use aura_guard::fake::Fake;
use aura_guard::node::Limits;
use aura_guard::service::Service;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
enum Fail {
    /// 请求没到
    Before,
    /// 执行了，应答丢了
    After,
    Missing,
}

struct InProcess {
    service: Service<Fake>,
    fails: Mutex<VecDeque<Option<Fail>>>,
    log: Mutex<Vec<String>>,
}

impl Transport for InProcess {
    fn exchange(&self, frame: &[u8], _: Duration) -> Result<Vec<u8>, TransportError> {
        let request: Request = serde_json::from_slice(frame).unwrap();
        self.log.lock().unwrap().push(request.action.name().into());
        let fail = self.fails.lock().unwrap().pop_front().flatten();
        if let Some(Fail::Missing) = fail {
            return Err(TransportError::Missing);
        }
        if let Some(Fail::Before) = fail {
            return Err(TransportError::Failed("测试".into()));
        }
        let reply = self.service.handle_frame(frame, Caller { uid: 501, admin: matches!(request.action, Action::Recover {}), allowed: true });
        match fail {
            Some(Fail::After) => Err(TransportError::Failed("测试".into())),
            _ => Ok(reply),
        }
    }
    fn recover(&self) -> Result<(), TransportError> {
        transport::recover_by_frame(self)
    }
}

struct Setup {
    root: PathBuf,
    fake: Fake,
    transport: Arc<InProcess>,
    iso: IsolationRuntime,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn setup() -> Setup {
    let root = std::env::temp_dir().join(format!("aura-isolation-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&root).unwrap();
    let fake = Fake::default();
    let engine = Engine::boot(fake.clone(), Limits::default());
    let transport = Arc::new(InProcess { service: Service::new(engine, || 1000), fails: Mutex::default(), log: Mutex::default() });
    let iso = IsolationRuntime::with(&root, Some(transport.clone()));
    Setup { root, fake, transport, iso }
}

impl Setup {
    fn fail(&self, list: &[Option<Fail>]) {
        *self.transport.fails.lock().unwrap() = list.iter().copied().collect();
    }
    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.transport.log.lock().unwrap())
    }
    async fn arm(&self) {
        let plan = self.iso.write(Action::Prepare { nodes: vec![node(1)], lan: LanInput::default(), not_after: None }).await.unwrap().plan.unwrap();
        self.iso.write(Action::Arm { plan_id: plan.plan_id, policy_version: plan.policy_version, consent: true }).await.unwrap();
    }
    async fn active(&self) {
        self.arm().await;
        self.iso.write(Action::Activate { policy_version: self.iso.version() }).await.unwrap();
    }
    fn reload(&self) -> IsolationRuntime {
        IsolationRuntime::with(&self.root, Some(self.transport.clone()))
    }
}

fn node(i: u8) -> Value {
    json!({ "type": "trojan", "server": format!("8.8.8.{i}"), "port": 443, "password": "secret-password", "sni": "node.example.com" })
}

#[tokio::test]
async fn a_lost_reply_is_resent_and_runs_only_once() {
    let s = setup();
    s.fail(&[Some(Fail::Before), None]);
    let plan = s.iso.write(Action::Prepare { nodes: vec![node(1)], lan: LanInput::default(), not_after: None }).await.unwrap().plan.unwrap();
    // 装好了规则但应答丢了：重发拿到第一次的结果，不会报“已经开着”
    s.fail(&[Some(Fail::After), None]);
    s.iso.write(Action::Arm { plan_id: plan.plan_id, policy_version: 1, consent: true }).await.unwrap();
    assert!(s.iso.active());
    assert_eq!(s.calls(), ["prepare", "prepare", "arm", "arm"]);
    assert_eq!(s.fake.world().log.iter().filter(|c| **c == "cutExisting").count(), 1);
    // 一直没有应答：如实说没确认
    s.fail(&[Some(Fail::Before); 3]);
    let e = s.iso.write(Action::Activate { policy_version: s.iso.version() }).await.unwrap_err();
    assert!(matches!(e, Fault::NoAnswer(_)) && e.to_string().contains("未确认"), "{e}");
}

#[tokio::test]
async fn unreachable_service_is_never_treated_as_off() {
    let s = setup();
    s.active().await;
    s.iso.inner.lock().unwrap().record.nodes = vec!["香港 01".into()];
    s.iso.save_record().unwrap();
    let v = s.iso.view();
    assert_eq!((v.enabled, v.unknown, v.guard, v.proxy), (true, false, Guard::Confirmed, Probe::Ok));
    for fail in [Fail::Before, Fail::Missing] {
        s.fail(&[Some(fail)]);
        assert!(s.iso.refresh().await.is_err());
        let v = s.iso.view();
        assert!(s.iso.active(), "联系不上也算开着，普通代理不放行");
        assert_eq!((v.enabled, v.unknown, v.guard, v.capture, v.proxy, v.available), (true, true, Guard::Unconfirmed, Capture::Broken, Probe::Unknown, false), "不拿旧结论当证据");
    }
    // 程序重启、服务还没起来：按记录算
    let again = s.reload();
    s.fail(&[Some(Fail::Missing)]);
    assert!(again.refresh().await.is_err());
    assert!(again.active());
    assert_eq!(again.view().nodes, ["香港 01"]);
    // 联系上以后以服务为准
    again.refresh().await.unwrap();
    assert!(!again.view().unknown);
}

#[tokio::test]
async fn a_slow_status_reply_never_overwrites_a_newer_write() {
    let s = setup();
    let old = s.iso.refresh().await.unwrap();
    let stale = s.iso.sequence.fetch_add(1, Ordering::SeqCst) + 1;
    s.arm().await;
    assert!(s.iso.active());
    // 开启之前发出的查询现在才回来
    s.iso.accept(old.clone(), Some(stale));
    assert!(s.iso.active(), "过时的结果不采用");
    // 之后发出的照常
    s.iso.refresh().await.unwrap();
    assert!(s.iso.active());
    s.iso.accept(old, Some(s.iso.sequence.fetch_add(1, Ordering::SeqCst) + 1));
    assert!(!s.iso.active());
}

#[tokio::test]
async fn updates_retry_once_on_a_stale_version() {
    let s = setup();
    s.active().await;
    s.iso.inner.lock().unwrap().status.as_mut().unwrap().policy_version = 99;
    s.iso.update(Change::Lan { lan: LanInput { ports: vec![22] } }).await.unwrap();
    assert_eq!(s.iso.view().lan_ports, [22]);
    let e = s.iso.update(Change::Nodes { nodes: vec![json!({ "type": "hysteria2" })] }).await.unwrap_err();
    assert!(e.to_string().contains("第 1 个节点"), "{e}");
}

#[tokio::test]
async fn record_and_ledger_are_private_and_follow_the_service() {
    let s = setup();
    s.active().await;
    {
        let mut i = s.iso.inner.lock().unwrap();
        i.record.profile = Some("p".into());
    }
    s.fake.world().usage = (100, 900);
    s.transport.service.tick();
    s.iso.refresh().await.unwrap();
    assert_eq!(s.iso.local_bytes("p", 0), 1000);
    s.iso.save_ledger(true);
    s.iso.save_record().unwrap();
    #[cfg(unix)]
    for f in ["isolation.json", "isolation-usage.json"] {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(s.root.join(f)).unwrap().permissions().mode() & 0o777, 0o600, "{f}");
    }
    let text = std::fs::read_to_string(s.root.join("isolation.json")).unwrap();
    assert!(!text.contains("secret-password") && !text.contains("8.8.8"), "记录里没有节点凭据和地址");
    assert_eq!(s.reload().local_bytes("p", 0), 1000);
    // 管理员在别处恢复：下次刷新就知道关了
    s.iso.write(Action::Recover {}).await.unwrap();
    assert!(!s.iso.active());
    assert!(!s.reload().active());
}

#[tokio::test]
async fn no_service_means_unavailable_but_an_old_record_still_counts() {
    let s = setup();
    let none = IsolationRuntime::with(&s.root, None);
    let v = none.view();
    assert_eq!((v.available, v.enabled), (false, false));
    assert_eq!(none.refresh().await.unwrap_err(), Fault::Missing);
    write_private(&s.root.join("isolation.json"), &Record { armed: true, ..Record::default() }).unwrap();
    let none = IsolationRuntime::with(&s.root, None);
    assert!(none.active() && none.view().unknown);
}

#[test]
fn another_users_isolation_blocks_normal_use_but_is_not_ours() {
    let root = std::env::temp_dir().join(format!("aura-isolation-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&root).unwrap();
    let iso = IsolationRuntime::with(&root, None);
    iso.accept(Status { supported: true, phase: Phase::Active, guard: Guard::Confirmed, other_owner: true, ..Default::default() }, Some(1));
    assert!(iso.active() && !iso.active_here());
    assert_eq!(iso.view().reason.as_deref(), Some("这个版本还没有提供隔离服务"));
    assert!(!root.join("isolation.json").exists(), "别人的不记成自己的");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn access_follows_the_account_and_never_opens_by_itself() {
    let status = |suspended, not_after| Status { phase: Phase::Active, suspended, not_after, ..Default::default() };
    let now = 1_000_000;
    let allowed = |until| account::Terms::Allowed { until };
    let stop = account::Terms::Stop(SuspendReason::Traffic, "流量已用完".into());
    assert_eq!(plan_access(&status(None, None), &stop, now), Access::Stop(SuspendReason::Traffic, "流量已用完".into()));
    assert_eq!(plan_access(&status(Some(SuspendReason::Traffic), None), &allowed(None), now), Access::Run { not_after: None, resume: true });
    // 到期：停代理，不是关隔离
    assert!(matches!(plan_access(&status(None, None), &allowed(Some(now)), now), Access::Stop(SuspendReason::Expired, _)));
    // 期限：第一次、缩短马上通知；小幅延长不通知；快到了或差得多才通知
    let run = |old, new| match plan_access(&status(None, old), &allowed(new), now) {
        Access::Run { not_after, .. } => not_after,
        other => panic!("{other:?}"),
    };
    let day = 86400;
    assert_eq!(run(None, Some(now + day)), Some(Some(now + day)));
    assert_eq!(run(Some(now + day), Some(now + day + 60)), None);
    assert_eq!(run(Some(now + day), Some(now + day - 60)), Some(Some(now + day - 60)));
    assert_eq!(run(Some(now + day), Some(now + 2 * day)), Some(Some(now + 2 * day)));
    assert_eq!(run(Some(now + 900), Some(now + 960)), Some(Some(now + 960)));
    assert_eq!(run(Some(now + day), None), Some(None));
    assert_eq!(run(Some(now + day), Some(now + day)), None);
}

#[test]
fn selection_and_dns_parsing() {
    assert_eq!(check_selection(&["a".into(), "a".into(), "b".into()]).unwrap(), ["a", "b"]);
    assert!(check_selection(&[]).is_err());
    assert!(check_selection(&(0..9).map(|i| i.to_string()).collect::<Vec<_>>()).is_err());
    let good = json!({ "type": "trojan", "server": "a.example.com", "port": 443, "password": "p" });
    let nodes = vec![("a".to_string(), good.clone()), ("dup".into(), good.clone()), ("dup".into(), good), ("h".into(), json!({ "type": "hysteria2", "server": "1.1.1.1", "port": 1 }))];
    assert!(pick(&nodes, "a").is_ok());
    assert!(pick(&nodes, "dup").unwrap_err().contains("无法区分"));
    assert!(pick(&nodes, "x").unwrap_err().contains("没有节点"));
    assert!(pick(&nodes, "h").is_err());
    assert_eq!(first_a_record(&json!({ "Answer": [{ "type": 5, "data": "cname." }, { "type": 1, "data": "1.2.3.4" }] })), Some(Ipv4Addr::new(1, 2, 3, 4)));
    assert_eq!(first_a_record(&json!({ "Answer": [{ "type": 28, "data": "::1" }] })), None);
    assert_eq!(first_a_record(&json!({})), None);
}

#[tokio::test]
async fn failures_have_readable_reasons_without_secrets() {
    let s = setup();
    let mut bad = node(1);
    bad["server"] = json!("10.0.0.1");
    let e = s.iso.write(Action::Prepare { nodes: vec![bad], lan: LanInput::default(), not_after: None }).await.unwrap_err().to_string();
    assert!(e.contains("公网 IPv4") && !e.contains("secret-password"), "{e}");
    // 每个错误码都有说明
    for code in [Code::RulesUnconfirmed, Code::CaptureConflict, Code::PartialRecovery, Code::JournalCorrupt] {
        assert!(!describe(&code.into()).is_empty());
    }
}

#[tokio::test]
async fn step_times_are_kept_for_the_last_operation() {
    let s = setup();
    s.iso.begin("enable");
    s.iso.step("核验节点（1/2）");
    s.iso.step("核验节点（2/2）");
    s.iso.step("准备");
    assert_eq!(s.iso.view().running.unwrap().label, "准备");
    s.iso.end(Some("失败原因".into()));
    let v = s.iso.view();
    let last = v.last.unwrap();
    assert_eq!((last.ok, last.steps.iter().map(|s| s.label.as_str()).collect::<Vec<_>>()), (false, vec!["核验节点（2/2）", "准备"]));
    assert_eq!((v.error.as_deref(), v.running), (Some("失败原因"), None));
}

#[cfg(unix)]
#[test]
fn socket_transport_checks_owner_and_frame() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use transport::unix::{current_uid, Socket};
    // 套接字路径有长度上限，放短一点
    let dir = PathBuf::from("/tmp").join(format!("ai-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s");
    let short = Duration::from_millis(300);
    assert_eq!(Socket::new(path.clone(), current_uid(), true).exchange(b"x\n", short), Err(TransportError::Missing));
    std::fs::write(&path, "").unwrap();
    assert!(matches!(Socket::new(path.clone(), current_uid(), true).exchange(b"x\n", short), Err(TransportError::Failed(_))), "普通文件不算");
    std::fs::remove_file(&path).unwrap();
    let listener = UnixListener::bind(&path).unwrap();
    std::thread::spawn(move || {
        for (i, stream) in listener.incoming().flatten().enumerate() {
            let mut line = String::new();
            let _ = BufReader::new(&stream).read_line(&mut line);
            let reply: &[u8] = match i {
                0 => b"ok\n",
                1 => b"half",
                _ => b"",
            };
            let _ = (&stream).write_all(reply);
            if i >= 2 {
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    });
    assert_eq!(Socket::new(path.clone(), current_uid(), true).exchange(b"x\n", short), Ok(b"ok\n".to_vec()));
    assert!(matches!(Socket::new(path.clone(), current_uid(), true).exchange(b"x\n", short), Err(TransportError::Failed(_))), "应答不完整");
    assert!(matches!(Socket::new(path.clone(), current_uid(), true).exchange(b"x\n", short), Err(TransportError::Failed(_))), "超时");
    assert!(matches!(Socket::new(path.clone(), current_uid() + 1, true).exchange(b"x\n", short), Err(TransportError::Failed(e)) if e.contains("身份")));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn region_check_names_every_failed_node() {
    let names = vec!["美国 1".to_string(), "日本 2".to_string(), "美国 3".to_string()];
    assert_eq!(region_failure(&names, &[Ok(()), Ok(()), Ok(())]), None);
    let failed = region_failure(&names, &[Ok(()), Err("NO_VERIFIED_US_NODE: 未获得一致的美国出口证据".into()), Err("VERIFY_UNAVAILABLE: 无法访问新版内核核验接口".into())]).unwrap();
    assert!(failed.contains("「日本 2」未获得一致的美国出口证据") && failed.contains("「美国 3」无法访问新版内核核验接口"), "{failed}");
    assert!(!failed.contains("美国 1") && !failed.contains("NO_VERIFIED"), "{failed}");
}

#[tokio::test]
async fn region_is_kept_with_the_record_and_old_records_still_load() {
    let old: Record = serde_json::from_str(r#"{"armed":true,"nodes":["A"],"managed":false}"#).unwrap();
    assert_eq!(old.region, None, "以前的记录没有这一项");
    let t = setup();
    t.arm().await;
    t.iso.inner.lock().unwrap().record.region = Some(Region { country: "US".into(), verified_at: 100 });
    t.iso.save_record().unwrap();
    let again = t.reload();
    assert_eq!(again.inner.lock().unwrap().record.region.as_ref().map(|r| r.country.as_str()), Some("US"));
}
