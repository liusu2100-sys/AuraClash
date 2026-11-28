//! 把各模块接到引擎的平台接口上。

use super::core::{self, Core, User, TUN_FD};
use super::{dns, fail, firewall, journal, net, route, tun};
use crate::pf;
use aura_guard::config::Layout;
use aura_guard::platform::*;
use aura_guard::policy::{Network, RuleSet};
use aura_guard::protocol::{Code, Coverage, Failure};
use serde_json::Value;
use std::io::Read;

pub struct Mac {
    user: Option<User>,
    core: Core,
    /// 规则文本 → pfctl 算出的读回结果
    expected: Option<(String, Vec<String>)>,
}

pub fn mono() -> u64 {
    // macOS 的 CLOCK_MONOTONIC 在睡眠时也走
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64
}

pub fn random_id() -> String {
    let mut b = [0u8; 16];
    let filled = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    assert!(filled.is_ok(), "没有随机数来源");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Mac {
    pub fn new(user: Option<User>) -> Self {
        // 没有专用用户时功能不可用，这个占位不会用到
        let core = Core::new(user.unwrap_or(User { uid: u32::MAX, gid: u32::MAX }));
        Mac { user, core, expected: None }
    }

    fn uid(&self) -> Outcome<u32> {
        self.user.map(|u| u.uid).ok_or(Failure::from(Code::PlatformUnsupported))
    }

    /// 规则文本和它装上以后应该读回的样子
    fn want(&mut self, rules: &RuleSet) -> Outcome<(String, Vec<String>)> {
        let text = pf::rules(rules, self.uid()?);
        if let Some((t, list)) = &self.expected {
            if *t == text {
                return Ok((text, list.clone()));
            }
        }
        let list = firewall::expected(&text).map_err(|e| fail(Code::RulesFailed, e))?;
        self.expected = Some((text.clone(), list.clone()));
        Ok((text, list))
    }
}

impl Platform for Mac {
    fn supported(&self) -> bool {
        self.user.is_some() && core::program().is_some()
    }
    fn coverage(&self) -> Coverage {
        // 真机验收过一项才改一项
        Coverage::default()
    }
    fn layout(&self) -> Layout {
        // 名字由系统分配，内核从描述符读；DNS 由服务改系统设置指过来，内核只在 TUN 里接住 53 端口
        Layout { dns_listen: "127.0.0.1:5364".into(), tun_device: None, tun_fd: Some(TUN_FD), mtu: tun::MTU, auto_route: false, auto_detect: true, dns_mode: "disabled" }
    }
    fn clock(&self) -> Clock {
        let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        Clock { wall, mono: mono() }
    }
    fn random_id(&mut self) -> String {
        random_id()
    }

    fn load(&mut self) -> Outcome<Loaded> {
        journal::load()
    }
    fn save(&mut self, j: &Journal) -> Outcome<()> {
        journal::save(j)
    }
    fn erase(&mut self) -> Outcome<()> {
        journal::erase()
    }
    fn archive_corrupt(&mut self) -> Outcome<()> {
        journal::archive_corrupt()
    }

    fn preflight(&mut self) -> Outcome<Network> {
        if let Some(what) = net::conflict() {
            return Err(fail(Code::PlatformConflict, what));
        }
        firewall::layout().map_err(|e| fail(Code::PlatformConflict, e))?;
        Ok(net::network())
    }
    fn network(&mut self) -> Outcome<Network> {
        Ok(net::network())
    }
    fn snapshot(&mut self) -> Outcome<Snapshot> {
        dns::snapshot().map(Snapshot).map_err(|e| fail(Code::CaptureFailed, format!("读不到现在的 DNS 设置（{e}）")))
    }
    fn foreign_capture(&mut self) -> Outcome<Option<String>> {
        Ok(net::foreign_capture(self.core.tun_name().as_deref()))
    }

    fn firewall(&mut self, rules: &RuleSet) -> Outcome<()> {
        let (text, _) = self.want(rules)?;
        // 先装规则再开 PF：PF 关着时规则不起作用，开着时换规则没有空隙
        firewall::apply(&text).map_err(|e| fail(Code::RulesFailed, e))?;
        firewall::ensure_enabled().map_err(|e| fail(Code::RulesFailed, e))
    }
    fn firewall_matches(&mut self, rules: &RuleSet) -> Outcome<bool> {
        let (_, want) = self.want(rules)?;
        firewall::matches(&want).map_err(|e| fail(Code::RulesUnconfirmed, e))
    }
    fn firewall_remove(&mut self) -> Outcome<()> {
        firewall::remove().map_err(|e| fail(Code::RulesFailed, e))
    }
    fn firewall_absent(&mut self) -> Outcome<bool> {
        firewall::absent().map_err(|e| fail(Code::RulesFailed, e))
    }
    fn cut_existing(&mut self) -> Outcome<()> {
        firewall::cut().map_err(|e| fail(Code::RulesFailed, e))
    }

    fn core_check(&mut self, config: &Value) -> Outcome<()> {
        self.core.check(config)
    }
    fn core_start(&mut self, config: &Value) -> Outcome<Tun> {
        let name = self.core.start(config)?;
        Ok(Tun { name })
    }
    fn core_reload(&mut self, config: &Value) -> Outcome<()> {
        self.core.reload(config)
    }
    fn core_stop(&mut self) -> Outcome<()> {
        if self.user.is_none() {
            return Ok(());
        }
        self.core.stop()
    }
    fn core_alive(&mut self) -> bool {
        self.core.alive()
    }
    fn core_usage(&mut self) -> Outcome<(u64, u64)> {
        self.core.usage()
    }

    fn capture(&mut self, tun: &Tun) -> Outcome<()> {
        route::up(&tun.name).map_err(|e| fail(Code::CaptureFailed, e))?;
        dns::capture().map_err(|e| fail(Code::CaptureFailed, format!("改不了 DNS 设置（{e}）")))
    }
    fn release(&mut self, snapshot: &Snapshot) -> Outcome<()> {
        if let Some(name) = self.core.tun_name() {
            let _ = route::down(&name);
        }
        dns::release(&snapshot.0).map_err(|e| fail(Code::ReleaseFailed, format!("DNS 设置没能还原（{e}）")))
    }
    fn released(&mut self, snapshot: &Snapshot) -> Outcome<bool> {
        let dns = dns::restored(&snapshot.0).map_err(|e| fail(Code::ReleaseFailed, e))?;
        Ok(dns && self.core.closed())
    }
    fn probe(&mut self, tun: &Tun) -> Outcome<bool> {
        tun::probe(&tun.name, &random_id()).map_err(|_| Code::ProbeFailed.into())
    }
}
