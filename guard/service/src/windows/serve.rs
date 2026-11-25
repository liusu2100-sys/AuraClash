//! 服务主循环：系统服务入口、每秒检查、命名管道。

use super::platform::{installed, mono, random_id, Windows};
use super::{engine, pipe, security, wide, PIPE, SERVICE};
use aura_guard::engine::{Caller, Engine};
use aura_guard::node::Limits;
use aura_guard::protocol::{Action, Request, Response, PROTOCOL};
use aura_guard::service::Service;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;
use windows_sys::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, NO_ERROR};
use windows_sys::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW, SERVICE_ACCEPT_PRESHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_PRESHUTDOWN, SERVICE_CONTROL_STOP,
    SERVICE_RUNNING, SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
};

type Guarded = Arc<Service<Windows>>;

static STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();
static HANDLE: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

/// 过滤器有变动，马上核对，不等下一秒
static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

fn wake() {
    if let Ok(mut woken) = WAKE.0.lock() {
        *woken = true;
        WAKE.1.notify_one();
    }
}

fn stop_flag() -> Arc<AtomicBool> {
    STOP.get_or_init(Arc::default).clone()
}

fn boot() -> Guarded {
    Arc::new(Service::new(Engine::boot(Windows::new(), Limits::default()), mono))
}

/// 监听和检查，直到要求停止
fn serve() -> bool {
    let service = boot();
    let stop = stop_flag();
    // 通知不可用时，靠每秒一次的检查
    let _ = engine::watch(wake);
    {
        let (service, stop) = (service.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let (lock, signal) = &WAKE;
                if let Ok(mut woken) = lock.lock() {
                    if !*woken {
                        woken = match signal.wait_timeout(woken, Duration::from_secs(1)) {
                            Ok((guard, _)) => guard,
                            Err(_) => return,
                        };
                    }
                    *woken = false;
                }
                service.tick();
            }
        });
    }
    let (listening, flag) = (service.clone(), stop.clone());
    let server = std::thread::spawn(move || pipe::listen(flag, move |frame, caller| listening.handle_frame(frame, caller)));
    while !stop.load(Ordering::SeqCst) {
        if server.is_finished() {
            // 管道被别人占着，或者建不了
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    true
}

pub fn console() -> i32 {
    i32::from(!serve())
}

pub fn run() -> i32 {
    let mut name = wide(SERVICE);
    let table = [
        SERVICE_TABLE_ENTRYW { lpServiceName: name.as_mut_ptr(), lpServiceProc: Some(service_main) },
        SERVICE_TABLE_ENTRYW { lpServiceName: std::ptr::null_mut(), lpServiceProc: None },
    ];
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        eprintln!("这个命令由系统服务管理器启动");
        return 1;
    }
    0
}

fn report(state: u32, code: u32) {
    let handle: SERVICE_STATUS_HANDLE = HANDLE.load(Ordering::SeqCst);
    if handle.is_null() {
        return;
    }
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_PRESHUTDOWN } else { 0 },
        dwWin32ExitCode: code,
        dwServiceSpecificExitCode: 0,
        dwCheckPoint: 0,
        dwWaitHint: if state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING { 15_000 } else { 0 },
    };
    unsafe { SetServiceStatus(handle, &status) };
}

unsafe extern "system" fn control(code: u32, _: u32, _: *mut core::ffi::c_void, _: *mut core::ffi::c_void) -> u32 {
    match code {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_PRESHUTDOWN => {
            report(SERVICE_STOP_PENDING, NO_ERROR);
            stop_flag().store(true, Ordering::SeqCst);
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

unsafe extern "system" fn service_main(_: u32, _: *mut *mut u16) {
    let handle = RegisterServiceCtrlHandlerExW(wide(SERVICE).as_ptr(), Some(control), std::ptr::null());
    HANDLE.store(handle, Ordering::SeqCst);
    report(SERVICE_START_PENDING, NO_ERROR);
    // 管道和检查在别的线程里；启动阶段已经按恢复记录重建阻断
    report(SERVICE_RUNNING, NO_ERROR);
    let ok = serve();
    // 内核随作业对象退出；过滤器留着，阻断一直在
    report(SERVICE_STOPPED, if ok { NO_ERROR } else { 1 });
}

/// 离线恢复：不管什么状态都移除本功能的过滤器
pub fn recover() -> i32 {
    if !security::current().is_some_and(|(_, admin)| admin) {
        eprintln!("需要以管理员身份运行");
        return 1;
    }
    let request = Request { version: PROTOCOL, operation_id: random_id(), action: Action::Recover {} };
    let mut frame = serde_json::to_vec(&request).unwrap_or_default();
    frame.push(b'\n');
    // 服务在就交给服务；不在就自己来
    let reply = ask(&frame).or_else(|| {
        let out = boot().handle_frame(&frame, Caller { uid: 0, admin: true, allowed: true });
        serde_json::from_slice::<Response>(&out).ok()
    });
    let clear = engine::Engine::open().and_then(|w| w.absent()).unwrap_or(false);
    if !clear {
        // 最后的办法：直接删掉自己的过滤器
        let removed = engine::Engine::open().and_then(|w| w.remove().and_then(|()| w.absent())).unwrap_or(false);
        if !removed {
            eprintln!("没有恢复成功：过滤器还在");
            return 1;
        }
    }
    match reply {
        Some(r) if r.ok && clear => println!("已恢复普通网络"),
        _ => println!("阻断已移除，其他设置可能没有全部还原"),
    }
    let _ = installed();
    0
}

fn ask(frame: &[u8]) -> Option<Response> {
    let mut file = std::fs::OpenOptions::new().read(true).write(true).open(PIPE).ok()?;
    file.write_all(frame).ok()?;
    let mut line = vec![];
    BufReader::new(file).read_until(b'\n', &mut line).ok()?;
    serde_json::from_slice(&line).ok()
}
