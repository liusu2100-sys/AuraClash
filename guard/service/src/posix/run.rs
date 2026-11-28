//! 调用系统命令。只用固定路径，不经过 shell，环境变量清空，有时限；出错时不带命令的输出，里面可能有地址。

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(15);

pub struct Output {
    pub ok: bool,
    pub stdout: Vec<u8>,
}

fn find(name: &str) -> Option<String> {
    ["/usr/sbin", "/usr/bin", "/sbin", "/bin"].iter().map(|d| format!("{d}/{name}")).find(|p| Path::new(p).exists())
}

pub fn exists(name: &str) -> bool {
    find(name).is_some()
}

pub fn run(name: &str, args: &[&str], input: Option<&str>) -> Result<Output, String> {
    spawn(name, args, input, false)
}

/// 错误输出也收进来。有的命令（如 pfctl）把结果打印在错误输出里
pub fn merged(name: &str, args: &[&str], input: Option<&str>) -> Result<Output, String> {
    spawn(name, args, input, true)
}

fn spawn(name: &str, args: &[&str], input: Option<&str>, merge: bool) -> Result<Output, String> {
    let program = find(name).ok_or(format!("没有找到 {name}"))?;
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .env("LC_ALL", "C")
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .current_dir("/")
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(if merge { Stdio::piped() } else { Stdio::null() })
        .spawn()
        .map_err(|_| format!("{name} 无法执行"))?;
    // 先写完再读会在输出很大时卡住，所以写和读各用一个线程
    let writer = child.stdin.take().zip(input.map(str::to_string)).map(|(mut pipe, text)| {
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        })
    });
    let mut pipe = child.stdout.take().ok_or("没有输出")?;
    let reader = std::thread::spawn(move || {
        let mut out = vec![];
        let _ = pipe.read_to_end(&mut out);
        out
    });
    let errors = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut out = vec![];
            let _ = pipe.read_to_end(&mut out);
            out
        })
    });
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{name} 超时"));
            }
        }
    };
    if let Some(w) = writer {
        let _ = w.join();
    }
    let mut stdout = reader.join().unwrap_or_default();
    if let Some(e) = errors {
        stdout.extend(e.join().unwrap_or_default());
    }
    Ok(Output { ok: status.success(), stdout })
}

pub fn check(name: &str, args: &[&str], input: Option<&str>) -> Result<Vec<u8>, String> {
    let out = run(name, args, input)?;
    if out.ok { Ok(out.stdout) } else { Err(format!("{name} 执行失败")) }
}

pub fn json(name: &str, args: &[&str]) -> Result<serde_json::Value, String> {
    let out = check(name, args, None)?;
    if out.iter().all(u8::is_ascii_whitespace) {
        return Ok(serde_json::Value::Array(vec![]));
    }
    serde_json::from_slice(&out).map_err(|_| format!("{name} 的输出无法识别"))
}
