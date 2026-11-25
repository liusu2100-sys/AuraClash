//! 安装和卸载服务。要管理员身份，由 AuraClash 请求提权后调用。

use super::{auth, engine, security, serve, wide, SERVICE};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST};
use windows_sys::Win32::System::Services::*;

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn manager() -> Option<Handle> {
    let h = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ALL_ACCESS) };
    (!h.is_null()).then_some(Handle(h))
}

fn open(manager: &Handle) -> Option<Handle> {
    let h = unsafe { OpenServiceW(manager.0, wide(SERVICE).as_ptr(), SERVICE_ALL_ACCESS) };
    (!h.is_null()).then_some(Handle(h))
}

fn value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

/// install --client <AuraClash 程序> --user <安全标识> [--core <aura-core>]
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
    if !security::current().is_some_and(|(_, admin)| admin) {
        return Err("需要以管理员身份运行".into());
    }
    let own = std::env::current_exe().map_err(|_| "找不到自己")?;
    let client = value(args, "--client").map(PathBuf::from);
    let core = value(args, "--core").map(PathBuf::from).unwrap_or_else(|| own.with_file_name("aura-core.exe"));
    if !core.is_file() {
        return Err(format!("没有找到 {}", core.display()));
    }
    let dir = security::program_dir();
    security::private_dir(&security::data_dir())?;
    make_program_dir(&dir)?;

    let manager = manager().ok_or("打不开服务管理器")?;
    // 升级：先停服务。过滤器不动，隔离开着也不会放开
    if let Some(service) = open(&manager) {
        stop(&service)?;
    }
    copy(&own, &dir.join("aura-isolation.exe"))?;
    copy(&core, &dir.join("aura-core.exe"))?;
    let service = match open(&manager) {
        Some(s) => s,
        None => create(&manager, &dir.join("aura-isolation.exe"))?,
    };
    configure(&service);
    if let (Some(client), Some(user)) = (&client, value(args, "--user")) {
        auth::allow(user, client)?;
    }
    if unsafe { StartServiceW(service.0, 0, std::ptr::null()) } == 0 && unsafe { GetLastError() } != ERROR_SERVICE_ALREADY_RUNNING {
        return Err("服务启动不了".into());
    }
    for _ in 0..75 {
        if state(&service) == Some(SERVICE_RUNNING) && Path::new(super::PIPE).exists() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    // 管道用 exists 查不一定可靠，服务在运行就算装好
    if state(&service) == Some(SERVICE_RUNNING) { Ok(()) } else { Err("服务没有运行起来".into()) }
}

/// Program Files 下的目录，普通用户只能读
fn make_program_dir(dir: &Path) -> Result<(), String> {
    if fs::symlink_metadata(dir).is_err() {
        // 归管理员所有，普通用户只读和执行
        let sd = security::Descriptor::parse("O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)").ok_or("安全描述符无效")?;
        let attributes = sd.attributes();
        if unsafe { windows_sys::Win32::Storage::FileSystem::CreateDirectoryW(wide(&dir.to_string_lossy()).as_ptr(), &attributes) } == 0 {
            return Err(format!("建不了 {}", dir.display()));
        }
    }
    if !security::owned_by_system(dir) {
        return Err(format!("{} 的归属不对", dir.display()));
    }
    Ok(())
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    if from == to {
        return Ok(());
    }
    let tmp = to.with_extension("new");
    // 先删再复制：不继承来源文件的归属和权限
    let _ = fs::remove_file(&tmp);
    fs::copy(from, &tmp).map_err(|_| format!("复制 {} 失败", from.display()))?;
    security::own(&tmp)?;
    for _ in 0..50 {
        if super::journal::replace(&tmp, to).is_ok() {
            return Ok(());
        }
        // 旧进程可能还没完全退出
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = fs::remove_file(&tmp);
    Err(format!("{} 正被占用", to.display()))
}

fn create(manager: &Handle, exe: &Path) -> Result<Handle, String> {
    let command = format!("\"{}\" run", exe.display());
    // 依赖过滤引擎，开机自动启动
    let depends: Vec<u16> = "BFE".encode_utf16().chain([0, 0]).collect();
    let h = unsafe {
        CreateServiceW(
            manager.0,
            wide(SERVICE).as_ptr(),
            wide("AuraClash 严格隔离").as_ptr(),
            SERVICE_ALL_ACCESS,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            wide(&command).as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            depends.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if h.is_null() { Err("建不了服务".into()) } else { Ok(Handle(h)) }
}

/// 意外退出后自动重启
fn configure(service: &Handle) {
    let mut actions = [SC_ACTION { Type: SC_ACTION_RESTART, Delay: 1000 }; 3];
    let failure = SERVICE_FAILURE_ACTIONSW { dwResetPeriod: 3600, lpRebootMsg: std::ptr::null_mut(), lpCommand: std::ptr::null_mut(), cActions: 3, lpsaActions: actions.as_mut_ptr() };
    let flag = SERVICE_FAILURE_ACTIONS_FLAG { fFailureActionsOnNonCrashFailures: 1 };
    let mut text = wide("严格隔离：公网流量只经所选节点，代理不可用时保持阻断。由 AuraClash 安装。");
    let description = SERVICE_DESCRIPTIONW { lpDescription: text.as_mut_ptr() };
    unsafe {
        ChangeServiceConfig2W(service.0, SERVICE_CONFIG_FAILURE_ACTIONS, (&failure as *const SERVICE_FAILURE_ACTIONSW).cast());
        ChangeServiceConfig2W(service.0, SERVICE_CONFIG_FAILURE_ACTIONS_FLAG, (&flag as *const SERVICE_FAILURE_ACTIONS_FLAG).cast());
        ChangeServiceConfig2W(service.0, SERVICE_CONFIG_DESCRIPTION, (&description as *const SERVICE_DESCRIPTIONW).cast());
    }
}

fn state(service: &Handle) -> Option<u32> {
    let mut status: SERVICE_STATUS = unsafe { std::mem::zeroed() };
    (unsafe { QueryServiceStatus(service.0, &mut status) } != 0).then_some(status.dwCurrentState)
}

fn stop(service: &Handle) -> Result<(), String> {
    let mut status: SERVICE_STATUS = unsafe { std::mem::zeroed() };
    unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) };
    for _ in 0..100 {
        if state(service) == Some(SERVICE_STOPPED) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("旧的服务停不下来".into())
}

/// 卸载：先恢复普通网络，再删服务和文件
pub fn uninstall() -> i32 {
    if !security::current().is_some_and(|(_, admin)| admin) {
        eprintln!("需要以管理员身份运行");
        return 1;
    }
    let blocked = !engine::Engine::open().and_then(|w| w.absent()).unwrap_or(false);
    if blocked && serve::recover() != 0 {
        return 1;
    }
    if let Some(manager) = manager() {
        match open(&manager) {
            Some(service) => {
                let _ = stop(&service);
                unsafe { DeleteService(service.0) };
            }
            None if unsafe { GetLastError() } == ERROR_SERVICE_DOES_NOT_EXIST => {}
            None => {
                eprintln!("打不开服务");
                return 1;
            }
        }
    }
    let _ = fs::remove_dir_all(security::data_dir());
    let dir = security::program_dir();
    let own = std::env::current_exe().unwrap_or_default();
    for name in ["aura-core.exe", "aura-isolation.exe"] {
        let file = dir.join(name);
        if file != own {
            let _ = fs::remove_file(file);
        }
    }
    let _ = fs::remove_dir(&dir);
    0
}
