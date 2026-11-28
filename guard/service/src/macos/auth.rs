//! 谁能操作：root，或者安装时管理员授权过的本机用户，而且用的是安装时记下签名摘要的 AuraClash 程序。

use super::{sign, PROGRAM_DIR};
use aura_guard::engine::Caller;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Allowed {
    /// 本机用户编号
    pub users: BTreeSet<u32>,
    /// 程序文件 → 签名摘要。程序更新后摘要变了，要重新授权
    pub programs: BTreeMap<String, String>,
}

fn file() -> PathBuf {
    Path::new(PROGRAM_DIR).join("allowed.json")
}

/// 文件和目录都要归 root、别人不能写，不然名单可能被换掉
fn trusted(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0 && !m.file_type().is_symlink())
}

pub fn read() -> Allowed {
    if !trusted(Path::new(PROGRAM_DIR)) || !trusted(&file()) {
        return Allowed::default();
    }
    parse(&fs::read(file()).unwrap_or_default())
}

pub fn parse(bytes: &[u8]) -> Allowed {
    let mut list: Allowed = serde_json::from_slice(bytes).unwrap_or_default();
    list.users.remove(&0);
    list.programs.retain(|_, h| sign::valid_cdhash(h));
    list
}

/// 程序能不能被授权：签名有效、开了 hardened runtime。安装前先查，不合格就什么都不动
pub fn check_program(program: &Path) -> Result<(PathBuf, sign::Signature), String> {
    let program = fs::canonicalize(program).map_err(|_| "找不到 AuraClash 程序")?;
    let signature = sign::of_file(&program).ok_or("AuraClash 程序没有有效的签名")?;
    if !signature.runtime {
        return Err("AuraClash 程序没有开启 hardened runtime。开发版装不了隔离服务，请使用正式打包的版本".into());
    }
    Ok((program, signature))
}

/// 授权一个用户用这个程序。程序只留最新的一份
pub fn allow(uid: u32, program: &Path) -> Result<(), String> {
    if uid == 0 {
        return Err("不能授权给 root".into());
    }
    let (program, signature) = check_program(program)?;
    let mut list = read();
    list.users.insert(uid);
    list.programs = BTreeMap::from([(program.to_string_lossy().into_owned(), signature.cdhash)]);
    let text = serde_json::to_vec_pretty(&list).map_err(|_| "编码失败")?;
    write(&text).map_err(|_| "写不进授权名单".into())
}

fn write(text: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = Path::new(PROGRAM_DIR).join(".allowed.tmp");
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&tmp)?;
    f.write_all(text)?;
    f.sync_all()?;
    fs::rename(tmp, file())
}

/// 套接字对面进程的审计令牌，由内核给出，伪造不了
pub fn audit_token(stream: &UnixStream) -> Option<[u8; 32]> {
    let mut token = [0u8; 32];
    let mut len = token.len() as libc::socklen_t;
    let r = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERTOKEN, token.as_mut_ptr().cast(), &mut len) };
    (r == 0 && len as usize == token.len()).then_some(token)
}

/// 套接字对面是谁
pub fn caller(stream: &UnixStream) -> Option<Caller> {
    let (mut uid, mut gid) = (u32::MAX, u32::MAX);
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0 {
        return None;
    }
    let root = uid == 0;
    let allowed = root || {
        let list = read();
        list.users.contains(&uid) && audit_token(stream).is_some_and(|t| sign::peer_matches(&t, &list.programs.values().cloned().collect::<Vec<_>>()))
    };
    Some(Caller { uid, admin: root, allowed })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn allowed_list_is_strict() {
        let list = parse(br#"{"users":[0,501],"programs":{"/Applications/AuraClash.app/Contents/MacOS/auraclash":"ab\" or true","/x":"0123456789abcdef0123456789abcdef01234567"}}"#);
        assert_eq!(list.users, BTreeSet::from([501]), "root 不进名单");
        assert_eq!(list.programs.len(), 1, "摘要格式不对的丢掉");
        assert_eq!(parse(b"nonsense"), Allowed::default());
    }

    /// 打好的安装包能被授权。要先打包：
    /// AURA_TEST_APP=src-tauri/target/<目标>/release/bundle/macos/AuraClash.app cargo test -- --ignored packaged_app
    #[test]
    #[ignore = "要先打包，设 AURA_TEST_APP"]
    fn packaged_app_can_be_authorized() {
        let app = std::path::PathBuf::from(std::env::var_os("AURA_TEST_APP").expect("设 AURA_TEST_APP"));
        let (_, signature) = check_program(&app.join("Contents/MacOS/auraclash")).unwrap();
        assert!(signature.runtime && sign::valid_cdhash(&signature.cdhash));
        assert!(app.join("Contents/MacOS/aura-isolation").is_file() && app.join("Contents/MacOS/aura-core").is_file());
    }

    /// 复制一个系统程序，用临时签名加上 hardened runtime，让它来连：摘要对得上才认
    #[test]
    fn only_the_recorded_program_with_hardened_runtime_is_accepted() {
        let dir = std::env::temp_dir().join(format!("aura-sign-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let program = dir.join("nc");
        fs::copy("/usr/bin/nc", &program).unwrap();
        let signed = Command::new("/usr/bin/codesign").args(["-f", "-s", "-", "-o", "runtime"]).arg(&program).output().unwrap();
        assert!(signed.status.success(), "{}", String::from_utf8_lossy(&signed.stderr));
        let signature = sign::of_file(&program).unwrap();
        assert!(signature.runtime);

        let path = dir.join("s.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let mut child = Command::new(&program).arg("-U").arg(&path).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let (stream, _) = listener.accept().unwrap();
        let token = audit_token(&stream).unwrap();
        assert!(sign::peer_matches(&token, std::slice::from_ref(&signature.cdhash)));
        assert!(!sign::peer_matches(&token, &["0".repeat(40)]), "摘要不同");
        assert!(!sign::peer_matches(&token, &[]));
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&dir);
    }
}
