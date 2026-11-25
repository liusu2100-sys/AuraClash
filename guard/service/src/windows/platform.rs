//! 把各模块接到引擎的平台接口上。

use super::core::{self, Core};
use super::engine::Engine as Wfp;
use super::{fail, journal, net, security, TUN};
use crate::wfp::{self, luid_name, parse_luid, Local};
use aura_guard::config::Layout;
use aura_guard::platform::*;
use aura_guard::policy::{Network, RuleSet};
use aura_guard::protocol::{Code, Coverage};
use serde_json::Value;
use std::net::{Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};
use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

pub struct Windows {
    core: Core,
    wfp: Option<Wfp>,
}

pub fn mono() -> u64 {
    unsafe { GetTickCount64() / 1000 }
}

pub fn random_id() -> String {
    let mut b = [0u8; 16];
    let r = unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), b.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(r == 0, "没有随机数来源");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Windows {
    pub fn new() -> Self {
        Windows { core: Core::new(), wfp: None }
    }

    fn wfp(&mut self) -> Outcome<&Wfp> {
        if self.wfp.is_none() {
            self.wfp = Some(Wfp::open().map_err(|e| fail(Code::RulesFailed, format!("过滤平台打不开（{e:#x}）")))?);
        }
        self.wfp.as_ref().ok_or(fail(Code::RulesFailed, "过滤平台打不开"))
    }

    fn filters(&self, rules: &RuleSet) -> Outcome<Vec<wfp::Filter>> {
        let core = core::app_id().unwrap_or_default();
        if core.is_empty() && !rules.endpoints.is_empty() {
            return Err(fail(Code::CoreFailed, "没有找到隔离内核"));
        }
        Ok(wfp::filters(rules, &Local { core, extra: core::test_permits() }))
    }

    fn rules<T>(&mut self, work: impl FnOnce(&Wfp) -> Result<T, u32>) -> Outcome<T> {
        let result = work(self.wfp()?).map_err(|e| fail(Code::RulesFailed, format!("过滤平台返回 {e:#x}")));
        if result.is_err() {
            // 会话可能断了（例如过滤引擎服务重启过），下次重新打开
            self.wfp = None;
        }
        result
    }
}

impl Platform for Windows {
    fn supported(&self) -> bool {
        core::trusted()
    }
    fn coverage(&self) -> Coverage {
        // 真机验收过一项才改一项
        Coverage::default()
    }
    fn layout(&self) -> Layout {
        Layout { dns_listen: "127.0.0.1:5364".into(), tun_device: Some(TUN.into()), tun_fd: None, mtu: 1400, auto_route: true, auto_detect: true, dns_mode: "native" }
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
        if let Some(what) = self.rules(|w| w.hard_permit())? {
            return Err(fail(Code::PlatformConflict, format!("别的程序的放行规则：{what}")));
        }
        Ok(net::network())
    }
    fn network(&mut self) -> Outcome<Network> {
        Ok(net::network())
    }
    fn snapshot(&mut self) -> Outcome<Snapshot> {
        // 路由和 DNS 都挂在虚拟网卡上，网卡没了就没了，没有要还原的
        Ok(Snapshot::default())
    }
    fn foreign_capture(&mut self) -> Outcome<Option<String>> {
        Ok(net::foreign_capture(&self.core.pids()))
    }

    fn firewall(&mut self, rules: &RuleSet) -> Outcome<()> {
        let want = self.filters(rules)?;
        self.rules(|w| w.apply(&want))
    }
    fn firewall_matches(&mut self, rules: &RuleSet) -> Outcome<bool> {
        let want = self.filters(rules)?;
        self.rules(|w| w.matches(&want))
    }
    fn firewall_remove(&mut self) -> Outcome<()> {
        self.rules(|w| w.remove())
    }
    fn firewall_absent(&mut self) -> Outcome<bool> {
        self.rules(|w| w.absent())
    }
    fn cut_existing(&mut self) -> Outcome<()> {
        // 加了过滤器以后，系统会对已有的连接重新判断，公网的都断
        Ok(())
    }

    fn core_check(&mut self, config: &Value) -> Outcome<()> {
        self.core.check(config)
    }
    fn core_start(&mut self, config: &Value) -> Outcome<Tun> {
        let luid = self.core.start(config)?;
        Ok(Tun { name: luid_name(luid) })
    }
    fn core_reload(&mut self, config: &Value) -> Outcome<()> {
        self.core.reload(config)
    }
    fn core_stop(&mut self) -> Outcome<()> {
        self.core.stop()
    }
    fn core_alive(&mut self) -> bool {
        self.core.alive()
    }
    fn core_usage(&mut self) -> Outcome<(u64, u64)> {
        self.core.usage()
    }

    fn capture(&mut self, tun: &Tun) -> Outcome<()> {
        // 路由由内核加在虚拟网卡上，这里确认确实走它
        let luid = parse_luid(&tun.name).ok_or(fail(Code::CaptureFailed, "虚拟网卡无效"))?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(203, 0, 114, 1)].iter().all(|ip| net::best_route(*ip) == Some(luid)) {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(fail(Code::CaptureFailed, "公网没有走虚拟网卡"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    fn release(&mut self, _: &Snapshot) -> Outcome<()> {
        // 内核停掉时虚拟网卡已经没了
        if net::tun_present() { Err(fail(Code::ReleaseFailed, "虚拟网卡还在")) } else { Ok(()) }
    }
    fn released(&mut self, _: &Snapshot) -> Outcome<bool> {
        Ok(!net::tun_present())
    }
    fn probe(&mut self, _: &Tun) -> Outcome<bool> {
        let ip = net::tun_address().ok_or(fail(Code::ProbeFailed, "虚拟网卡没有地址"))?;
        let sock = UdpSocket::bind((ip, 0)).map_err(|_| fail(Code::ProbeFailed, "绑不上虚拟网卡"))?;
        crate::common::probe(&sock, &random_id()).map_err(|_| Code::ProbeFailed.into())
    }
}

/// 服务的数据目录在不在（安装时建的）
pub fn installed() -> bool {
    security::owned_by_system(&security::program_dir())
}
