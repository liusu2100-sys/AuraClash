//! 严格隔离：全机公网流量只经批准的代理节点，代理出问题时保持阻断。
//!
//! 这个库是平台无关的部分，由以系统权限运行的服务使用，界面只通过 [`protocol`] 里的结构化请求和它通信：
//!
//! - [`node`]：只接受能固定到一个公网 IPv4、启用证书校验的单跳 TCP 节点；
//! - [`config`]：由服务自己生成内核配置，不含任何直连规则，订阅改规则影响不到它；
//! - [`policy`]：阻断规则的平台无关描述，真正的 PF、WFP 规则由各平台后端翻译；
//! - [`engine`]：启停事务。先阻断再交接，失败保持阻断，关闭分两步，每一步先写恢复记录；
//! - [`service`]：请求的大小、格式、身份和幂等检查。
//!
//! 设计和验收范围见仓库的 docs/NETWORK_ISOLATION.md。

pub mod config;
pub mod engine;
pub mod node;
pub mod platform;
pub mod policy;
pub mod protocol;
pub mod service;

#[cfg(feature = "fake")]
pub mod fake;
