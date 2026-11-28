//! 严格隔离的客户端部分：选节点、核验并固定地址、和系统服务走完开关流程，按账号状态暂停和恢复。
//!
//! 系统规则、路由、DNS 和隔离内核都归系统服务管（见 guard/ 和 docs/NETWORK_ISOLATION.md），这里不碰系统设置。
//! 规矩：
//! - 以服务报的状态为准。联系不上时按上次知道的算，不当成没开。
//! - 隔离开着时普通内核一律不启动，普通连接一律不接管。
//! - 流量用完、到期只让服务停代理并保持阻断，绝不自动放开；放开只有用户主动关闭这一条路。

pub mod ledger;
pub mod transport;

use crate::state::AppState;
use crate::{account, commands, core, panel, profiles};
use aura_guard::node;
use aura_guard::protocol::*;
use ledger::Ledger;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use transport::{Transport, TransportError};

const POLL: Duration = Duration::from_secs(5);
const STATUS_TIMEOUT: Duration = Duration::from_secs(3);
/// 启动、换节点要等内核和探测
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);
const RESEND: usize = 3;
/// 期限变化小于这么多秒不用通知服务，免得每次刷新账号都写一次
const NOT_AFTER_SLACK: i64 = 600;
const LEDGER_SAVE: Duration = Duration::from_secs(30);
/// 局域网远程的默认端口：SSH、屏幕共享、远程桌面
pub const DEFAULT_LAN_PORTS: &[u16] = &[22, 3389, 5900];

// —— 本机记录 ——

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct Record {
    /// 服务最近一次说开着。联系不上服务时按它判断
    armed: bool,
    /// 用户选的节点名。服务里没有名字，只有序号
    nodes: Vec<String>,
    profile: Option<String>,
    /// 节点来自账号订阅，跟着账号的到期和流量走
    managed: bool,
    restore: Option<Restore>,
    /// 开启前核验过出口地区。隔离期间普通内核停着，没法再核验
    region: Option<Region>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Region {
    /// 国家代码，现在只支持 US
    pub country: String,
    pub verified_at: i64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct Restore {
    core_running: bool,
    user_stopped: bool,
}

/// 正在执行的操作
#[derive(Debug, Clone)]
struct Progress {
    op: &'static str,
    started: Instant,
    steps: Vec<(String, Instant)>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StepTime {
    pub label: String,
    pub ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LastOperation {
    pub op: String,
    pub ok: bool,
    pub ms: u64,
    pub steps: Vec<StepTime>,
}

#[derive(Default)]
struct Inner {
    record: Record,
    status: Option<Status>,
    reachable: bool,
    installed: bool,
    progress: Option<Progress>,
    last: Option<LastOperation>,
    /// 最近一次操作失败的原因
    error: Option<String>,
    /// 账号要求暂停的原因
    access: Option<String>,
    ledger: Ledger,
    ledger_saved: Option<Instant>,
    /// 序号不大于它的查询结果已经过时
    floor: u64,
}

pub struct IsolationRuntime {
    transport: Option<Arc<dyn Transport>>,
    inner: Mutex<Inner>,
    gate: tokio::sync::Mutex<()>,
    syncing: AtomicBool,
    /// 请求序号。查询和写操作同时在途时，防止先发出的查询结果盖掉写操作之后的状态
    sequence: AtomicU64,
    record_path: PathBuf,
    ledger_path: PathBuf,
}

/// 操作失败的原因
#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    Missing,
    NoAnswer(String),
    Refused(Failure),
    Local(String),
}

impl From<String> for Fault {
    fn from(message: String) -> Self {
        Fault::Local(message)
    }
}

impl From<&str> for Fault {
    fn from(message: &str) -> Self {
        Fault::Local(message.into())
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Missing => f.write_str("隔离服务没有安装"),
            Fault::NoAnswer(why) => write!(f, "联系不上隔离服务（{why}），状态未确认"),
            Fault::Refused(e) => f.write_str(&describe(e)),
            Fault::Local(message) => f.write_str(message),
        }
    }
}

/// 服务的错误码对应的说明
pub fn describe(e: &Failure) -> String {
    let text = match e.code {
        Code::ProtocolUnsupported => "隔离服务和本程序的版本不匹配，请更新",
        Code::RequestInvalid => "请求被隔离服务拒绝",
        Code::CallerDenied => "隔离服务不认识本程序，请重新安装官方版本",
        Code::AdminRequired => "需要管理员身份",
        Code::OwnerMismatch => "隔离由这台电脑的另一个用户开启",
        Code::OperationMismatch => "操作编号冲突，请重试",
        Code::StaleVersion => "状态刚刚变过，请重试",
        Code::PlanExpired => "准备超时，请重新开启",
        Code::ConsentRequired => "需要先确认影响范围",
        Code::AlreadyEnabled => "隔离已经开着",
        Code::NotEnabled => "隔离没有开启",
        Code::WrongPhase => "现在的状态不能做这个操作",
        Code::NodeRejected => "节点不能用于隔离",
        Code::LanRejected => "局域网端口无效",
        Code::PlatformConflict => "系统里有不兼容的 VPN、虚拟网卡或防火墙规则",
        Code::PlatformUnsupported => "这个系统不支持严格隔离",
        Code::CaptureConflict => "普通代理还没停",
        Code::JournalFailed => "恢复记录写不进去",
        Code::JournalCorrupt => "恢复记录损坏，公网保持阻断，需要管理员恢复",
        Code::RulesFailed => "系统规则没能更新",
        Code::RulesUnconfirmed => "系统规则对不上，防直连未确认",
        Code::ArmUnconfirmed => "没能开启，系统规则也没确认撤干净",
        Code::CoreConfigRejected => "隔离内核拒绝了这些节点",
        Code::CoreFailed => "隔离内核没能启动",
        Code::CoreExited => "隔离内核退出了",
        Code::CaptureFailed => "路由和 DNS 没能接管",
        Code::ReleaseFailed => "路由和 DNS 没能还原",
        Code::RestoreUnconfirmed => "普通设置没确认恢复，阻断保留",
        Code::ProbeFailed => "新节点连不通，已退回原来的节点",
        Code::Suspended => "代理已暂停",
        Code::Expired => "使用期限已过",
        Code::NetworkUnavailable => "没有可用的网络连接",
        Code::PartialRecovery => "阻断已移除，其他设置没有全部还原",
    };
    match e.detail.as_deref().filter(|d| !d.is_empty()) {
        Some(detail) => format!("{text}：{detail}"),
        None => text.into(),
    }
}

fn step_label(step: &str) -> &str {
    match step {
        "preflight" => "检查系统网络",
        "sealing" => "装上阻断规则",
        "cutting" => "切断旧连接",
        "checkingConfig" => "检查节点配置",
        "openingDial" => "放行节点地址",
        "startingCore" => "启动隔离内核",
        "capturing" => "接管路由和 DNS",
        "openingTun" => "放行虚拟网卡",
        "probing" => "检测出网",
        "stoppingCore" => "停止隔离内核",
        "releasing" => "还原路由和 DNS",
        "removing" => "移除阻断规则",
        "reloading" => "切换节点",
        "closingOld" => "收回旧节点地址",
        "reverting" => "退回原来的节点",
        _ => "处理中",
    }
}

// —— 给界面的状态 ——

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RunningView {
    pub op: String,
    pub label: String,
    pub elapsed_seconds: u64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// 这台电脑能不能用
    pub available: bool,
    pub reason: Option<String>,
    /// 隔离开着：阻断中、连接中、已连接、关闭中都算
    pub enabled: bool,
    /// 上次知道是开着的，现在联系不上服务
    pub unknown: bool,
    pub other_owner: bool,
    /// 服务在，但当前用户还没有得到管理员授权（Windows 上程序更新后也要重新授权）
    pub needs_authorization: bool,
    /// 服务还没装，程序里带着，可以请管理员安装
    pub installable: bool,
    pub phase: Phase,
    pub guard: Guard,
    pub capture: Capture,
    pub proxy: Probe,
    pub uptime_seconds: u64,
    pub nodes: Vec<String>,
    pub lan_ports: Vec<u16>,
    pub not_after: Option<i64>,
    pub suspended: Option<SuspendReason>,
    /// 为什么暂停
    pub suspend_reason: Option<String>,
    pub running: Option<RunningView>,
    pub last: Option<LastOperation>,
    pub error: Option<String>,
    pub usage_up: u64,
    pub usage_down: u64,
    pub coverage: Coverage,
    /// 开启前核验过的出口地区
    pub region: Option<Region>,
    pub max_nodes: usize,
    pub default_lan_ports: Vec<u16>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub name: String,
    pub ok: bool,
    pub reason: Option<String>,
}

impl IsolationRuntime {
    pub fn load(root: &Path) -> Self {
        Self::with(root, transport::platform(root))
    }

    pub fn with(root: &Path, transport: Option<Arc<dyn Transport>>) -> Self {
        let record_path = root.join("isolation.json");
        let ledger_path = root.join("isolation-usage.json");
        let inner = Inner { record: crate::settings::load_json(&record_path), ledger: crate::settings::load_json(&ledger_path), ..Default::default() };
        IsolationRuntime { transport, inner: Mutex::new(inner), gate: tokio::sync::Mutex::new(()), syncing: AtomicBool::new(false), sequence: AtomicU64::new(0), record_path, ledger_path }
    }

    /// 隔离开着（包括别的用户开的、状态不明的）：普通代理不能用
    pub fn active(&self) -> bool {
        let i = self.inner.lock().unwrap();
        match &i.status {
            Some(s) if i.reachable => s.phase != Phase::Idle,
            _ => i.record.armed,
        }
    }

    /// 本用户开的
    fn active_here(&self) -> bool {
        self.active() && !self.inner.lock().unwrap().status.as_ref().is_some_and(|s| s.other_owner)
    }

    fn limits(&self) -> node::Limits {
        node::Limits { allow_loopback: self.transport.as_ref().is_some_and(|t| t.allow_loopback()) }
    }

    pub fn view(&self) -> View {
        let i = self.inner.lock().unwrap();
        let s = i.status.clone().unwrap_or_default();
        let active = match &i.status {
            Some(s) if i.reachable => s.phase != Phase::Idle,
            _ => i.record.armed,
        };
        let unknown = active && !i.reachable;
        let reason = if self.transport.is_none() {
            Some("这个版本还没有提供隔离服务".to_string())
        } else if !i.installed {
            Some("隔离服务没有安装".into())
        } else if !i.reachable {
            Some("联系不上隔离服务".into())
        } else if !s.supported {
            Some("这个系统不支持严格隔离".into())
        } else if s.other_owner {
            Some("隔离由这台电脑的另一个用户开启".into())
        } else {
            None
        };
        let running = i
            .progress
            .as_ref()
            .map(|p| RunningView {
                op: p.op.into(),
                label: s.running.as_ref().filter(|_| i.reachable).map(|r| step_label(&r.step).to_string()).or_else(|| p.steps.last().map(|(l, _)| l.clone())).unwrap_or_default(),
                elapsed_seconds: p.started.elapsed().as_secs(),
            })
            .or_else(|| s.running.as_ref().filter(|_| i.reachable).map(|r| RunningView { op: r.op.clone(), label: step_label(&r.step).into(), elapsed_seconds: r.elapsed_seconds }));
        let suspend_reason = s.suspended.map(|r| {
            i.access.clone().unwrap_or_else(|| {
                match r {
                    SuspendReason::Traffic => "流量已用完",
                    SuspendReason::Expired => "使用期限已过，或者太久没有联系上账号服务",
                    SuspendReason::Outdated => "当前版本已停止支持，请更新",
                }
                .into()
            })
        });
        View {
            available: reason.is_none(),
            reason,
            enabled: active,
            unknown,
            other_owner: s.other_owner,
            needs_authorization: i.reachable && !s.authorized,
            installable: !i.installed && self.transport.as_ref().is_some_and(|t| t.installable()),
            phase: s.phase,
            // 联系不上时不拿旧的结论当证据
            guard: if unknown { Guard::Unconfirmed } else { s.guard },
            capture: if unknown { Capture::Broken } else { s.capture },
            proxy: if unknown { Probe::Unknown } else { s.proxy_probe },
            uptime_seconds: if unknown { 0 } else { s.uptime_seconds },
            nodes: if active { i.record.nodes.clone() } else { vec![] },
            lan_ports: s.lan_ports,
            not_after: s.not_after,
            suspended: s.suspended,
            suspend_reason,
            running,
            last: i.last.clone(),
            error: i.error.clone().or_else(|| s.error.as_ref().map(describe)),
            usage_up: s.usage.up,
            usage_down: s.usage.down,
            coverage: s.coverage,
            region: if active { i.record.region.clone() } else { None },
            max_nodes: node::MAX_NODES,
            default_lan_ports: DEFAULT_LAN_PORTS.to_vec(),
        }
    }

    // —— 和服务通信 ——

    async fn send(&self, request: &Request, timeout: Duration) -> Result<Response, Fault> {
        let transport = self.transport.clone().ok_or(Fault::Missing)?;
        let mut frame = serde_json::to_vec(request).map_err(|_| Fault::Local("请求编码失败".into()))?;
        frame.push(b'\n');
        let reply = tokio::task::spawn_blocking(move || transport.exchange(&frame, timeout))
            .await
            .map_err(|_| Fault::NoAnswer("请求中断".into()))?
            .map_err(|e| match e {
                TransportError::Missing => Fault::Missing,
                TransportError::Failed(why) => Fault::NoAnswer(why),
            })?;
        let response: Response = serde_json::from_slice(&reply).map_err(|_| Fault::NoAnswer("应答无法识别".into()))?;
        if response.version != PROTOCOL {
            return Err(Fault::Refused(Code::ProtocolUnsupported.into()));
        }
        Ok(response)
    }

    /// 写操作：没收到应答就用同一个编号重发，服务只会执行一次。
    async fn write(&self, action: Action) -> Result<Response, Fault> {
        let request = Request { version: PROTOCOL, operation_id: uuid::Uuid::new_v4().simple().to_string(), action };
        let mut last = Fault::Missing;
        for attempt in 0..RESEND {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            match self.send(&request, WRITE_TIMEOUT).await {
                Ok(r) if r.operation_id == request.operation_id => {
                    self.accept(r.status.clone(), None);
                    return if r.ok { Ok(r) } else { Err(Fault::Refused(r.error.unwrap_or(Code::RequestInvalid.into()))) };
                }
                Ok(r) => {
                    // 没进到执行就被拒绝的请求，编号是空的
                    if let (false, Some(e)) = (r.ok, r.error) {
                        return Err(Fault::Refused(e));
                    }
                    last = Fault::NoAnswer("应答对不上".into());
                }
                Err(Fault::NoAnswer(why)) => last = Fault::NoAnswer(why),
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    /// 采用服务报的状态。sequence 为 None 表示写操作的应答，它之前发出的查询都过时了
    fn accept(&self, status: Status, sequence: Option<u64>) {
        let now = profiles::now();
        let save = {
            let mut i = self.inner.lock().unwrap();
            let seq = sequence.unwrap_or_else(|| self.sequence.load(Ordering::SeqCst));
            if sequence.is_some() && seq <= i.floor {
                return;
            }
            i.floor = i.floor.max(seq);
            i.reachable = true;
            i.installed = true;
            let here = status.phase != Phase::Idle && !status.other_owner;
            let changed = i.record.armed != here;
            i.record.armed = here;
            let profile = i.record.profile.clone();
            i.ledger.meter(profile.as_deref(), &status.usage, now);
            // 刚连上的状态一出来，旧的暂停原因就没用了
            if status.suspended.is_none() {
                i.access = None;
            }
            i.status = Some(status);
            changed
        };
        if save {
            if let Err(e) = self.save_record() {
                log::warn!("{e}");
            }
        }
        self.save_ledger(false);
    }

    /// 问一次服务。联系不上不清掉上次的状态，只标记联系不上。
    async fn refresh(&self) -> Result<Status, Fault> {
        let request = Request { version: PROTOCOL, operation_id: String::new(), action: Action::Status {} };
        let sequence = self.sequence.fetch_add(1, Ordering::SeqCst) + 1;
        match self.send(&request, STATUS_TIMEOUT).await {
            Ok(r) => {
                self.accept(r.status.clone(), Some(sequence));
                Ok(r.status)
            }
            Err(e) => {
                let mut i = self.inner.lock().unwrap();
                i.reachable = false;
                i.installed = e != Fault::Missing;
                Err(e)
            }
        }
    }

    fn version(&self) -> u64 {
        self.inner.lock().unwrap().status.as_ref().map_or(0, |s| s.policy_version)
    }

    async fn update(&self, change: Change) -> Result<(), Fault> {
        let action = |version| Action::Update { policy_version: version, change: change.clone() };
        match self.write(action(self.version())).await {
            // 期间有别的更新：拿最新版本再发一次
            Err(Fault::Refused(e)) if e.code == Code::StaleVersion => {
                self.refresh().await?;
                self.write(action(self.version())).await.map(|_| ())
            }
            other => other.map(|_| ()),
        }
    }

    fn save_record(&self) -> Result<(), String> {
        let record = self.inner.lock().unwrap().record.clone();
        write_private(&self.record_path, &record)
    }

    fn save_ledger(&self, force: bool) {
        let ledger = {
            let mut i = self.inner.lock().unwrap();
            if !force && i.ledger_saved.is_some_and(|t| t.elapsed() < LEDGER_SAVE) {
                return;
            }
            i.ledger_saved = Some(Instant::now());
            i.ledger.prune(profiles::now());
            i.ledger.clone()
        };
        if ledger == Ledger::default() && !self.ledger_path.exists() {
            return;
        }
        if let Err(e) = write_private(&self.ledger_path, &ledger) {
            log::warn!("{e}");
        }
    }

    // —— 流量 ——

    /// 隔离期间某个订阅从 from 开始用掉的，加上开启前普通内核当天用掉的。隔离没开着时返回 None
    pub fn local_bytes(&self, profile: &str, from: i64) -> i64 {
        self.inner.lock().unwrap().ledger.bytes(profile, from)
    }

    pub fn normal_bytes(&self, profile: &str, from: i64) -> i64 {
        self.inner.lock().unwrap().ledger.normal_bytes(profile, from)
    }

    pub fn merge_hours(&self, profile: &str, exported: Option<Vec<Value>>, from: i64) -> Option<Vec<Value>> {
        self.inner.lock().unwrap().ledger.merge(profile, exported, from)
    }

    // —— 进度 ——

    fn begin(&self, op: &'static str) {
        let mut i = self.inner.lock().unwrap();
        i.error = None;
        i.progress = Some(Progress { op, started: Instant::now(), steps: vec![] });
    }

    fn step(&self, label: impl Into<String>) {
        let mut i = self.inner.lock().unwrap();
        if let Some(p) = i.progress.as_mut() {
            let label = label.into();
            // 同一步里的计数更新不算新的一步
            match p.steps.last_mut() {
                Some((last, _)) if last.split('（').next() == label.split('（').next() => *last = label,
                _ => p.steps.push((label, Instant::now())),
            }
        }
    }

    fn end(&self, error: Option<String>) {
        let mut i = self.inner.lock().unwrap();
        let Some(p) = i.progress.take() else { return };
        let now = Instant::now();
        let ends = p.steps.iter().skip(1).map(|(_, t)| *t).chain([now]);
        let steps = p.steps.iter().zip(ends).map(|((label, start), end)| StepTime { label: label.clone(), ms: end.duration_since(*start).as_millis() as u64 }).collect();
        i.last = Some(LastOperation { op: p.op.into(), ok: error.is_none(), ms: now.duration_since(p.started).as_millis() as u64, steps });
        i.error = error;
    }
}

fn write_private<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    use std::io::Write;
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = (|| {
        let mut opts = std::fs::OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?)?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(|e| format!("写隔离记录失败: {e}"))
}

// —— 给其他模块 ——

/// 隔离开着时，普通内核不能启动、普通代理不能接管。
pub fn assert_normal_allowed(state: &AppState) -> Result<(), String> {
    if state.isolation.active() {
        return Err("严格隔离已开启，普通代理不可用。要用普通代理，请先到「安全工具」关闭隔离".into());
    }
    Ok(())
}

fn emit(app: &AppHandle) {
    let _ = app.emit("isolation-changed", app.state::<AppState>().isolation.view());
}

/// 启动时先问一次服务，知道隔离是不是开着，再决定要不要启动普通内核。
pub fn init(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.isolation.transport.is_none() {
        return;
    }
    let _ = tauri::async_runtime::block_on(state.isolation.refresh());
    spawn_monitor(app.clone());
}

fn spawn_monitor(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut rounds = 0u32;
        loop {
            tokio::time::sleep(POLL).await;
            rounds = rounds.wrapping_add(1);
            let state = app.state::<AppState>();
            // 正在执行的操作自己会更新状态
            let Ok(gate) = state.isolation.gate.try_lock() else {
                let _ = state.isolation.refresh().await;
                emit(&app);
                continue;
            };
            let (before, was_here) = (state.isolation.view(), state.isolation.active_here());
            let _ = state.isolation.refresh().await;
            let after = state.isolation.view();
            if was_here && !after.enabled {
                // 服务那边已经解除（例如管理员做了恢复）：普通代理可以用了
                state.isolation.inner.lock().unwrap().error = Some("隔离已在别处关闭，普通网络已恢复".into());
                after_disable(&app).await;
            }
            if after.enabled && !after.other_owner && core::is_alive(&state) {
                let _ = commands::stop_core(app.clone()).await;
            }
            drop(gate);
            if (View { uptime_seconds: 0, ..before }) != (View { uptime_seconds: 0, ..after.clone() }) {
                emit(&app);
            }
            if after.enabled && rounds % 12 == 0 {
                sync_access_soon(&app);
            }
        }
    });
}

// —— 节点 ——

/// 当前配置里能单独使用的节点（动态 provider 里的不算）
fn raw_nodes(state: &AppState) -> Result<Vec<(String, Value)>, String> {
    let out = core::build_unprotected(state, None)?;
    let list = out.config.get("proxies").and_then(serde_yaml::Value::as_sequence).cloned().unwrap_or_default();
    Ok(list
        .into_iter()
        .filter_map(|n| {
            let name = n.get("name")?.as_str()?.to_string();
            Some((name, serde_json::to_value(n).ok()?))
        })
        .collect())
}

/// 按名字取节点。重名的不知道是哪个，不能用
fn pick(nodes: &[(String, Value)], name: &str) -> Result<Value, String> {
    let mut found = nodes.iter().filter(|(n, _)| n == name);
    let (_, node) = found.next().ok_or(format!("当前订阅里没有节点「{name}」"))?;
    if found.next().is_some() {
        return Err(format!("订阅里有多个叫「{name}」的节点，无法区分"));
    }
    node::supported(node).map_err(|e| format!("节点「{name}」：{e}"))?;
    Ok(node.clone())
}

fn check_selection(names: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    for n in names {
        if !out.contains(n) {
            out.push(n.clone());
        }
    }
    if out.is_empty() || out.len() > node::MAX_NODES {
        return Err(format!("请选择 1～{} 个节点", node::MAX_NODES));
    }
    Ok(out)
}

async fn core_pin(s: crate::settings::Settings, name: String) -> Result<SocketAddrV4, String> {
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(12)).build().map_err(|e| e.to_string())?;
    let mut last = "节点连不通".to_string();
    for url in crate::connection::targets(&s) {
        let reply = client
            .post(format!("http://127.0.0.1:{}/aura/isolation/pin", s.aura_port))
            .bearer_auth(&s.secret)
            .json(&json!({ "proxy": name, "url": url, "timeoutMs": 8000 }))
            .send()
            .await
            .map_err(|_| "访问不到本机内核".to_string())?;
        let ok = reply.status().is_success();
        let body: Value = reply.json().await.map_err(|_| "内核版本太旧，不支持核验节点".to_string())?;
        if ok {
            return body["endpoint"].as_str().and_then(|e| e.parse().ok()).ok_or("内核返回的节点地址无效".into());
        }
        last = body["message"].as_str().unwrap_or("节点连不通").split_once(": ").map_or("节点连不通", |(_, m)| m).to_string();
    }
    Err(last)
}

/// 从 DNS 应答（JSON）里取第一个 A 记录
fn first_a_record(body: &Value) -> Option<Ipv4Addr> {
    body["Answer"].as_array()?.iter().filter(|a| a["type"] == 1).find_map(|a| a["data"].as_str()?.parse().ok())
}

/// 隔离开着时换节点：普通内核停着，不能经节点核验。地址是 IP 的直接用，域名经隔离代理查询；通不通由服务切换后检测，不通会退回。
async fn resolve_pin(raw: &Value) -> Result<SocketAddrV4, String> {
    let server = raw["server"].as_str().unwrap_or("");
    let port = raw["port"].as_u64().or_else(|| raw["port"].as_str().and_then(|p| p.parse().ok())).and_then(|p| u16::try_from(p).ok()).ok_or("端口无效")?;
    if let Ok(ip) = server.parse() {
        return Ok(SocketAddrV4::new(ip, port));
    }
    let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(8)).build().map_err(|e| e.to_string())?;
    for base in ["https://1.1.1.1/dns-query", "https://8.8.8.8/resolve"] {
        let url = url::Url::parse_with_params(base, [("name", server), ("type", "A")]).map_err(|_| "节点域名无效")?;
        if let Ok(reply) = client.get(url).header("Accept", "application/dns-json").send().await {
            if let Some(ip) = reply.json::<Value>().await.ok().as_ref().and_then(first_a_record) {
                return Ok(SocketAddrV4::new(ip, port));
            }
        }
    }
    Err("查不到节点域名的地址。代理连不上时只能换写了 IP 的节点".into())
}

// —— 开启 ——

async fn enable(app: &AppHandle, names: &[String], lan_ports: Vec<u16>, consent: bool, require_us: bool) -> Result<(), Fault> {
    let state = app.state::<AppState>();
    let iso = &state.isolation;
    if !consent {
        return Err("需要先确认影响范围".into());
    }
    let names = check_selection(names)?;
    iso.step("检查条件");
    let status = iso.refresh().await?;
    if status.other_owner {
        return Err(Fault::Refused(Code::OwnerMismatch.into()));
    }
    if status.phase != Phase::Idle {
        return Err(Fault::Refused(Code::AlreadyEnabled.into()));
    }
    if !status.supported {
        return Err(Fault::Refused(Code::PlatformUnsupported.into()));
    }
    if !status.authorized {
        return Err("请先由管理员授权当前用户使用隔离".into());
    }
    if state.protection.enabled() {
        return Err("请先关闭 Claude 专用线路，再开启严格隔离".into());
    }
    if matches!(state.connection.status().phase.as_str(), "connecting" | "disconnecting") {
        return Err("正在连接或断开，请稍候再试".into());
    }
    let profile = state.settings().active_profile.ok_or("请先导入并选择订阅")?;
    let managed = state.profiles.lock().unwrap().items.iter().any(|p| p.managed && p.id == profile);
    let not_after = if managed {
        match account::isolation_terms(app) {
            account::Terms::Stop(_, reason) => return Err(reason.into()),
            account::Terms::Allowed { until } => until,
        }
    } else {
        None
    };
    let nodes = raw_nodes(&state)?;
    let picked = names.iter().map(|n| pick(&nodes, n)).collect::<Result<Vec<_>, _>>()?;

    let restore = Restore { core_running: core::is_alive(&state), user_stopped: core::user_stopped(&state) };
    let result = prepare_and_arm(app, &names, picked, lan_ports, not_after, &profile, managed, restore, require_us).await;
    if let Err(e) = result {
        // 没开成：刚才为了核验启动的内核停掉，一切照旧
        if !iso.active() && !restore.core_running {
            let _core = state.op_lock.lock().await;
            core::stop(&state);
            state.user_stopped.store(restore.user_stopped, Ordering::SeqCst);
        }
        return Err(e);
    }
    take_over(app).await
}

#[allow(clippy::too_many_arguments)]
async fn prepare_and_arm(app: &AppHandle, names: &[String], picked: Vec<Value>, lan_ports: Vec<u16>, not_after: Option<i64>, profile: &str, managed: bool, restore: Restore, require_us: bool) -> Result<(), Fault> {
    let state = app.state::<AppState>();
    let iso = &state.isolation;
    if !core::is_alive(&state) {
        iso.step("启动内核核验节点");
        emit(app);
        let _core = state.op_lock.lock().await;
        core::start(&state).await?;
    }
    // 同时核验：连得通，并且知道实际连的是哪个地址
    let mut checks = tokio::task::JoinSet::new();
    for (i, name) in names.iter().enumerate() {
        let (s, name) = (state.settings(), name.clone());
        checks.spawn(async move { (i, core_pin(s, name).await) });
    }
    let mut endpoints: Vec<Result<SocketAddrV4, String>> = vec![Err("核验中断".into()); names.len()];
    for done in 0..names.len() {
        iso.step(format!("核验节点（{done}/{}）", names.len()));
        emit(app);
        if let Some(Ok((i, result))) = checks.join_next().await {
            endpoints[i] = result;
        }
    }
    let mut pinned = vec![];
    let mut failed = vec![];
    for (i, ((name, raw), endpoint)) in names.iter().zip(&picked).zip(endpoints).enumerate() {
        let checked = match endpoint {
            Ok(endpoint) => node::pin(raw, endpoint).and_then(|n| node::validate(&n, i + 1, iso.limits()).map(|_| n)).map_err(|e| e.to_string()),
            Err(e) => Err(e),
        };
        match checked {
            Ok(n) => pinned.push(n),
            Err(e) => failed.push(format!("「{name}」{e}")),
        }
    }
    if !failed.is_empty() {
        return Err(format!("有节点不能用于隔离，请去掉后再开启：{}", failed.join("；")).into());
    }
    let region = if require_us { Some(verify_regions(app, names).await?) } else { None };
    iso.step("保存流量统计");
    emit(app);
    keep_usage(app, profile).await;

    iso.step("准备");
    emit(app);
    let receipt = iso.write(Action::Prepare { nodes: pinned, lan: LanInput { ports: lan_ports }, not_after }).await?;
    let plan = receipt.plan.ok_or(Fault::NoAnswer("应答不完整".into()))?;
    {
        let mut i = iso.inner.lock().unwrap();
        i.record = Record { armed: false, nodes: names.to_vec(), profile: Some(profile.into()), managed, restore: Some(restore), region };
    }
    // 记不下来就不开：之后认不出节点，也恢复不了原来的状态
    iso.save_record()?;
    iso.step("装上阻断规则");
    emit(app);
    let armed = iso.write(Action::Arm { plan_id: plan.plan_id, policy_version: plan.policy_version, consent: true }).await;
    if matches!(armed, Err(Fault::NoAnswer(_))) {
        // 不知道成没成：按开着算，等联系上再看
        iso.inner.lock().unwrap().record.armed = true;
        let _ = iso.save_record();
    }
    armed.map(|_| ())
}

/// 经每个节点查询出口地区，都是美国才开。和 Claude 专用线路用同一套核验：两家来源一致才算
async fn verify_regions(app: &AppHandle, names: &[String]) -> Result<Region, Fault> {
    let state = app.state::<AppState>();
    let iso = &state.isolation;
    iso.step("核验出口地区");
    emit(app);
    let mut checks = tokio::task::JoinSet::new();
    for (i, name) in names.iter().enumerate() {
        let (s, name) = (state.settings(), name.clone());
        checks.spawn(async move { (i, crate::protection::verify_with(&s, &name).await.map(|_| ())) });
    }
    let mut results: Vec<Result<(), String>> = vec![Err("核验中断".into()); names.len()];
    while let Some(done) = checks.join_next().await {
        if let Ok((i, result)) = done {
            results[i] = result;
        }
    }
    region_failure(names, &results).map_or(Ok(Region { country: "US".into(), verified_at: crate::profiles::now() }), |e| Err(e.into()))
}

/// 没通过核验的节点和原因。原因去掉前面的错误代码
fn region_failure(names: &[String], results: &[Result<(), String>]) -> Option<String> {
    let failed: Vec<String> = names.iter().zip(results).filter_map(|(name, r)| r.as_ref().err().map(|e| format!("「{name}」{}", e.split_once(": ").map_or(e.as_str(), |(_, m)| m)))).collect();
    (!failed.is_empty()).then(|| format!("有节点没有通过美国出口核验，请去掉后再开启：{}", failed.join("；")))
}

/// 阻断已经确认：停掉普通接管和普通内核，再启动隔离内核。
async fn take_over(app: &AppHandle) -> Result<(), Fault> {
    let state = app.state::<AppState>();
    let iso = &state.isolation;
    iso.step("停止普通代理");
    emit(app);
    if matches!(state.connection.status().phase.as_str(), "connected" | "connecting") {
        let _ = crate::connection::disconnect_proxy(app.clone()).await;
    }
    commands::stop_core(app.clone()).await.map_err(|e| format!("公网已阻断，但普通代理没能停下：{e}"))?;
    iso.step("启动隔离代理");
    emit(app);
    iso.write(Action::Activate { policy_version: iso.version() }).await.map(|_| ())
}

/// 停普通内核之前：把还没报的流量报上去，记下当前小时的统计，隔离期间接着算。
async fn keep_usage(app: &AppHandle, profile: &str) {
    let state = app.state::<AppState>();
    let found = state.profiles.lock().unwrap().items.iter().find(|p| p.id == profile).cloned();
    let Some(p) = found.filter(|p| p.panel.as_ref().is_some_and(|l| l.reporting())) else { return };
    let _ = tokio::time::timeout(Duration::from_secs(8), panel::report(app, profile)).await;
    // 刚才没报成的小时也要留着，所以从还没报完的地方开始
    let base = panel::exported(&state, &p).await.unwrap_or_default();
    let normal = match account::traffic_day_start(app) {
        Some(from) => panel::core_bytes(&state, &p, from).await.map(|bytes| (from, bytes)),
        None => None,
    };
    state.isolation.inner.lock().unwrap().ledger.open(profile, base, normal);
    state.isolation.save_ledger(true);
}

// —— 关闭 ——

async fn disable(app: &AppHandle) -> Result<(), Fault> {
    let state = app.state::<AppState>();
    let iso = &state.isolation;
    iso.step("检查状态");
    let status = iso.refresh().await?;
    if status.phase == Phase::Idle {
        after_disable(app).await;
        return Ok(());
    }
    if status.other_owner {
        return Err(Fault::Refused(Code::OwnerMismatch.into()));
    }
    if let Some(e) = status.error.filter(|e| e.code == Code::JournalCorrupt) {
        return Err(Fault::Refused(e));
    }
    if status.phase == Phase::Arming {
        return Err("正在撤销没完成的开启，请稍候；一直不结束时用管理员恢复".into());
    }
    if matches!(status.phase, Phase::Blocked | Phase::Activating | Phase::Active | Phase::Disabling) {
        iso.step("停止隔离代理，还原路由和 DNS");
        emit(app);
        iso.write(Action::BeginDisable { policy_version: iso.version() }).await?;
        // 最后一点流量记下来
        iso.save_ledger(true);
    }
    iso.step("确认普通设置");
    emit(app);
    // 普通代理一直停着，这里再确认一次。系统代理还原不了时也要把内核停掉再放开，并说明原因：
    // 用户要的是恢复上网，不能因为系统代理被别的程序改过就一直断网
    let notice = commands::stop_core(app.clone()).await.err();
    if notice.is_some() {
        let _core = state.op_lock.lock().await;
        core::stop_by_user(&state);
        if core::is_alive(&state) {
            return Err("普通内核停不下来，阻断保留".into());
        }
    }
    iso.step("移除阻断规则");
    emit(app);
    iso.write(Action::FinishDisable { policy_version: iso.version(), restored: true }).await?;
    after_disable(app).await;
    if let Some(e) = notice {
        let _ = app.emit("core-error", format!("隔离已关闭，但系统代理没能还原，请在系统设置里检查：{e}"));
    }
    Ok(())
}

/// 隔离已经解除：清掉记录，普通内核恢复成开启前的样子。不自动连接，由用户决定。
async fn after_disable(app: &AppHandle) {
    let state = app.state::<AppState>();
    let iso = &state.isolation;
    let _ = iso.refresh().await;
    if iso.active() {
        return;
    }
    let restore = {
        let mut i = iso.inner.lock().unwrap();
        std::mem::take(&mut i.record).restore
    };
    if let Err(e) = iso.save_record() {
        log::warn!("{e}");
    }
    iso.save_ledger(true);
    let Some(restore) = restore else { return };
    iso.step("恢复普通内核");
    emit(app);
    if restore.core_running && !restore.user_stopped {
        if let Err(e) = commands::restart_core_inner(app).await {
            let _ = app.emit("core-error", format!("隔离已关闭，普通内核没能启动：{e}"));
        }
    } else {
        state.user_stopped.store(restore.user_stopped, Ordering::SeqCst);
    }
}

// —— 账号 ——

/// 账号状态变了：过一会儿按它暂停或恢复隔离代理。排队中的不重复排。
pub fn sync_access_soon(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !state.isolation.active_here() || state.isolation.syncing.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let _gate = state.isolation.gate.lock().await;
        // 先放开再判断：判断期间又变了的会再排一次
        state.isolation.syncing.store(false, Ordering::SeqCst);
        if let Err(e) = sync_access(&app).await {
            log::warn!("按账号状态更新隔离失败: {e}");
        }
        emit(&app);
    });
}

async fn sync_access(app: &AppHandle) -> Result<(), Fault> {
    let state = app.state::<AppState>();
    let iso = &state.isolation;
    let status = iso.refresh().await?;
    if status.other_owner || !matches!(status.phase, Phase::Blocked | Phase::Activating | Phase::Active) {
        return Ok(());
    }
    let managed = iso.inner.lock().unwrap().record.managed;
    let terms = if managed { account::isolation_terms(app) } else { account::Terms::Allowed { until: None } };
    match plan_access(&status, &terms, profiles::now()) {
        Access::Stop(reason, text) => {
            iso.inner.lock().unwrap().access = Some(text);
            if status.suspended != Some(reason) {
                iso.update(Change::Suspend { reason }).await?;
            }
        }
        Access::Run { not_after, resume } => {
            iso.inner.lock().unwrap().access = None;
            if let Some(not_after) = not_after {
                iso.update(Change::NotAfter { not_after }).await?;
            }
            if resume {
                iso.update(Change::Resume {}).await?;
            }
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Access {
    Stop(SuspendReason, String),
    /// not_after 为 Some 表示要通知服务新的期限
    Run { not_after: Option<Option<i64>>, resume: bool },
}

fn plan_access(status: &Status, terms: &account::Terms, now: i64) -> Access {
    match terms {
        account::Terms::Stop(reason, text) => Access::Stop(*reason, text.clone()),
        account::Terms::Allowed { until } if until.is_some_and(|t| t <= now) => Access::Stop(SuspendReason::Expired, "使用期限已过，请续费后刷新账号".into()),
        account::Terms::Allowed { until } => {
            let changed = match (status.not_after, *until) {
                // 快到旧期限了，或者差得多，才值得写一次；缩短的马上写
                (Some(old), Some(new)) => new < old || new - old >= NOT_AFTER_SLACK || (new > old && old - now < 2 * NOT_AFTER_SLACK),
                (old, new) => old != new,
            };
            Access::Run { not_after: changed.then_some(*until), resume: status.suspended.is_some() }
        }
    }
}

// —— 命令 ——

async fn run<F: std::future::Future<Output = Result<(), Fault>>>(app: &AppHandle, op: &'static str, work: F) -> Result<View, String> {
    let state = app.state::<AppState>();
    // 定时检查也会短暂占用，等它一会儿；真有操作在进行就不排队
    let Ok(_gate) = tokio::time::timeout(Duration::from_secs(8), state.isolation.gate.lock()).await else { return Err("正在处理上一个操作，请稍候".into()) };
    state.isolation.begin(op);
    emit(app);
    let result = work.await;
    let _ = state.isolation.refresh().await;
    state.isolation.save_ledger(true);
    state.isolation.end(result.as_ref().err().map(|e| e.to_string()));
    emit(app);
    result.map_err(|e| e.to_string())?;
    Ok(state.isolation.view())
}

#[tauri::command]
pub async fn isolation_status(app: AppHandle) -> View {
    let state = app.state::<AppState>();
    if state.isolation.transport.is_some() {
        let _ = state.isolation.refresh().await;
    }
    state.isolation.view()
}

#[tauri::command]
pub fn isolation_candidates(state: State<'_, AppState>) -> Result<Vec<Candidate>, String> {
    let nodes = raw_nodes(&state)?;
    Ok(nodes
        .iter()
        .map(|(name, _)| match pick(&nodes, name) {
            Ok(_) => Candidate { name: name.clone(), ok: true, reason: None },
            Err(e) => Candidate { name: name.clone(), ok: false, reason: Some(e.split_once('：').map_or(e.clone(), |(_, r)| r.to_string())) },
        })
        .collect())
}

#[tauri::command]
pub async fn isolation_enable(app: AppHandle, nodes: Vec<String>, lan_ports: Vec<u16>, consent: bool, require_us: Option<bool>) -> Result<View, String> {
    run(&app, "enable", enable(&app, &nodes, lan_ports, consent, require_us.unwrap_or(false))).await
}

#[tauri::command]
pub async fn isolation_disable(app: AppHandle) -> Result<View, String> {
    run(&app, "disable", disable(&app)).await
}

/// 公网已阻断、代理没起来时再试一次
#[tauri::command]
pub async fn isolation_retry(app: AppHandle) -> Result<View, String> {
    run(&app, "retry", async {
        app.state::<AppState>().isolation.refresh().await?;
        take_over(&app).await
    })
    .await
}

#[tauri::command]
pub async fn isolation_set_nodes(app: AppHandle, nodes: Vec<String>) -> Result<View, String> {
    run(&app, "nodes", async {
        let state = app.state::<AppState>();
        let iso = &state.isolation;
        let names = check_selection(&nodes)?;
        if iso.inner.lock().unwrap().record.region.is_some() {
            return Err("开启时要求了美国出口，隔离期间没法核验新节点。请先关闭隔离，选好节点后重新开启".into());
        }
        iso.step("检查节点");
        iso.refresh().await?;
        let all = raw_nodes(&state)?;
        let mut pinned = vec![];
        for (i, name) in names.iter().enumerate() {
            let raw = pick(&all, name)?;
            let endpoint = resolve_pin(&raw).await.map_err(|e| format!("节点「{name}」：{e}"))?;
            let n = node::pin(&raw, endpoint).map_err(|e| format!("节点「{name}」：{e}"))?;
            node::validate(&n, i + 1, iso.limits()).map_err(|e| format!("节点「{name}」：{e}"))?;
            pinned.push(n);
        }
        iso.step("切换节点");
        emit(&app);
        iso.update(Change::Nodes { nodes: pinned }).await?;
        iso.inner.lock().unwrap().record.nodes = names;
        iso.save_record()?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn isolation_set_lan(app: AppHandle, ports: Vec<u16>) -> Result<View, String> {
    run(&app, "lan", async {
        let iso = &app.state::<AppState>().isolation;
        iso.step("更新局域网放行");
        iso.refresh().await?;
        iso.update(Change::Lan { lan: LanInput { ports } }).await
    })
    .await
}

/// 请管理员安装隔离服务、授权当前用户
#[tauri::command]
pub async fn isolation_authorize(app: AppHandle) -> Result<View, String> {
    run(&app, "authorize", async {
        let iso = &app.state::<AppState>().isolation;
        iso.step("等待管理员授权");
        emit(&app);
        let transport = iso.transport.clone().ok_or(Fault::Missing)?;
        tokio::task::spawn_blocking(move || transport.setup()).await.map_err(|_| Fault::Local("授权没有完成".into()))??;
        // 刚装好的服务要一会儿才应答
        for _ in 0..20 {
            if iso.refresh().await.is_ok_and(|s| s.authorized) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        Err("授权没有生效，请确认用的是安装版的 AuraClash".into())
    })
    .await
}

/// 离线恢复：不管状态如何都移除隔离的规则。需要管理员身份
#[tauri::command]
pub async fn isolation_recover(app: AppHandle) -> Result<View, String> {
    run(&app, "recover", async {
        let iso = &app.state::<AppState>().isolation;
        iso.step("移除阻断规则，还原网络设置");
        let result = match iso.transport.clone() {
            Some(t) => tokio::task::spawn_blocking(move || t.recover()).await.map_err(|_| Fault::Local("恢复没有完成".into()))?,
            None => Err(TransportError::Missing),
        };
        match result {
            // 服务已经卸载，没有什么可移除的：只清掉本机的记录
            Err(TransportError::Missing) => {
                iso.inner.lock().unwrap().record.armed = false;
                after_disable(&app).await;
                Ok(())
            }
            Err(TransportError::Failed(why)) => Err(Fault::Local(why)),
            Ok(()) => {
                after_disable(&app).await;
                Ok(())
            }
        }
    })
    .await
}

#[cfg(test)]
mod tests;
