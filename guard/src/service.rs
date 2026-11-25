//! 请求入口：大小、格式、版本和身份检查，写操作排队执行，状态查询不排队。
//!
//! 传输（macOS 的本地套接字、Windows 的命名管道）和调用方身份核验由各平台的服务程序负责，这里只收已核验的 [`Caller`]。

use crate::engine::{Caller, Engine, SharedMirror};
use crate::platform::Platform;
use crate::protocol::*;
use std::sync::Mutex;

pub struct Service<P: Platform> {
    engine: Mutex<Engine<P>>,
    mirror: SharedMirror,
    mono: fn() -> u64,
}

impl<P: Platform> Service<P> {
    /// `mono` 给状态查询用的单调时钟，和平台后端的是同一个
    pub fn new(engine: Engine<P>, mono: fn() -> u64) -> Self {
        let mirror = engine.mirror();
        Service { engine: Mutex::new(engine), mirror, mono }
    }

    /// 处理一帧请求，返回一帧应答（都以换行结尾）。
    pub fn handle_frame(&self, frame: &[u8], caller: Caller) -> Vec<u8> {
        let response = match parse(frame) {
            Ok(request) => self.handle(&request, caller),
            Err(e) => self.refuse(String::new(), e, caller),
        };
        let mut out = serde_json::to_vec(&response).unwrap_or_default();
        out.push(b'\n');
        out
    }

    pub fn handle(&self, request: &Request, caller: Caller) -> Response {
        if request.version != PROTOCOL {
            return self.refuse(request.operation_id.clone(), Code::ProtocolUnsupported.into(), caller);
        }
        if matches!(request.action, Action::Status {}) {
            let status = self.status(caller);
            return Response { version: PROTOCOL, ok: true, operation_id: request.operation_id.clone(), error: None, plan: None, status };
        }
        if !caller.allowed && !caller.admin {
            return self.refuse(request.operation_id.clone(), Code::CallerDenied.into(), caller);
        }
        if !valid_operation_id(&request.operation_id) {
            return self.refuse(String::new(), Failure::with(Code::RequestInvalid, "operationId"), caller);
        }
        self.engine.lock().unwrap_or_else(|e| e.into_inner()).handle(request, caller)
    }

    pub fn status(&self, caller: Caller) -> Status {
        self.mirror.lock().unwrap_or_else(|e| e.into_inner()).view(caller, (self.mono)())
    }

    /// 服务主循环每秒调用。写操作正在进行时跳过这一次
    pub fn tick(&self) {
        if let Ok(mut engine) = self.engine.try_lock() {
            engine.tick();
        }
    }

    fn refuse(&self, operation_id: String, error: Failure, caller: Caller) -> Response {
        Response { version: PROTOCOL, ok: false, operation_id, error: Some(error), plan: None, status: self.status(caller) }
    }
}

fn parse(frame: &[u8]) -> Result<Request, Failure> {
    if frame.len() > MAX_FRAME {
        return Err(Failure::with(Code::RequestInvalid, "请求过大"));
    }
    let body = frame.strip_suffix(b"\n").unwrap_or(frame);
    if body.contains(&b'\n') {
        return Err(Failure::with(Code::RequestInvalid, "一帧只能有一个请求"));
    }
    // 错误信息里不带请求内容，里面有节点凭据
    serde_json::from_slice(body).map_err(|_| Failure::with(Code::RequestInvalid, "请求格式无效"))
}
