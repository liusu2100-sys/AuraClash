//! 测试用的假服务：真实的协议、引擎和本地套接字，系统部分换成内存里的假平台，不碰 PF、TUN、路由和 DNS。
//! 只给客户端的真实应用实测用，安装包里没有它。
//!
//! 用法：fake_service <套接字> <状态文件> [普通内核的 pid 文件]
//! 标准输入一行一个命令：core-exit、probe on|off、tamper（清掉规则）、forgive（清掉违规记录）、usage <上传> <下载>、conflict <名字>|none、refuse on|off（收到请求不答）、dump

#[cfg(not(unix))]
fn main() {}

#[cfg(unix)]
fn main() {
    unix::run();
}

#[cfg(unix)]
mod unix {
    use aura_guard::engine::{Caller, Engine};
    use aura_guard::fake::Fake;
    use aura_guard::node::Limits;
    use aura_guard::platform::Journal;
    use aura_guard::policy::RuleSet;
    use aura_guard::protocol::{Action, Request, MAX_FRAME};
    use aura_guard::service::Service;
    use serde::{Deserialize, Serialize};
    use serde_json::json;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, OnceLock};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    extern "C" {
        fn getuid() -> u32;
        fn kill(pid: i32, signal: i32) -> i32;
    }

    /// 服务崩溃重启之后还在的东西：恢复记录、系统规则、路由
    #[derive(Default, Serialize, Deserialize)]
    struct Saved {
        journal: Option<Journal>,
        rules: Option<RuleSet>,
        captured: bool,
    }

    fn mono() -> u64 {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_secs() + 100
    }

    fn wall() -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
    }

    #[derive(Clone)]
    struct Host {
        fake: Fake,
        service: Arc<Service<Fake>>,
        state: PathBuf,
        core_pid: Option<PathBuf>,
        refuse: Arc<AtomicBool>,
    }

    impl Host {
        /// 普通内核的进程还在，就算普通接管没停
        fn refresh(&self) {
            let alive = self.core_pid.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| s.trim().parse::<i32>().ok()).is_some_and(|pid| unsafe { kill(pid, 0) } == 0);
            let mut w = self.fake.world();
            w.mono = mono();
            w.wall = wall();
            w.foreign = alive.then(|| "AuraCore".to_string());
        }

        fn save(&self) {
            let saved = {
                let w = self.fake.world();
                Saved { journal: w.disk.clone(), rules: w.rules.clone(), captured: w.captured }
            };
            let _ = std::fs::write(&self.state, serde_json::to_vec(&saved).unwrap_or_default());
        }

        fn serve(&self, stream: UnixStream) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut line = Vec::new();
            if BufReader::new((&stream).take(MAX_FRAME as u64 + 1)).read_until(b'\n', &mut line).is_err() || self.refuse.load(Ordering::SeqCst) {
                return;
            }
            self.refresh();
            // 真实服务里只有安装程序以管理员身份调用的入口能恢复，这里放开给测试
            let admin = serde_json::from_slice::<Request>(&line).is_ok_and(|r| matches!(r.action, Action::Recover {}));
            let out = self.service.handle_frame(&line, Caller { uid: unsafe { getuid() }, admin, allowed: true });
            self.save();
            let _ = (&stream).write_all(&out);
        }

        fn control(&self, line: &str) -> String {
            let words: Vec<&str> = line.split_whitespace().collect();
            let mut w = self.fake.world();
            match words.as_slice() {
                ["core-exit"] => w.core = None,
                ["probe", v] => w.probe_ok = *v == "on",
                ["tamper"] => w.rules = None,
                ["forgive"] => w.violations.clear(),
                ["usage", up, down] => {
                    w.usage.0 += up.parse::<u64>().unwrap_or(0);
                    w.usage.1 += down.parse::<u64>().unwrap_or(0);
                }
                ["conflict", v] => w.conflict = (*v != "none").then(|| v.to_string()),
                ["refuse", v] => self.refuse.store(*v == "on", Ordering::SeqCst),
                ["dump"] => {
                    return json!({
                        "phase": w.disk.as_ref().map(|j| j.phase),
                        "nodes": w.disk.as_ref().map(|j| j.policy.nodes.len()),
                        "servers": w.core.as_ref().and_then(|c| c["proxies"].as_array().map(|p| p.iter().map(|n| format!("{}:{}", n["server"].as_str().unwrap_or(""), n["port"])).collect::<Vec<_>>())),
                        "stage": w.rules.as_ref().map(|r| r.stage),
                        "endpoints": w.rules.as_ref().map(|r| r.endpoints.len()),
                        "lan": w.rules.as_ref().map(|r| r.lan.len()),
                        "rules": w.rules.is_some(),
                        "core": w.core.is_some(),
                        "captured": w.captured,
                        "notAfter": w.disk.as_ref().and_then(|j| j.policy.not_after),
                        "suspended": w.disk.as_ref().and_then(|j| j.policy.suspended),
                        "violations": w.violations,
                    })
                    .to_string()
                }
                _ => return "unknown".into(),
            }
            "ok".into()
        }
    }

    pub fn run() {
        let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
        let [socket, state, rest @ ..] = args.as_slice() else {
            eprintln!("用法：fake_service <套接字> <状态文件> [pid 文件]");
            std::process::exit(2);
        };
        let saved: Saved = std::fs::read(state).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let fake = Fake::default();
        {
            let mut w = fake.world();
            w.mono = mono();
            w.wall = wall();
            w.disk = saved.journal;
            w.rules = saved.rules;
            w.captured = saved.captured;
            w.booting = true;
        }
        let engine = Engine::boot(fake.clone(), Limits { allow_loopback: true });
        fake.world().booting = false;
        let host = Host { fake, service: Arc::new(Service::new(engine, mono)), state: state.clone(), core_pid: rest.first().cloned(), refuse: Arc::default() };
        host.save();
        let _ = std::fs::remove_file(socket);
        let listener = UnixListener::bind(socket).expect("监听套接字");
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)).expect("限制套接字权限");
        let ticking = host.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            ticking.refresh();
            ticking.service.tick();
            ticking.save();
        });
        let serving = host.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let host = serving.clone();
                std::thread::spawn(move || host.serve(stream));
            }
        });
        println!("ready");
        // 标准输入关掉就退出，测试脚本异常结束时不会留下进程
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            println!("{}", host.control(&line));
        }
    }
}
