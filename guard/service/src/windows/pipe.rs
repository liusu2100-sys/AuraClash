//! 命名管道服务端：一次请求一条连接，不接受远程连接。

use super::{auth, security::Descriptor, wide, PIPE};
use aura_guard::engine::Caller;
use aura_guard::protocol::MAX_FRAME;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};

/// 归管理员组所有，普通程序建不出这样的管道，客户端靠这个认服务。登录用户能读写，但不能再建同名管道（不给 0x4）
const SDDL: &str = "O:BAG:BAD:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x12019b;;;AU)";
const INSTANCES: u32 = 16;
const BUFFER: u32 = 64 * 1024;

struct Pipe(HANDLE);
unsafe impl Send for Pipe {}
impl Drop for Pipe {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn create(first: bool) -> Option<Pipe> {
    let sd = Descriptor::parse(SDDL)?;
    let attributes = sd.attributes();
    let open = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
    let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let h = unsafe { CreateNamedPipeW(wide(PIPE).as_ptr(), open, mode, INSTANCES, BUFFER, BUFFER, 0, &attributes) };
    (h != INVALID_HANDLE_VALUE).then_some(Pipe(h))
}

/// 一直监听。第一个实例必须是自己建的，防止别人先占着名字
pub fn listen(stop: Arc<AtomicBool>, answer: impl Fn(&[u8], Caller) -> Vec<u8> + Send + Sync + 'static) -> bool {
    let answer = Arc::new(answer);
    let Some(mut pipe) = create(true) else { return false };
    while !stop.load(Ordering::SeqCst) {
        let connected = unsafe { ConnectNamedPipe(pipe.0, std::ptr::null_mut()) } != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        let Some(next) = create(false) else {
            // 实例都占满了：等一会儿再建
            std::thread::sleep(std::time::Duration::from_millis(200));
            match create(false) {
                Some(n) => {
                    serve_on_thread(std::mem::replace(&mut pipe, n), connected, &answer);
                    continue;
                }
                None => return false,
            }
        };
        serve_on_thread(std::mem::replace(&mut pipe, next), connected, &answer);
    }
    true
}

fn serve_on_thread(pipe: Pipe, connected: bool, answer: &Arc<impl Fn(&[u8], Caller) -> Vec<u8> + Send + Sync + 'static>) {
    if !connected {
        return;
    }
    let answer = answer.clone();
    std::thread::spawn(move || {
        let pipe = pipe;
        if let Some(line) = read_line(pipe.0) {
            if let Some(caller) = auth::caller(pipe.0) {
                write_all(pipe.0, &answer(&line, caller));
                unsafe { FlushFileBuffers(pipe.0) };
            }
        }
        unsafe { DisconnectNamedPipe(pipe.0) };
    });
}

fn read_line(pipe: HANDLE) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut buf = vec![0u8; 16 * 1024];
    while out.len() <= MAX_FRAME {
        let mut n = 0;
        if unsafe { ReadFile(pipe, buf.as_mut_ptr(), buf.len() as u32, &mut n, std::ptr::null_mut()) } == 0 || n == 0 {
            return None;
        }
        out.extend_from_slice(&buf[..n as usize]);
        if let Some(end) = out.iter().position(|b| *b == b'\n') {
            // 换行后面还有内容的，原样交给上层，由它拒绝
            let _ = end;
            return Some(out);
        }
    }
    Some(out)
}

fn write_all(pipe: HANDLE, mut data: &[u8]) {
    while !data.is_empty() {
        let mut n = 0;
        if unsafe { WriteFile(pipe, data.as_ptr(), data.len() as u32, &mut n, std::ptr::null_mut()) } == 0 || n == 0 {
            return;
        }
        data = &data[n as usize..];
    }
}
