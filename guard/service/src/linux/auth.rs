//! 谁能操作：root，或者管理员授权过的本机用户，而且要从安装好的 AuraClash 程序发起。

use super::{journal, CONF_DIR};
use std::collections::BTreeSet;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use aura_guard::engine::Caller;

const PROGRAM: &str = "/usr/bin/auraclash";

fn users_file() -> PathBuf {
    Path::new(CONF_DIR).join("users")
}

pub fn parse_users(text: &str) -> BTreeSet<u32> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(|l| l.parse().ok()).filter(|uid| *uid != 0).collect()
}

fn users() -> BTreeSet<u32> {
    let path = users_file();
    let trusted = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0);
    if trusted { parse_users(&fs::read_to_string(path).unwrap_or_default()) } else { BTreeSet::new() }
}

/// 从 AuraClash 界面用 pkexec 调用：把发起的用户记下来
pub fn authorize() -> i32 {
    let Some(uid) = std::env::var("PKEXEC_UID").ok().and_then(|v| v.parse::<u32>().ok()).filter(|uid| *uid != 0) else {
        eprintln!("要从 AuraClash 里发起授权");
        return 1;
    };
    let mut list = users();
    list.insert(uid);
    let text: String = std::iter::once("# 能使用严格隔离的用户编号，一行一个\n".to_string()).chain(list.iter().map(|u| format!("{u}\n"))).collect();
    let result = journal::private_dir(CONF_DIR, 0o755).and_then(|()| write(&text).map_err(|_| "写不进去".to_string()));
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("授权失败：{e}");
            1
        }
    }
}

fn write(text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = Path::new(CONF_DIR).join(".users.tmp");
    let _ = fs::remove_file(&tmp);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(tmp, users_file())
}

/// 套接字对面是谁
pub fn caller(stream: &UnixStream) -> Option<Caller> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&mut cred as *mut libc::ucred).cast(), &mut len) };
    if r != 0 || cred.pid <= 0 {
        return None;
    }
    let root = cred.uid == 0;
    Some(Caller { uid: cred.uid, admin: root, allowed: root || (users().contains(&cred.uid) && trusted_program(cred.pid)) })
}

/// 对面进程是安装好的 AuraClash。这是第二道检查，主要的一道是用户授权
fn trusted_program(pid: i32) -> bool {
    let program = Path::new(PROGRAM);
    let safe = fs::symlink_metadata(program).is_ok_and(|m| m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0);
    // 比对文件本身（设备号和 inode），路径一样但被替换过的不算
    let same = fs::metadata(format!("/proc/{pid}/exe")).ok().zip(fs::metadata(program).ok()).is_some_and(|(a, b)| a.dev() == b.dev() && a.ino() == b.ino());
    safe && same
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_file_is_strict() {
        assert_eq!(parse_users("# 说明\n1000\n 1001 \n\nabc\n0\n-1\n1000\n"), BTreeSet::from([1000, 1001]));
        assert!(parse_users("").is_empty());
    }
}
