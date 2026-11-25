//! 谁能操作：管理员（已提权），或者安装时授权过的用户，而且用的是安装时记下的那个程序。

use super::{journal, security};
use aura_guard::engine::Caller;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{RevertToSelf, TOKEN_QUERY};
use windows_sys::Win32::System::Pipes::{GetNamedPipeClientProcessId, ImpersonateNamedPipeClient};
use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Allowed {
    /// 用户的安全标识
    pub users: BTreeSet<String>,
    /// 程序文件 → 内容摘要。程序更新后摘要变了，要重新授权
    pub programs: BTreeMap<String, String>,
}

fn file() -> PathBuf {
    security::data_dir().join("allowed.json")
}

pub fn read() -> Allowed {
    if !security::owned_by_system(&file()) || !security::owned_by_system(&security::data_dir()) {
        return Allowed::default();
    }
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// 授权一个用户用这个程序。程序只留最新的一份
pub fn allow(user: &str, program: &Path) -> Result<(), String> {
    let digest = digest(program).ok_or("读不了程序文件")?;
    let mut list = read();
    list.users.insert(user.to_string());
    list.programs = BTreeMap::from([(normal(program), digest)]);
    security::private_dir(&security::data_dir())?;
    let text = serde_json::to_vec_pretty(&list).map_err(|_| "编码失败")?;
    journal::write(&file(), &text).map_err(|_| "写不进去".into())
}

pub fn normal(path: &Path) -> String {
    path.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase()
}

pub fn digest(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// 摘要按文件的大小和时间缓存，免得每次连接都读一遍
fn cached(path: &Path) -> Option<String> {
    type Entry = (PathBuf, u64, SystemTime, String);
    static CACHE: Mutex<Option<Entry>> = Mutex::new(None);
    let meta = std::fs::metadata(path).ok()?;
    let (len, at) = (meta.len(), meta.modified().ok()?);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, l, t, d)) = cache.as_ref() {
        if p == path && *l == len && *t == at {
            return Some(d.clone());
        }
    }
    let d = digest(path)?;
    *cache = Some((path.into(), len, at, d.clone()));
    Some(d)
}

/// 引擎用数字认用户，由安全标识算出来
pub fn uid(sid: &str) -> u32 {
    let d = Sha256::digest(sid.as_bytes());
    u32::from_be_bytes([d[0], d[1], d[2], d[3]]).max(1)
}

pub fn decide(list: &Allowed, sid: &str, admin: bool, program: Option<(String, String)>) -> Caller {
    let known = program.is_some_and(|(path, digest)| list.programs.get(&path) == Some(&digest));
    Caller { uid: uid(sid), admin, allowed: admin || (list.users.contains(sid) && known) }
}

/// 管道对面是谁。要在读过请求之后调用
pub fn caller(pipe: HANDLE) -> Option<Caller> {
    let (sid, admin) = unsafe {
        if ImpersonateNamedPipeClient(pipe) == 0 {
            return None;
        }
        let mut token: HANDLE = std::ptr::null_mut();
        let opened = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token);
        let who = if opened != 0 {
            let sid = security::token_user(token);
            let admin = security::is_admin(token);
            CloseHandle(token);
            sid.map(|s| (s, admin))
        } else {
            None
        };
        // 恢复不了身份就不能继续用这个线程
        if RevertToSelf() == 0 {
            std::process::abort();
        }
        who?
    };
    let mut pid = 0;
    let program = if unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) } != 0 { super::core::image(pid) } else { None };
    let program = program.and_then(|p| cached(&p).map(|d| (normal(&p), d)));
    Some(decide(&read(), &sid, admin, program))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_the_user_and_the_recorded_program() {
        let list = Allowed { users: BTreeSet::from(["S-1".into()]), programs: BTreeMap::from([("c:\\a.exe".into(), "d1".into())]) };
        let ask = |sid: &str, admin, program: Option<(&str, &str)>| decide(&list, sid, admin, program.map(|(a, b)| (a.into(), b.into()))).allowed;
        assert!(ask("S-1", false, Some(("c:\\a.exe", "d1"))));
        assert!(!ask("S-2", false, Some(("c:\\a.exe", "d1"))), "没授权的用户");
        assert!(!ask("S-1", false, Some(("c:\\a.exe", "d2"))), "程序被换过，或者更新后没重新授权");
        assert!(!ask("S-1", false, Some(("c:\\b.exe", "d1"))), "别的程序");
        assert!(!ask("S-1", false, None));
        assert!(ask("S-9", true, None), "已提权的管理员");
        assert!(!decide(&Allowed::default(), "S-1", false, None).allowed);
        assert_ne!(uid("S-1"), uid("S-2"));
    }

    #[test]
    fn paths_compare_the_way_windows_does() {
        assert_eq!(normal(Path::new(r"\\?\C:\Users\A\AuraClash.exe")), r"c:\users\a\auraclash.exe");
    }
}
