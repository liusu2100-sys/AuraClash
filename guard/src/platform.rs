//! 平台后端要实现的操作。引擎只通过它动系统，测试用 [`crate::fake`] 代替。
//!
//! 约定：每个写操作要么完整生效、要么报错；报错时是否生效由调用方按“不确定”处理，再读回确认。

use crate::config::Layout;
use crate::policy::{Network, Policy, RuleSet};
use crate::protocol::{Coverage, Failure, Phase, Usage};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type Outcome<T> = Result<T, Failure>;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Clock {
    /// Unix 秒，用户可以改
    pub wall: i64,
    /// 单调时钟（秒），开机后从 0 开始
    pub mono: u64,
}

/// 启用前的网络设置，关闭时用来还原。内容由平台决定，引擎不解释
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Snapshot(pub Value);

/// 写在系统目录里的恢复记录，只有系统权限能读写
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Journal {
    pub version: u32,
    pub phase: Phase,
    /// 启用它的本机用户
    pub owner: u32,
    pub policy: Policy,
    /// 正在切换到的新策略。切换没完成时按旧策略恢复
    pub pending: Option<Policy>,
    pub snapshot: Snapshot,
    /// 成功启动过：服务重启、开机后要自动启动代理
    pub want_active: bool,
    /// 见过的最晚时间，防止把系统时间调回去
    pub seen: i64,
    #[serde(default)]
    pub usage: Usage,
    /// 最近的写操作和结果，应答丢了可以重发
    pub operations: Vec<Operation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Operation {
    pub id: String,
    /// 请求内容的摘要，同一编号内容不同时拒绝
    pub digest: String,
    pub error: Option<Failure>,
}

pub enum Loaded {
    None,
    Journal(Box<Journal>),
    /// 有记录但读不出来：按“要隔离”处理，保持阻断
    Corrupt,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tun {
    pub name: String,
}

pub trait Platform: Send {
    fn supported(&self) -> bool;
    fn coverage(&self) -> Coverage;
    fn layout(&self) -> Layout;
    fn clock(&self) -> Clock;
    /// 随机编号（32 位小写十六进制）
    fn random_id(&mut self) -> String;

    // —— 恢复记录 ——
    fn load(&mut self) -> Outcome<Loaded>;
    /// 原子替换并落盘
    fn save(&mut self, journal: &Journal) -> Outcome<()>;
    /// 正常结束时删除
    fn erase(&mut self) -> Outcome<()>;
    /// 读不出来的记录挪走留着排查，不再影响启动
    fn archive_corrupt(&mut self) -> Outcome<()>;

    // —— 检查 ——
    /// 系统有没有不兼容的 VPN、防火墙规则；返回现在的物理网卡和直连网段
    fn preflight(&mut self) -> Outcome<Network>;
    fn network(&mut self) -> Outcome<Network>;
    /// 记下现在的 DNS、路由等设置，供关闭时还原
    fn snapshot(&mut self) -> Outcome<Snapshot>;
    /// 普通接管（别的 TUN、本应用的普通内核）还在不在。返回它的名字
    fn foreign_capture(&mut self) -> Outcome<Option<String>>;

    // —— 阻断规则 ——
    /// 原子地整套替换，只动本功能自己的规则
    fn firewall(&mut self, rules: &RuleSet) -> Outcome<()>;
    /// 读回系统规则，和预期完全一致才返回真
    fn firewall_matches(&mut self, rules: &RuleSet) -> Outcome<bool>;
    fn firewall_remove(&mut self) -> Outcome<()>;
    fn firewall_absent(&mut self) -> Outcome<bool>;
    /// 切断规则装上之前就建立的公网连接，局域网远程会话留着
    fn cut_existing(&mut self) -> Outcome<()>;

    // —— 隔离内核 ——
    fn core_check(&mut self, config: &Value) -> Outcome<()>;
    fn core_start(&mut self, config: &Value) -> Outcome<Tun>;
    fn core_reload(&mut self, config: &Value) -> Outcome<()>;
    fn core_stop(&mut self) -> Outcome<()>;
    fn core_alive(&mut self) -> bool;
    /// 隔离内核这次启动以来经代理的上传、下载字节数
    fn core_usage(&mut self) -> Outcome<(u64, u64)>;

    // —— 接管 ——
    fn capture(&mut self, tun: &Tun) -> Outcome<()>;
    /// 撤销路由和 DNS，按快照还原
    fn release(&mut self, snapshot: &Snapshot) -> Outcome<()>;
    fn released(&mut self, snapshot: &Snapshot) -> Outcome<bool>;
    /// 经 TUN 做一次外部连通性探测
    fn probe(&mut self, tun: &Tun) -> Outcome<bool>;
}
