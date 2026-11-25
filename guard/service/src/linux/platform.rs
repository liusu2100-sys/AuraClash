//! 把各模块接到引擎的平台接口上。

use super::core::{self, Core, User, TUN_FD};
use super::{fail, journal, net, route, run, tun, TUN};
use crate::nft::{self, Mode, Users, DNS_PORT, SCRATCH, TABLE};
use aura_guard::config::Layout;
use aura_guard::platform::*;
use aura_guard::policy::{Network, RuleSet, Stage};
use aura_guard::protocol::{Code, Coverage, Failure};
use serde_json::Value;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 没有收到变动通知时，最多隔这么多秒也要完整核对一次
const FULL_CHECK: u64 = 5;

pub struct Linux {
    user: Option<User>,
    core: Core,
    /// 系统规则有变动，下一次要完整核对
    dirty: Arc<AtomicBool>,
    /// 通知进程在不在。不在时每次都完整核对
    watching: Arc<AtomicBool>,
    expected: Option<(RuleSet, Vec<Value>)>,
    /// 这个版本的 nft 在 JSON 里写不写表的标记。不写的要另看文本，才知道表有没有被设成不生效
    json_flags: bool,
    verified: Option<(RuleSet, u64)>,
}

impl Linux {
    pub fn new(user: Option<User>, dirty: Arc<AtomicBool>, watching: Arc<AtomicBool>) -> Self {
        // 没有专用用户时功能不可用，这个占位不会用到
        let core = Core::new(user.unwrap_or(User { uid: u32::MAX, gid: u32::MAX }));
        Linux { user, core, dirty, watching, expected: None, json_flags: true, verified: None }
    }

    fn users(&self) -> Outcome<Users> {
        let user = self.user.ok_or(Failure::from(Code::PlatformUnsupported))?;
        Ok(Users { core: user.uid, networkd: core::lookup("systemd-network").map(|u| u.uid) })
    }

    fn apply(&self, text: &str) -> Outcome<()> {
        run::check("nft", &["-f", "-"], Some(text)).map(|_| ()).map_err(|e| fail(Code::RulesFailed, e))
    }

    fn live_matches(&mut self, rules: &RuleSet) -> Outcome<bool> {
        let want = self.expected(rules)?;
        let live = run::json("nft", &["-j", "list", "table", "inet", TABLE]).map_err(|e| fail(Code::RulesUnconfirmed, e))?;
        if !self.json_flags {
            let text = run::check("nft", &["list", "table", "inet", TABLE], None).map_err(|e| fail(Code::RulesUnconfirmed, e))?;
            if String::from_utf8_lossy(&text).lines().any(|l| l.trim_start().starts_with("flags ")) {
                return Ok(false);
            }
        }
        Ok(nft::normalize(&live, TABLE, false).as_ref() == Some(&want))
    }

    /// 内核算出来的“应该是什么样”：装到一张不生效的临时表里再读出来
    fn expected(&mut self, rules: &RuleSet) -> Outcome<Vec<Value>> {
        if let Some((r, list)) = &self.expected {
            if r == rules {
                return Ok(list.clone());
            }
        }
        // 上次中途停下可能留着
        let _ = self.apply(&nft::remove(SCRATCH));
        self.apply(&nft::table(rules, self.users()?, SCRATCH, Mode::Scratch))?;
        let listing = run::json("nft", &["-j", "list", "table", "inet", SCRATCH]);
        let _ = self.apply(&nft::remove(SCRATCH));
        let listing = listing.map_err(|e| fail(Code::RulesFailed, e))?;
        self.json_flags = listing["nftables"].as_array().is_some_and(|l| l.iter().any(|i| !i["table"]["flags"].is_null()));
        let list = nft::normalize(&listing, SCRATCH, true).ok_or(fail(Code::RulesFailed, "读不到规则"))?;
        self.expected = Some((rules.clone(), list.clone()));
        Ok(list)
    }
}

pub fn mono() -> u64 {
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) };
    t.tv_sec as u64
}

fn table_present() -> Outcome<bool> {
    let tables = run::json("nft", &["-j", "list", "tables"]).map_err(|e| fail(Code::RulesFailed, e))?;
    Ok(tables["nftables"].as_array().is_some_and(|l| l.iter().any(|t| t["table"]["name"] == TABLE && t["table"]["family"] == "inet")))
}

impl Platform for Linux {
    fn supported(&self) -> bool {
        self.user.is_some() && core::tools()
    }
    fn coverage(&self) -> Coverage {
        // 真机验收过一项才改一项
        Coverage::default()
    }
    fn layout(&self) -> Layout {
        // IPv4 和 IPv6 的 DNS 都会转过来，所以监听所有地址，外面的由 input 规则挡掉
        Layout { dns_listen: format!("[::]:{DNS_PORT}"), tun_device: Some(TUN.into()), tun_fd: Some(TUN_FD), mtu: tun::MTU, auto_route: false, auto_detect: false, dns_mode: "disabled" }
    }
    fn clock(&self) -> Clock {
        let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        Clock { wall, mono: mono() }
    }
    fn random_id(&mut self) -> String {
        let mut b = [0u8; 16];
        let filled = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
        assert!(filled.is_ok(), "没有随机数来源");
        b.iter().map(|x| format!("{x:02x}")).collect()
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
        let rules = run::json("nft", &["-j", "list", "ruleset"]).map_err(|e| fail(Code::RulesFailed, e))?;
        let items = rules["nftables"].as_array().cloned().unwrap_or_default();
        if items.iter().any(|i| i["flowtable"].is_object()) {
            return Err(fail(Code::PlatformConflict, "nftables 流量卸载表"));
        }
        if items.iter().any(|i| i["table"]["name"] == "debian_proxy_guard") {
            return Err(fail(Code::PlatformConflict, "Debian Proxy Guard 正在使用"));
        }
        // 别的程序占着我们的路由优先级。自己的内核在跑时是自己的
        if !tun::present() && route::occupied().map_err(|e| fail(Code::PlatformConflict, e))? {
            route::down().map_err(|e| fail(Code::PlatformConflict, e))?;
        }
        Ok(net::network())
    }
    fn network(&mut self) -> Outcome<Network> {
        Ok(net::network())
    }
    fn snapshot(&mut self) -> Outcome<Snapshot> {
        // DNS 和主路由表都不改，没有要还原的
        Ok(Snapshot::default())
    }
    fn foreign_capture(&mut self) -> Outcome<Option<String>> {
        Ok(net::foreign_capture(self.user.map_or(u32::MAX, |u| u.uid)))
    }

    fn firewall(&mut self, rules: &RuleSet) -> Outcome<()> {
        self.verified = None;
        // 全断的规则要尽量装得上：先不算“应该是什么样”，装上再说
        if rules.stage != Stage::Sealed {
            self.expected(rules)?;
        }
        let users = self.users()?;
        // 平时只换规则，没有空隙。表被改坏、换完对不上时才整张重建
        if self.apply(&nft::table(rules, users, TABLE, Mode::Swap)).is_ok() && self.live_matches(rules).unwrap_or(true) {
            return Ok(());
        }
        self.apply(&nft::table(rules, users, TABLE, Mode::Rebuild)).or_else(|_| {
            let _ = self.apply(&nft::remove(TABLE));
            self.apply(&nft::table(rules, users, TABLE, Mode::Swap))
        })
    }
    fn firewall_matches(&mut self, rules: &RuleSet) -> Outcome<bool> {
        let now = mono();
        // 先清标记再核对：核对期间又变的，下一次还会再查
        let dirty = self.dirty.swap(false, Ordering::SeqCst) || !self.watching.load(Ordering::SeqCst);
        if let Some((r, at)) = &self.verified {
            if !dirty && r == rules && now < at + FULL_CHECK {
                return Ok(true);
            }
        }
        self.verified = None;
        let same = self.live_matches(rules)?;
        if same {
            self.verified = Some((rules.clone(), now));
        }
        Ok(same)
    }
    fn firewall_remove(&mut self) -> Outcome<()> {
        self.verified = None;
        let _ = self.apply(&nft::remove(SCRATCH));
        self.apply(&nft::remove(TABLE))
    }
    fn firewall_absent(&mut self) -> Outcome<bool> {
        Ok(!table_present()?)
    }
    fn cut_existing(&mut self) -> Outcome<()> {
        // 输出规则没有“已建立的连接放行”，装上之后旧连接一个包也发不出去
        Ok(())
    }

    fn core_check(&mut self, config: &Value) -> Outcome<()> {
        self.core.check(config)
    }
    fn core_start(&mut self, config: &Value) -> Outcome<Tun> {
        self.core.start(config)?;
        Ok(Tun { name: TUN.into() })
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

    fn capture(&mut self, _: &Tun) -> Outcome<()> {
        let user = self.user.ok_or(Failure::from(Code::PlatformUnsupported))?;
        route::up(user.uid).map_err(|e| fail(Code::CaptureFailed, e))
    }
    fn release(&mut self, _: &Snapshot) -> Outcome<()> {
        route::down().map_err(|e| fail(Code::ReleaseFailed, e))
    }
    fn released(&mut self, _: &Snapshot) -> Outcome<bool> {
        Ok(route::is_down().map_err(|e| fail(Code::ReleaseFailed, e))? && !tun::present())
    }
    fn probe(&mut self, _: &Tun) -> Outcome<bool> {
        let label = self.random_id();
        tun::probe(&label).map_err(|_| Code::ProbeFailed.into())
    }
}
