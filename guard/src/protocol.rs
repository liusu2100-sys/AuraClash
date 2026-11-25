//! 界面和系统服务之间的协议。一行一个 JSON，请求和应答都有大小上限。
//!
//! 写操作都带 `operationId`：应答丢了可以用同一个编号重发，服务返回第一次的结果，不会重复执行。
//! 除了 `prepare` 和 `recover`，写操作都带 `policyVersion`，和服务手上的不一致就拒绝，防止旧界面覆盖新状态。

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL: u32 = 1;
/// 请求和应答的最大字节数
pub const MAX_FRAME: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    /// 32 位小写十六进制。`status` 可以为空
    #[serde(default)]
    pub operation_id: String,
    pub action: Action,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Action {
    Status {},
    /// 校验节点和系统能力，记下现在的网络设置，返回有时效的 planId。不改任何设置
    Prepare {
        nodes: Vec<Value>,
        #[serde(default)]
        lan: LanInput,
        /// 最晚用到什么时候（Unix 秒）。过了以后停代理、保持阻断
        #[serde(default)]
        not_after: Option<i64>,
    },
    /// 装上阻断规则并记住“要隔离”。成功后公网已断，等界面停掉普通接管再 activate
    Arm { plan_id: String, policy_version: u64, consent: bool },
    /// 启动隔离内核，接管路由和 DNS，验证出网
    Activate { policy_version: u64 },
    Update { policy_version: u64, change: Change },
    /// 停隔离内核、撤销路由和 DNS，规则仍然阻断
    BeginDisable { policy_version: u64 },
    /// 界面确认普通设置已恢复后，移除规则
    FinishDisable { policy_version: u64, restored: bool },
    /// 离线恢复：不管状态如何都移除本功能的规则。需要管理员身份
    Recover {},
}

impl Action {
    pub fn name(&self) -> &'static str {
        match self {
            Action::Status {} => "status",
            Action::Prepare { .. } => "prepare",
            Action::Arm { .. } => "arm",
            Action::Activate { .. } => "activate",
            Action::Update { .. } => "update",
            Action::BeginDisable { .. } => "beginDisable",
            Action::FinishDisable { .. } => "finishDisable",
            Action::Recover {} => "recover",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum Change {
    Nodes { nodes: Vec<Value> },
    Lan { lan: LanInput },
    NotAfter { not_after: Option<i64> },
    /// 停代理，保持阻断（流量用完、到期、停用）
    Suspend { reason: SuspendReason },
    Resume {},
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SuspendReason {
    /// 流量用完
    Traffic,
    /// 套餐到期、停用，或者离线太久
    Expired,
    /// 客户端版本太旧
    Outdated,
}

/// 局域网远程：只放行本机这些端口的回包，目标限本机直连的私有网段
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LanInput {
    #[serde(default)]
    pub ports: Vec<u16>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Idle,
    /// 正在装阻断规则
    Arming,
    /// 公网已阻断，代理没在用
    Blocked,
    /// 正在启动隔离内核
    Activating,
    Active,
    /// 隔离内核已停，等界面恢复普通设置
    Disabling,
    /// 正在移除规则
    Removing,
}

/// 防直连规则的状态。和“接管”“代理连通”分开显示，哪个都不能代替另一个
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Guard {
    #[default]
    Off,
    /// 刚读回系统规则，和预期一致
    Confirmed,
    /// 应该有规则，但读不到或对不上
    Unconfirmed,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Capture {
    #[default]
    Off,
    Ready,
    Broken,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Probe {
    #[default]
    Unknown,
    Ok,
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Code {
    ProtocolUnsupported,
    RequestInvalid,
    CallerDenied,
    AdminRequired,
    OwnerMismatch,
    /// 同一个操作编号，内容却不一样
    OperationMismatch,
    StaleVersion,
    PlanExpired,
    ConsentRequired,
    AlreadyEnabled,
    NotEnabled,
    WrongPhase,
    NodeRejected,
    LanRejected,
    /// 系统里有别的 VPN、TUN 或不兼容的防火墙规则
    PlatformConflict,
    PlatformUnsupported,
    /// 普通接管还没停
    CaptureConflict,
    JournalFailed,
    JournalCorrupt,
    RulesFailed,
    /// 规则装上了但读回不一致，或者被别的程序改过
    RulesUnconfirmed,
    /// 装规则失败，而且没能确认撤干净
    ArmUnconfirmed,
    CoreConfigRejected,
    CoreFailed,
    CoreExited,
    CaptureFailed,
    ReleaseFailed,
    RestoreUnconfirmed,
    ProbeFailed,
    Suspended,
    Expired,
    NetworkUnavailable,
    /// 部分恢复：规则已移除，其他设置没能全部还原
    PartialRecovery,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub code: Code,
    /// 给排查用的补充，不含节点凭据和地址
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Failure {
    pub fn new(code: Code) -> Self {
        Failure { code, detail: None }
    }
    pub fn with(code: Code, detail: impl Into<String>) -> Self {
        Failure { code, detail: Some(detail.into()) }
    }
}

impl From<Code> for Failure {
    fn from(code: Code) -> Self {
        Failure::new(code)
    }
}

/// 正在执行的写操作
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Running {
    pub operation_id: String,
    pub op: String,
    /// 进行到哪一步
    pub step: String,
    pub elapsed_seconds: u64,
}

/// 隔离内核经代理的累计流量，从开启时算起，服务重启不清零。普通内核这时停着，流量保护靠它计量
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Usage {
    /// 每次开启一个新编号，编号变了就从 0 算起
    pub id: String,
    pub up: u64,
    pub down: u64,
}

/// 脱敏后的状态：没有节点地址、凭据和名称，节点只有序号
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Status {
    /// 这个平台的后端能不能用
    pub supported: bool,
    pub phase: Phase,
    pub guard: Guard,
    pub capture: Capture,
    pub proxy_probe: Probe,
    /// 隔离内核就绪了多久
    pub uptime_seconds: u64,
    pub policy_version: u64,
    pub node_count: u32,
    pub lan_ports: Vec<u16>,
    pub not_after: Option<i64>,
    pub suspended: Option<SuspendReason>,
    pub usage: Usage,
    pub running: Option<Running>,
    pub last_operation_id: Option<String>,
    pub error: Option<Failure>,
    /// 保护属于本机另一个用户
    pub other_owner: bool,
    /// 调用方能不能操作。不能时要先由管理员授权
    pub authorized: bool,
    /// 哪些能力在这个平台上验收过。没验收的界面要写明
    pub coverage: Coverage,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Coverage {
    pub runtime: bool,
    pub boot: bool,
    pub network_change: bool,
    pub sleep: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub version: u32,
    pub ok: bool,
    #[serde(default)]
    pub operation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanReceipt>,
    pub status: Status,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanReceipt {
    pub plan_id: String,
    pub policy_version: u64,
    pub expires_in_seconds: u64,
    pub node_count: u32,
    /// 本机直连的私有网段有几个，0 表示局域网远程放行不了任何网段
    pub lan_networks: u32,
}

pub fn valid_operation_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
