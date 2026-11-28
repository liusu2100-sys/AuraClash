//! PF 操作：装规则、读回、取放 PF 的启用引用、清掉旧连接的状态。
//!
//! PF 用引用计数开关：`pfctl -E` 拿一个引用，`pfctl -X` 只放自己那个，最后一个放掉才关。
//! 我们从不执行全局的 `pfctl -d`。引用编号写在恢复记录旁边，重启后作废，按开机时间认。

use super::{journal, run};
use crate::pf::{self, ANCHOR, PARENT};
use crate::posix::STATE_DIR;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Reference {
    boot: i64,
    token: u64,
}

fn reference_file() -> PathBuf {
    Path::new(STATE_DIR).join("pf-reference.json")
}

/// 这次开机的时间，用来认出上次开机留下的引用
pub fn boot_time() -> i64 {
    let mut tv: libc::timeval = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::timeval>();
    let r = unsafe { libc::sysctlbyname(c"kern.boottime".as_ptr(), (&mut tv as *mut libc::timeval).cast(), &mut len, std::ptr::null_mut(), 0) };
    if r == 0 { tv.tv_sec } else { 0 }
}

fn pfctl(args: &[&str], input: Option<&str>) -> Result<String, String> {
    run::check("pfctl", args, input).map(|out| String::from_utf8_lossy(&out).into_owned())
}

fn load_reference() -> Option<Reference> {
    serde_json::from_slice(&fs::read(reference_file()).ok()?).ok()
}

fn save_reference(r: &Reference) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    journal::private_dir(STATE_DIR, 0o700)?;
    let tmp = Path::new(STATE_DIR).join(".pf-reference.tmp");
    let _ = fs::remove_file(&tmp);
    let result = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        f.write_all(&serde_json::to_vec(r).map_err(std::io::Error::other)?)?;
        f.sync_all()?;
        fs::rename(&tmp, reference_file())
    })();
    result.map_err(|_| "写不进 PF 引用记录".into())
}

/// PF 开着，而且我们手里有一个这次开机拿到的引用
pub fn ensure_enabled() -> Result<(), String> {
    let boot = boot_time();
    if let Some(r) = load_reference().filter(|r| r.boot == boot) {
        let held = pfctl(&["-s", "References"], None).is_ok_and(|out| pf::holds(&out, r.token));
        if held && enabled()? {
            return Ok(());
        }
    }
    let out = run::merged("pfctl", &["-E"], None)?;
    let token = pf::token(&String::from_utf8_lossy(&out.stdout)).ok_or("PF 没有给出启用引用")?;
    save_reference(&Reference { boot, token })?;
    if !enabled()? {
        return Err("PF 没有开启".into());
    }
    Ok(())
}

pub fn enabled() -> Result<bool, String> {
    Ok(pf::enabled(&pfctl(&["-s", "info"], None)?))
}

/// 放掉我们的引用。别的程序还有引用时 PF 继续开着
fn release_reference() {
    if let Some(r) = load_reference() {
        if r.boot == boot_time() {
            let _ = pfctl(&["-X", &r.token.to_string()], None);
        }
    }
    let _ = fs::remove_file(reference_file());
}

/// 系统主规则和子锚点的顺序允许我们排第一
pub fn layout() -> Result<(), String> {
    let main = pfctl(&["-s", "rules"], None)?;
    if !pf::root_ok(&main) {
        return Err("系统的主防火墙规则被改过，第一条不是系统自带的锚点".into());
    }
    pf::first_anchor(&pfctl(&["-a", PARENT, "-s", "Anchors"], None)?)
}

/// 由 pfctl 自己算出“装上以后应该是什么样”。只解析不加载
pub fn expected(text: &str) -> Result<Vec<String>, String> {
    let out = pfctl(&["-o", "none", "-nvf", "-"], Some(text)).map_err(|_| "规则没有通过 PF 的检查".to_string())?;
    let list = pf::lines(&out);
    if list.len() != text.lines().count() {
        return Err("PF 改写了规则".into());
    }
    Ok(list)
}

/// 整套替换子锚点里的规则。pfctl 在一个事务里换，没有空隙
pub fn apply(text: &str) -> Result<(), String> {
    pfctl(&["-o", "none", "-a", ANCHOR, "-f", "-"], Some(text)).map(|_| ())
}

fn live() -> Result<Vec<String>, String> {
    Ok(pf::lines(&pfctl(&["-a", ANCHOR, "-s", "rules"], None)?))
}

/// PF 开着、布局没变、规则和预期一条不差
pub fn matches(want: &[String]) -> Result<bool, String> {
    if !enabled()? || layout().is_err() {
        return Ok(false);
    }
    Ok(live()? == want)
}

pub fn remove() -> Result<(), String> {
    pfctl(&["-a", ANCHOR, "-F", "rules"], None)?;
    release_reference();
    Ok(())
}

pub fn absent() -> Result<bool, String> {
    match live() {
        Ok(rules) => Ok(rules.is_empty()),
        // 子锚点不存在时 pfctl 会报错
        Err(_) => Ok(!pf::lines(&pfctl(&["-a", PARENT, "-s", "Anchors"], None)?).iter().any(|l| l.ends_with(pf::NAME))),
    }
}

/// 规则装上之前建立的连接在 PF 里可能有状态，状态会绕过规则。整个清掉
pub fn cut() -> Result<(), String> {
    pfctl(&["-F", "states"], None).map(|_| ())
}
