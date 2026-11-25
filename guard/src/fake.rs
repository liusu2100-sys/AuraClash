//! 内存里的假平台。给每一次平台调用编号，可以指定第几次出错、出错前还是出错后生效、或者服务当场崩溃；
//! 每次调用后检查不变式，违反了就记下来。

use crate::config::{has_direct_path, Layout};
use crate::node::Endpoint;
use crate::platform::*;
use crate::policy::{Network, Prefix, RuleSet, Stage, Uplink};
use crate::protocol::{Code, Coverage, Failure, Phase};
use serde_json::{json, Value};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 报错，没有生效
    ErrBefore,
    /// 生效了，但报错
    ErrAfter,
    /// 服务在调用前崩溃
    CrashBefore,
    /// 服务在调用后崩溃
    CrashAfter,
}

pub struct World {
    pub disk: Option<Journal>,
    pub disk_corrupt: bool,
    pub rules: Option<RuleSet>,
    pub core: Option<Value>,
    pub captured: bool,
    pub foreign: Option<String>,
    pub network: Network,
    pub wall: i64,
    pub mono: u64,
    pub probe_ok: bool,
    pub supported: bool,
    pub conflict: Option<String>,
    /// 隔离内核这次启动以来的流量
    pub usage: (u64, u64),
    /// 内核不认的节点地址
    pub bad_node: Option<Ipv4Addr>,
    pub calls: usize,
    pub log: Vec<&'static str>,
    pub fault: Option<(usize, Mode)>,
    /// 从第几次调用起，这个接口一直报错（磁盘满、系统接口坏掉）
    pub broken: Option<(usize, &'static str)>,
    pub crashed: bool,
    pub violations: Vec<String>,
    /// 用户明确要恢复，允许移除规则
    pub recovering: bool,
    /// 服务还没起来（开机到服务启动之间）
    pub booting: bool,
    ids: u32,
}

impl World {
    fn new() -> Self {
        World {
            disk: None,
            disk_corrupt: false,
            rules: None,
            core: None,
            captured: false,
            foreign: None,
            network: network("n1", "en0", [192, 168, 6, 20]),
            wall: 1_800_000_000,
            mono: 1000,
            probe_ok: true,
            supported: true,
            conflict: None,
            usage: (0, 0),
            bad_node: None,
            calls: 0,
            log: vec![],
            fault: None,
            broken: None,
            crashed: false,
            violations: vec![],
            recovering: false,
            booting: false,
            ids: 0,
        }
    }

    /// 磁盘上的记录说“要隔离”
    pub fn promised(&self) -> bool {
        self.disk_corrupt || self.disk.as_ref().is_some_and(|j| matches!(j.phase, Phase::Blocked | Phase::Activating | Phase::Active | Phase::Disabling))
    }

    fn approved(&self) -> Vec<Endpoint> {
        self.disk.iter().flat_map(|j| j.policy.endpoints().into_iter().chain(j.pending.iter().flat_map(|p| p.endpoints()))).collect()
    }

    fn check(&mut self, after: &str) {
        let mut bad = vec![];
        if self.promised() && !self.recovering && !self.booting && self.rules.is_none() {
            bad.push("承诺了隔离，却没有阻断规则".to_string());
        }
        let approved = self.approved();
        if let Some(r) = &self.rules {
            if let Some(e) = r.endpoints.iter().find(|e| !approved.contains(e)) {
                bad.push(format!("放行了没批准的端点 {e:?}"));
            }
            if r.stage == Stage::Sealed && (!r.endpoints.is_empty() || r.tun.is_some()) {
                bad.push("收紧时还有放行".into());
            }
            if r.stage == Stage::Full && self.core.is_some() && r.tun.as_deref() != Some("utun66") {
                bad.push("放行的 TUN 不是隔离内核的".into());
            }
        }
        if let Some(c) = &self.core {
            if has_direct_path(c) {
                bad.push("内核配置能直连".into());
            }
            let servers = c["proxies"].as_array().cloned().unwrap_or_default();
            // 恢复时先保证规则移除，内核停不掉会如实报“部分恢复”
            if !self.recovering && servers.iter().any(|p| !approved.iter().any(|e| p["server"] == json!(e.ip.to_string()))) {
                bad.push("内核用了没批准的节点".into());
            }
            if self.foreign.is_some() {
                bad.push("普通接管还在就启动了隔离内核".into());
            }
        }
        self.violations.extend(bad.into_iter().map(|b| format!("第 {} 次调用 {after} 之后：{b}", self.calls)));
    }

    /// 服务重启。`machine` 为真时整机重启：内核、TUN、路由都没了，`keep_rules` 决定系统规则还在不在
    pub fn reboot(&mut self, machine: bool, keep_rules: bool) {
        self.crashed = false;
        self.fault = None;
        self.booting = true;
        if machine {
            self.core = None;
            self.mono = 5;
            if !keep_rules {
                self.rules = None;
            }
        }
    }

    pub fn clean(&self) -> Result<(), String> {
        let mut left = vec![];
        if self.rules.is_some() {
            left.push("规则");
        }
        if self.disk.is_some() || self.disk_corrupt {
            left.push("恢复记录");
        }
        if self.core.is_some() {
            left.push("内核");
        }
        if self.captured {
            left.push("路由和 DNS");
        }
        if left.is_empty() { Ok(()) } else { Err(left.join("、")) }
    }
}

pub fn network(id: &str, interface: &str, ip: [u8; 4]) -> Network {
    Network { id: id.into(), uplinks: vec![Uplink { interface: interface.into(), prefixes: Prefix::private(Ipv4Addr::from(ip), 24).into_iter().collect() }], bridges: vec![] }
}

#[derive(Clone)]
pub struct Fake(Arc<Mutex<World>>);

impl Default for Fake {
    fn default() -> Self {
        Fake(Arc::new(Mutex::new(World::new())))
    }
}

impl Fake {
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn call<T>(&self, name: &'static str, f: impl FnOnce(&mut World) -> Outcome<T>) -> Outcome<T> {
        let mut w = self.world();
        if w.crashed {
            return Err(Failure::with(Code::JournalFailed, "服务已崩溃"));
        }
        w.calls += 1;
        w.log.push(name);
        if w.broken.is_some_and(|(from, what)| w.calls >= from && what == name) {
            return Err(Failure::with(Code::RulesFailed, "注入的持续错误"));
        }
        let mode = w.fault.filter(|(at, _)| *at == w.calls).map(|(_, m)| m);
        match mode {
            Some(Mode::ErrBefore) => return Err(Failure::with(Code::RulesFailed, "注入的错误")),
            Some(Mode::CrashBefore) => {
                w.crashed = true;
                return Err(Failure::with(Code::JournalFailed, "服务已崩溃"));
            }
            _ => {}
        }
        let out = f(&mut w);
        w.check(name);
        match mode {
            Some(Mode::ErrAfter) => Err(Failure::with(Code::RulesFailed, "注入的错误")),
            Some(Mode::CrashAfter) => {
                w.crashed = true;
                Err(Failure::with(Code::JournalFailed, "服务已崩溃"))
            }
            _ => out,
        }
    }
}

impl Platform for Fake {
    fn supported(&self) -> bool {
        self.world().supported
    }
    fn coverage(&self) -> Coverage {
        Coverage::default()
    }
    fn layout(&self) -> Layout {
        Layout { dns_listen: "127.77.0.1:53".into(), tun_device: Some("utun66".into()), tun_fd: None, mtu: 1400, auto_route: false, auto_detect: true, dns_mode: "disabled" }
    }
    fn clock(&self) -> Clock {
        let w = self.world();
        Clock { wall: w.wall, mono: w.mono }
    }
    fn random_id(&mut self) -> String {
        let mut w = self.world();
        w.ids += 1;
        format!("{:032x}", w.ids)
    }
    fn load(&mut self) -> Outcome<Loaded> {
        self.call("load", |w| {
            Ok(if w.disk_corrupt {
                Loaded::Corrupt
            } else {
                w.disk.clone().map_or(Loaded::None, |j| Loaded::Journal(Box::new(j)))
            })
        })
    }
    fn save(&mut self, journal: &Journal) -> Outcome<()> {
        // 真实后端会存成 JSON，这里也走一遍，保证能读回来
        let copy: Journal = serde_json::from_slice(&serde_json::to_vec(journal).expect("恢复记录能编码")).expect("恢复记录能读回");
        self.call("save", |w| {
            w.disk = Some(copy);
            Ok(())
        })
    }
    fn erase(&mut self) -> Outcome<()> {
        self.call("erase", |w| {
            w.disk = None;
            Ok(())
        })
    }
    fn archive_corrupt(&mut self) -> Outcome<()> {
        self.call("archiveCorrupt", |w| {
            w.disk_corrupt = false;
            w.disk = None;
            Ok(())
        })
    }
    fn preflight(&mut self) -> Outcome<Network> {
        self.call("preflight", |w| match &w.conflict {
            Some(c) => Err(Failure::with(Code::PlatformConflict, c.clone())),
            None => Ok(w.network.clone()),
        })
    }
    fn network(&mut self) -> Outcome<Network> {
        self.call("network", |w| Ok(w.network.clone()))
    }
    fn snapshot(&mut self) -> Outcome<Snapshot> {
        self.call("snapshot", |_| Ok(Snapshot(json!({ "dns": ["192.168.6.1"] }))))
    }
    fn foreign_capture(&mut self) -> Outcome<Option<String>> {
        self.call("foreignCapture", |w| Ok(w.foreign.clone()))
    }
    fn firewall(&mut self, rules: &RuleSet) -> Outcome<()> {
        let rules = rules.clone();
        self.call("firewall", |w| {
            w.rules = Some(rules);
            w.booting = false;
            Ok(())
        })
    }
    fn firewall_matches(&mut self, rules: &RuleSet) -> Outcome<bool> {
        self.call("firewallMatches", |w| Ok(w.rules.as_ref() == Some(rules)))
    }
    fn firewall_remove(&mut self) -> Outcome<()> {
        self.call("firewallRemove", |w| {
            w.rules = None;
            Ok(())
        })
    }
    fn firewall_absent(&mut self) -> Outcome<bool> {
        self.call("firewallAbsent", |w| Ok(w.rules.is_none()))
    }
    fn cut_existing(&mut self) -> Outcome<()> {
        self.call("cutExisting", |_| Ok(()))
    }
    fn core_check(&mut self, config: &Value) -> Outcome<()> {
        let servers: Vec<String> = config["proxies"].as_array().into_iter().flatten().filter_map(|p| p["server"].as_str().map(String::from)).collect();
        self.call("coreCheck", |w| match w.bad_node {
            Some(ip) if servers.contains(&ip.to_string()) => Err(Code::CoreConfigRejected.into()),
            _ => Ok(()),
        })
    }
    fn core_start(&mut self, config: &Value) -> Outcome<Tun> {
        let config = config.clone();
        self.call("coreStart", |w| {
            w.core = Some(config);
            w.usage = (0, 0);
            Ok(Tun { name: "utun66".into() })
        })
    }
    fn core_reload(&mut self, config: &Value) -> Outcome<()> {
        let config = config.clone();
        self.call("coreReload", |w| {
            if w.core.is_none() {
                return Err(Code::CoreExited.into());
            }
            w.core = Some(config);
            Ok(())
        })
    }
    fn core_stop(&mut self) -> Outcome<()> {
        self.call("coreStop", |w| {
            w.core = None;
            Ok(())
        })
    }
    fn core_alive(&mut self) -> bool {
        let w = self.world();
        !w.crashed && w.core.is_some()
    }
    fn core_usage(&mut self) -> Outcome<(u64, u64)> {
        self.call("coreUsage", |w| if w.core.is_some() { Ok(w.usage) } else { Err(Code::CoreExited.into()) })
    }
    fn capture(&mut self, _: &Tun) -> Outcome<()> {
        self.call("capture", |w| {
            w.captured = true;
            Ok(())
        })
    }
    fn release(&mut self, _: &Snapshot) -> Outcome<()> {
        self.call("release", |w| {
            w.captured = false;
            Ok(())
        })
    }
    fn released(&mut self, _: &Snapshot) -> Outcome<bool> {
        self.call("released", |w| Ok(!w.captured))
    }
    fn probe(&mut self, _: &Tun) -> Outcome<bool> {
        self.call("probe", |w| Ok(w.probe_ok))
    }
}
