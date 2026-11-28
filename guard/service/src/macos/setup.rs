//! 安装和卸载。要管理员身份，由 AuraClash 请管理员输入密码后调用。
//!
//! 安装：建专用用户，把服务和内核复制到归 root 的目录，写 LaunchDaemon，记下授权的用户和程序签名，启动服务。
//! 重新安装（升级、程序更新后再授权）走同一条路：先停服务再换文件。PF 的规则不归服务进程管，停服务不会放开。

use super::{auth, core, journal, run, serve, LABEL, PLIST, PROGRAM_DIR, RUN_DIR, SOCKET, USER};
use crate::posix::STATE_DIR;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 专用用户和组的编号从这一段里挑：低于 500，不出现在登录界面
const IDS: std::ops::Range<u32> = 280..400;

fn value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

/// install --client <AuraClash 程序> --user <用户编号> [--core <aura-core>]
pub fn install(args: &[String]) -> i32 {
    match install_inner(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("安装失败：{e}");
            1
        }
    }
}

fn install_inner(args: &[String]) -> Result<(), String> {
    let own = std::env::current_exe().map_err(|_| "找不到自己")?;
    let client = value(args, "--client").map(PathBuf::from).ok_or("缺少 --client")?;
    let uid: u32 = value(args, "--user").and_then(|v| v.parse().ok()).filter(|u| *u != 0).ok_or("缺少 --user")?;
    let core = value(args, "--core").map(PathBuf::from).unwrap_or_else(|| own.with_file_name("aura-core"));
    if !core.is_file() {
        return Err(format!("没有找到 {}", core.display()));
    }
    // 先查程序能不能授权，不能就什么都不动
    auth::check_program(&client)?;
    make_program_dir()?;
    ensure_user()?;
    stop();
    copy(&own, &Path::new(PROGRAM_DIR).join("aura-isolation"))?;
    copy(&core, &Path::new(PROGRAM_DIR).join("aura-core"))?;
    write_plist()?;
    auth::allow(uid, &client)?;
    start()
}

fn trusted_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0)
}

/// 程序目录：归 root，别人只能读和执行
fn make_program_dir() -> Result<(), String> {
    for parent in ["/Library", "/Library/Application Support", "/Library/LaunchDaemons"] {
        if !trusted_dir(Path::new(parent)) {
            return Err(format!("{parent} 的归属或权限不对"));
        }
    }
    journal::private_dir(PROGRAM_DIR, 0o755)
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if fs::canonicalize(from).ok() == fs::canonicalize(to).ok() {
        return Ok(());
    }
    let tmp = to.with_extension("new");
    let _ = fs::remove_file(&tmp);
    // 复制出来的是新文件，归 root；签名在文件里，跟着一起过来
    fs::copy(from, &tmp).map_err(|_| format!("复制 {} 失败", from.display()))?;
    let done = std::os::unix::fs::chown(&tmp, Some(0), Some(0)).and_then(|()| fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))).and_then(|()| fs::rename(&tmp, to));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("写不进 {}", to.display()));
    }
    Ok(())
}

fn plist() -> String {
    let program = Path::new(PROGRAM_DIR).join("aura-isolation");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>run</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
  <key>StandardErrorPath</key>
  <string>/var/log/aura-isolation.log</string>
</dict>
</plist>
"#,
        program.display()
    )
}

fn write_plist() -> Result<(), String> {
    use std::io::Write;
    let tmp = Path::new(PLIST).with_extension("new");
    let _ = fs::remove_file(&tmp);
    let result = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(plist().as_bytes())?;
        f.sync_all()?;
        std::os::unix::fs::chown(&tmp, Some(0), Some(0))?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))?;
        fs::rename(&tmp, PLIST)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|_| "写不进 LaunchDaemon 配置".into())
}

fn loaded() -> bool {
    run::run("launchctl", &["print", &format!("system/{LABEL}")], None).is_ok_and(|o| o.ok)
}

/// 停掉正在运行的服务。规则留在 PF 里，隔离开着也不会放开
fn stop() {
    if loaded() {
        let _ = run::run("launchctl", &["bootout", &format!("system/{LABEL}")], None);
        for _ in 0..50 {
            if !loaded() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = fs::remove_file(SOCKET);
}

fn start() -> Result<(), String> {
    run::check("launchctl", &["bootstrap", "system", PLIST], None).map_err(|_| "服务启动不了")?;
    for _ in 0..100 {
        if std::os::unix::net::UnixStream::connect(SOCKET).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err("服务没有运行起来".into())
}

/// `dscl . -list /Users UniqueID` 这类输出里用掉的编号
pub fn used_ids(text: &str) -> Vec<u32> {
    text.lines().filter_map(|l| l.split_whitespace().last()?.parse().ok()).collect()
}

pub fn free_id(users: &[u32], groups: &[u32]) -> Option<u32> {
    IDS.clone().find(|n| !users.contains(n) && !groups.contains(n))
}

fn dscl(args: &[&str]) -> Result<String, String> {
    let mut full = vec!["."];
    full.extend(args);
    run::check("dscl", &full, None).map(|o| String::from_utf8_lossy(&o).into_owned())
}

/// 隔离内核的专用用户：不能登录，没有主目录，不在登录界面出现
fn ensure_user() -> Result<(), String> {
    if core::lookup(USER).is_some() {
        return Ok(());
    }
    let users = used_ids(&dscl(&["-list", "/Users", "UniqueID"])?);
    let groups = used_ids(&dscl(&["-list", "/Groups", "PrimaryGroupID"])?);
    let id = free_id(&users, &groups).ok_or("没有空闲的系统用户编号")?.to_string();
    let group = format!("/Groups/{USER}");
    let user = format!("/Users/{USER}");
    let steps: [&[&str]; 11] = [
        &["-create", &group],
        &["-create", &group, "PrimaryGroupID", &id],
        &["-create", &group, "Password", "*"],
        &["-create", &user],
        &["-create", &user, "UniqueID", &id],
        &["-create", &user, "PrimaryGroupID", &id],
        &["-create", &user, "UserShell", "/usr/bin/false"],
        &["-create", &user, "NFSHomeDirectory", "/var/empty"],
        &["-create", &user, "RealName", "AuraClash Isolation"],
        &["-create", &user, "Password", "*"],
        &["-create", &user, "IsHidden", "1"],
    ];
    for step in steps {
        dscl(step).map_err(|_| "建不了专用用户")?;
    }
    let _ = run::run("dscacheutil", &["-flushcache"], None);
    for _ in 0..20 {
        if core::lookup(USER).is_some() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("专用用户建好了却查不到".into())
}

/// 卸载：先恢复普通网络，再删服务、文件和专用用户
pub fn uninstall() -> i32 {
    let blocked = journal::exists() || !super::firewall::absent().unwrap_or(false);
    if blocked && serve::recover() != 0 {
        return 1;
    }
    stop();
    let _ = fs::remove_file(PLIST);
    let _ = fs::remove_dir_all(STATE_DIR);
    let _ = fs::remove_dir_all(RUN_DIR);
    let own = std::env::current_exe().ok().and_then(|p| fs::canonicalize(p).ok());
    for name in ["aura-core", "aura-isolation", "allowed.json"] {
        let file = Path::new(PROGRAM_DIR).join(name);
        if fs::canonicalize(&file).ok() != own {
            let _ = fs::remove_file(file);
        }
    }
    let _ = fs::remove_dir(PROGRAM_DIR);
    if core::lookup(USER).is_some() {
        let _ = dscl(&["-delete", &format!("/Users/{USER}")]);
        let _ = dscl(&["-delete", &format!("/Groups/{USER}")]);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_free_system_id() {
        let users = used_ids("_www 70\n_spotlight 89\nroot 0\ntest 280\n");
        assert_eq!(users, vec![70, 89, 0, 280]);
        assert_eq!(free_id(&users, &[281]), Some(282));
        assert_eq!(free_id(&IDS.collect::<Vec<_>>(), &[]), None);
    }

    #[test]
    fn launch_daemon_runs_the_installed_copy() {
        let text = plist();
        assert!(text.contains("<string>/Library/Application Support/AuraClash Isolation/aura-isolation</string>"));
        assert!(text.contains("<key>KeepAlive</key>") && text.contains(LABEL));
    }
}
