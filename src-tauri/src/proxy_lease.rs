//! A private, crash-recoverable snapshot of settings changed by this application.

use crate::state::AppState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::process::Command;
use std::{fs::OpenOptions, io::Write};

const FILE: &str = ".proxy-session.json";

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Entry {
    service: String,
    kind: String,
    value: Value,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Lease {
    before: Vec<Entry>,
    after: Option<Vec<Entry>>,
    port: u16,
    #[serde(default)]
    pac_url: String,
    fake: bool,
}

fn fake(state: &AppState) -> bool {
    cfg!(debug_assertions)
        && state.dirs.root.file_name().and_then(|s| s.to_str()) == Some("io.github.auraclash.ft")
        && std::env::var("AURA_CONNECTION_TEST_MODE").as_deref() == Ok("1")
}

pub fn testing(state: &AppState) -> bool {
    fake(state)
}

fn command(program: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd
        .output()
        .map_err(|_| "无法读取或恢复系统代理配置".to_string())?;
    if !out.status.success() {
        return Err("系统拒绝读取或恢复代理配置".into());
    }
    String::from_utf8(out.stdout)
        .map(|s| s.trim().to_string())
        .map_err(|_| "无法解析系统代理配置".into())
}

#[cfg(target_os = "macos")]
fn field<'a>(value: &'a str, key: &str) -> &'a str {
    value
        .lines()
        .find_map(|line| line.strip_prefix(key).map(str::trim))
        .unwrap_or("")
}

fn capture(state: &AppState) -> Result<Vec<Entry>, String> {
    if fake(state) {
        return Ok(vec![]);
    }
    #[cfg(target_os = "macos")]
    {
        let mut entries = vec![];
        let services = command("networksetup", &["-listallnetworkservices"])?;
        for service in services
            .lines()
            .skip(1)
            .filter(|s| !s.is_empty() && !s.starts_with('*'))
        {
            for kind in ["webproxy", "securewebproxy", "socksfirewallproxy"] {
                let raw = command("networksetup", &[&format!("-get{kind}"), service])?;
                if field(&raw, "Authenticated Proxy Enabled:") == "1" {
                    return Err("现有系统代理带认证，请先在原代理软件中断开，避免覆盖凭据".into());
                }
                entries.push(Entry {
                    service: service.into(),
                    kind: kind.into(),
                    value: json!({
                        "enabled": field(&raw, "Enabled:") == "Yes", "host": field(&raw, "Server:"),
                        "port": field(&raw, "Port:").parse::<u16>().unwrap_or(0)
                    }),
                });
            }
            let pac = command("networksetup", &["-getautoproxyurl", service])?;
            entries.push(Entry { service: service.into(), kind: "pac".into(), value: json!({"enabled": field(&pac, "Enabled:") == "Yes", "url": field(&pac, "URL:")}) });
            let bypass = command("networksetup", &["-getproxybypassdomains", service])?;
            let domains: Vec<&str> = if bypass.starts_with("There aren't any") {
                vec![]
            } else {
                bypass.lines().collect()
            };
            entries.push(Entry {
                service: service.into(),
                kind: "bypass".into(),
                value: json!(domains),
            });
        }
        if entries.is_empty() {
            return Err("没有可管理的网络服务".into());
        }
        Ok(entries)
    }
    #[cfg(target_os = "linux")]
    {
        let mut entries = vec![];
        for (schema, keys) in [
            (
                "org.gnome.system.proxy",
                vec!["mode", "autoconfig-url", "ignore-hosts"],
            ),
            ("org.gnome.system.proxy.http", vec!["host", "port"]),
            ("org.gnome.system.proxy.https", vec!["host", "port"]),
            ("org.gnome.system.proxy.socks", vec!["host", "port"]),
        ] {
            for key in keys {
                entries.push(Entry {
                    service: schema.into(),
                    kind: key.into(),
                    value: json!(command("gsettings", &["get", schema, key])?),
                });
            }
        }
        Ok(entries)
    }
    #[cfg(windows)]
    {
        let mut entries = vec![];
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
        for name in [
            "ProxyEnable",
            "ProxyServer",
            "ProxyOverride",
            "AutoConfigURL",
        ] {
            let raw = command("reg", &["query", key, "/v", name]).ok();
            let value = raw.as_deref().and_then(|s| s.lines().find(|l| l.contains("REG_"))).map(|s| {
                if let Some((_, value)) = s.split_once("REG_DWORD") { json!({"type": "REG_DWORD", "data": value.trim()}) }
                else { json!({"type": "REG_SZ", "data": s.split_once("REG_SZ").map(|(_, v)| v.trim()).unwrap_or("")}) }
            }).unwrap_or(Value::Null);
            entries.push(Entry {
                service: key.into(),
                kind: name.into(),
                value,
            });
        }
        Ok(entries)
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    Err("当前系统尚不支持代理接管".into())
}

fn restore_entry(entry: &Entry) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let service = entry.service.as_str();
        let v = &entry.value;
        if entry.kind == "bypass" {
            let mut args = vec!["-setproxybypassdomains", service];
            let domains: Vec<&str> = v
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if domains.is_empty() {
                args.push("Empty");
            } else {
                args.extend(domains);
            }
            command("networksetup", &args)?;
        } else if entry.kind == "pac" {
            let url = v["url"].as_str().unwrap_or("");
            if !url.is_empty() && url != "(null)" {
                command("networksetup", &["-setautoproxyurl", service, url])?;
            }
            command(
                "networksetup",
                &[
                    "-setautoproxystate",
                    service,
                    if v["enabled"] == true { "on" } else { "off" },
                ],
            )?;
        } else {
            let host = v["host"].as_str().unwrap_or("");
            let port = v["port"].as_u64().unwrap_or(0).to_string();
            if !host.is_empty() && port != "0" {
                command(
                    "networksetup",
                    &[&format!("-set{}", entry.kind), service, host, &port],
                )?;
            }
            command(
                "networksetup",
                &[
                    &format!("-set{}state", entry.kind),
                    service,
                    if v["enabled"] == true { "on" } else { "off" },
                ],
            )?;
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        command(
            "gsettings",
            &[
                "set",
                &entry.service,
                &entry.kind,
                entry.value.as_str().ok_or("代理快照无效")?,
            ],
        )?;
        Ok(())
    }
    #[cfg(windows)]
    {
        if entry.value.is_null() {
            let _ = command("reg", &["delete", &entry.service, "/v", &entry.kind, "/f"]);
        } else {
            command(
                "reg",
                &[
                    "add",
                    &entry.service,
                    "/v",
                    &entry.kind,
                    "/t",
                    entry.value["type"].as_str().ok_or("代理快照无效")?,
                    "/d",
                    entry.value["data"].as_str().ok_or("代理快照无效")?,
                    "/f",
                ],
            )?;
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    {
        let _ = entry;
        Err("当前系统尚不支持代理接管".into())
    }
}

fn save(state: &AppState, lease: &Lease) -> Result<(), String> {
    let path = state.dirs.root.join(FILE);
    let tmp = state
        .dirs
        .root
        .join(format!(".proxy-session-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(lease).map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

pub fn acquire(state: &AppState) -> Result<(), String> {
    acquire_with(
        state,
        fake(state),
        || capture(state),
        || {
            if fake(state) {
                Ok(())
            } else {
                crate::sysproxy::apply(state)
            }
        },
        || active(state),
    )
}

fn acquire_with(
    state: &AppState,
    fake: bool,
    mut read: impl FnMut() -> Result<Vec<Entry>, String>,
    apply: impl FnOnce() -> Result<(), String>,
    active: impl FnOnce() -> bool,
) -> Result<(), String> {
    let lease = Lease {
        before: read()?,
        after: None,
        port: state.settings().mixed_port,
        pac_url: expected_pac_url(state),
        fake,
    };
    save(state, &lease)?;
    *state.connection.lease.lock().unwrap() = Some(lease);
    let result = apply();
    // Failed apply can still change PAC state or bypass domains; journal those changes too.
    let recorded = read().and_then(|after| {
        let mut guard = state.connection.lease.lock().unwrap();
        let lease = guard.as_mut().ok_or("代理恢复快照丢失")?;
        lease.after = Some(after);
        save(state, lease)
    });
    if let Err(error) = result {
        return Err(match recorded {
            Ok(()) => error,
            Err(journal) => format!("{error}；记录恢复状态失败：{journal}"),
        });
    }
    recorded?;
    if !active() {
        return Err("系统代理接管未生效".into());
    }
    Ok(())
}

fn expected_pac_url(state: &AppState) -> String {
    format!(
        "http://127.0.0.1:{}/pac",
        crate::system::pac_port(&state.settings())
    )
}

pub fn active(state: &AppState) -> bool {
    if fake(state) {
        return state.settings().system_proxy;
    }
    if !state.settings().pac_enabled {
        return crate::sysproxy::status(state);
    }
    let expected = format!(
        "http://127.0.0.1:{}/pac",
        crate::system::pac_port(&state.settings())
    );
    capture(state)
        .map(|entries| {
            entries.iter().any(|e| {
                #[cfg(target_os = "macos")]
                {
                    e.kind == "pac" && e.value["enabled"] == true && e.value["url"] == expected
                }
                #[cfg(target_os = "linux")]
                {
                    e.kind == "autoconfig-url"
                        && e.value.as_str().is_some_and(|s| s.contains(&expected))
                }
                #[cfg(windows)]
                {
                    e.kind == "AutoConfigURL" && e.value["data"] == expected
                }
                #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
                {
                    let _ = (e, &expected);
                    false
                }
            })
        })
        .unwrap_or(false)
}

fn owned_endpoint(value: &Value, port: u16) -> bool {
    matches!(value["host"].as_str(), Some("127.0.0.1" | "localhost"))
        && value["port"].as_u64() == Some(u64::from(port))
}

fn pending_owned(entry: &Entry, current: &[Entry], port: u16, pac_url: &str) -> bool {
    if owned_endpoint(&entry.value, port) || entry.value["url"].as_str() == Some(pac_url) {
        return true;
    }
    let get = |service: &str, kind: &str| {
        current
            .iter()
            .find(|e| e.service == service && e.kind == kind)
            .map(|e| &e.value)
    };
    let linux_endpoint = |service: &str| {
        let host = get(service, "host").and_then(Value::as_str).unwrap_or("");
        let raw_port = get(service, "port").and_then(Value::as_str).unwrap_or("");
        matches!(
            host,
            "'127.0.0.1'" | "'localhost'" | "\"127.0.0.1\"" | "\"localhost\""
        ) && raw_port.parse::<u16>().ok() == Some(port)
    };
    if entry.service.starts_with("org.gnome.system.proxy.") {
        return linux_endpoint(&entry.service);
    }
    if entry.service == "org.gnome.system.proxy" {
        let mode = get(&entry.service, "mode")
            .and_then(Value::as_str)
            .unwrap_or("");
        let pac = get(&entry.service, "autoconfig-url")
            .and_then(Value::as_str)
            .unwrap_or("");
        return (mode == "'auto'" && pac == format!("'{pac_url}'"))
            || mode == "'manual'"
                && ["http", "https", "socks"]
                    .iter()
                    .any(|kind| linux_endpoint(&format!("org.gnome.system.proxy.{kind}")));
    }
    if entry.kind == "AutoConfigURL" {
        return entry.value["data"].as_str() == Some(pac_url);
    }
    if matches!(
        entry.kind.as_str(),
        "ProxyEnable" | "ProxyServer" | "ProxyOverride"
    ) {
        let server = get(&entry.service, "ProxyServer")
            .and_then(|v| v["data"].as_str())
            .unwrap_or("");
        return !server.is_empty()
            && server.split(';').all(|part| {
                let address = part.split_once('=').map_or(part, |(_, value)| value);
                reqwest::Url::parse(&format!("http://{address}")).is_ok_and(|url| {
                    matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
                        && url.port() == Some(port)
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.path() == "/"
                        && url.query().is_none()
                        && url.fragment().is_none()
                })
            });
    }
    false
}

fn should_restore(
    before: &Entry,
    after: Option<&Entry>,
    current: &Entry,
    all: &[Entry],
    lease: &Lease,
) -> bool {
    if let Some(after) = after {
        return current == after && before != after;
    }
    // An interrupted apply has no final snapshot. Only recover settings still pointing to our endpoint.
    before != current && pending_owned(current, all, lease.port, &lease.pac_url)
}

pub fn restore(state: &AppState) -> Result<bool, String> {
    restore_with(state, fake(state), || capture(state), restore_entry)
}

fn restore_with(
    state: &AppState,
    fake: bool,
    read: impl FnOnce() -> Result<Vec<Entry>, String>,
    mut write: impl FnMut(&Entry) -> Result<(), String>,
) -> Result<bool, String> {
    let mut guard = state.connection.lease.lock().unwrap();
    if guard.is_none() && state.dirs.root.join(FILE).is_file() {
        let raw = std::fs::read(state.dirs.root.join(FILE)).map_err(|e| e.to_string())?;
        *guard =
            Some(serde_json::from_slice(&raw).map_err(|_| "代理恢复快照损坏，请检查网络设置")?);
    }
    if let Some(lease) = guard.as_mut() {
        if lease.pac_url.is_empty() {
            lease.pac_url = expected_pac_url(state);
        }
    }
    let Some(lease) = guard.as_ref() else {
        return Ok(false);
    };
    if lease.fake != fake {
        return Err("代理恢复快照与当前运行环境不符".into());
    }
    if !lease.fake {
        let current = read()?;
        let mut errors = vec![];
        for before in &lease.before {
            let same = |e: &&Entry| e.service == before.service && e.kind == before.kind;
            let after = lease
                .after
                .as_ref()
                .and_then(|entries| entries.iter().find(same));
            if let Some(now) = current.iter().find(same) {
                if should_restore(before, after, now, &current, lease) {
                    if let Err(error) = write(before) {
                        errors.push(error);
                    }
                } else if lease.after.is_none() && before != now {
                    errors.push("上次接管未完成，部分配置的归属无法确认；已保留恢复快照，请检查系统网络设置".into());
                }
            }
        }
        if !errors.is_empty() {
            return Err(errors.join("；"));
        }
    }
    let path = state.dirs.root.join(FILE);
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    *guard = None;
    *state.sysproxy_owned.lock().unwrap() = false;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Fixture {
        state: AppState,
    }
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("aura-recovery-{}", uuid::Uuid::new_v4()));
            Self {
                state: AppState::load(crate::state::Dirs::new(root).unwrap()),
            }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.state.dirs.root);
        }
    }
    fn entry(kind: &str, value: Value) -> Entry {
        Entry {
            service: "service".into(),
            kind: kind.into(),
            value,
        }
    }
    fn lease(before: Vec<Entry>, after: Option<Vec<Entry>>) -> Lease {
        Lease {
            before,
            after,
            port: 7899,
            pac_url: "http://127.0.0.1:19099/pac".into(),
            fake: false,
        }
    }
    fn recover(state: &AppState, os: &RefCell<Vec<Entry>>) -> Result<bool, String> {
        restore_with(
            state,
            false,
            || Ok(os.borrow().clone()),
            |old| {
                let mut entries = os.borrow_mut();
                *entries
                    .iter_mut()
                    .find(|e| e.service == old.service && e.kind == old.kind)
                    .unwrap() = old.clone();
                Ok(())
            },
        )
    }
    #[test]
    fn external_proxy_changes_are_not_overwritten() {
        let entry = |value| Entry {
            service: "service".into(),
            kind: "manual".into(),
            value,
        };
        let before = entry(json!({"enabled": false}));
        let ours = entry(json!({"host": "127.0.0.1", "port": 7899}));
        let external = entry(json!({"host": "other", "port": 8080}));
        let journal = lease(vec![before.clone()], None);
        assert!(should_restore(
            &before,
            Some(&ours),
            &ours,
            std::slice::from_ref(&ours),
            &journal
        ));
        assert!(!should_restore(
            &before,
            Some(&ours),
            &external,
            std::slice::from_ref(&external),
            &journal
        ));
        assert!(should_restore(
            &before,
            None,
            &ours,
            std::slice::from_ref(&ours),
            &journal
        ));
        assert!(!should_restore(
            &before,
            None,
            &external,
            std::slice::from_ref(&external),
            &journal
        ));
    }

    #[test]
    fn failed_apply_journals_partial_pac_and_bypass_changes_and_rolls_back() {
        let f = Fixture::new();
        let before = vec![
            entry(
                "pac",
                json!({"enabled": true, "url": "https://old.example/proxy.pac"}),
            ),
            entry("bypass", json!(["internal.example"])),
        ];
        let os = RefCell::new(before.clone());
        let result = acquire_with(
            &f.state,
            false,
            || Ok(os.borrow().clone()),
            || {
                *os.borrow_mut() = vec![
                    entry(
                        "pac",
                        json!({"enabled": false, "url": "https://old.example/proxy.pac"}),
                    ),
                    entry("bypass", json!(["localhost"])),
                ];
                Err("apply interrupted".into())
            },
            || false,
        );
        assert_eq!(result.unwrap_err(), "apply interrupted");
        assert!(f
            .state
            .connection
            .lease
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .after
            .is_some());
        assert!(recover(&f.state, &os).unwrap());
        assert!(os.borrow().eq(&before));
        assert!(!f.state.dirs.root.join(FILE).exists());
    }

    #[test]
    fn snapshot_is_reloaded_after_process_state_is_lost() {
        let f = Fixture::new();
        let before = entry(
            "manual",
            json!({"enabled": false, "host": "old", "port": 8080}),
        );
        let ours = entry(
            "manual",
            json!({"enabled": true, "host": "127.0.0.1", "port": 7899}),
        );
        save(
            &f.state,
            &lease(vec![before.clone()], Some(vec![ours.clone()])),
        )
        .unwrap();
        assert!(f.state.connection.lease.lock().unwrap().is_none());
        let os = RefCell::new(vec![ours]);
        assert!(recover(&f.state, &os).unwrap());
        assert!(os.borrow().eq(&vec![before]));
        assert!(!recover(&f.state, &os).unwrap());
    }

    #[test]
    fn failed_restore_keeps_journal_restores_other_entries_and_can_retry() {
        let f = Fixture::new();
        let before = vec![
            entry("webproxy", json!({"enabled": false})),
            entry("securewebproxy", json!({"enabled": false})),
        ];
        let after = vec![
            entry("webproxy", json!({"host": "127.0.0.1", "port": 7899})),
            entry("securewebproxy", json!({"host": "127.0.0.1", "port": 7899})),
        ];
        save(&f.state, &lease(before.clone(), Some(after.clone()))).unwrap();
        let os = RefCell::new(after);
        let mut attempted = vec![];
        let failed = restore_with(
            &f.state,
            false,
            || Ok(os.borrow().clone()),
            |old| {
                attempted.push(old.kind.clone());
                if old.kind == "webproxy" {
                    return Err("permission denied".into());
                }
                os.borrow_mut()[1] = old.clone();
                Ok(())
            },
        );
        assert!(failed.is_err());
        assert_eq!(attempted, ["webproxy", "securewebproxy"]);
        assert!(f.state.dirs.root.join(FILE).exists());
        assert!(f.state.connection.lease.lock().unwrap().is_some());
        assert!(recover(&f.state, &os).unwrap());
        assert!(os.borrow().eq(&before));
    }

    #[test]
    fn later_external_edits_are_preserved_while_unchanged_entries_restore() {
        let f = Fixture::new();
        let before = vec![
            entry("webproxy", json!({"enabled": false})),
            entry("bypass", json!(["old"])),
        ];
        let ours = vec![
            entry("webproxy", json!({"host": "127.0.0.1", "port": 7899})),
            entry("bypass", json!(["localhost"])),
        ];
        let external = entry("webproxy", json!({"host": "other-proxy", "port": 9000}));
        save(&f.state, &lease(before.clone(), Some(ours.clone()))).unwrap();
        let os = RefCell::new(vec![external.clone(), ours[1].clone()]);
        assert!(recover(&f.state, &os).unwrap());
        assert!(os.borrow()[0] == external);
        assert!(os.borrow()[1] == before[1]);
    }

    #[test]
    fn pending_recovery_matches_exact_port_and_pac_url_not_substrings() {
        let f = Fixture::new();
        let before = vec![
            entry("manual", json!({"enabled": false})),
            entry("pac", json!({"enabled": false, "url": ""})),
        ];
        let wrong = vec![
            entry("manual", json!({"host": "127.0.0.1", "port": 17899})),
            entry(
                "pac",
                json!({"enabled": true, "url": "http://127.0.0.1:19999/pac"}),
            ),
        ];
        save(&f.state, &lease(before.clone(), None)).unwrap();
        let os = RefCell::new(wrong.clone());
        assert!(recover(&f.state, &os).is_err());
        assert!(f.state.dirs.root.join(FILE).exists());
        assert!(os.borrow().eq(&wrong));
        save(&f.state, &lease(before.clone(), None)).unwrap();
        *os.borrow_mut() = vec![
            entry("manual", json!({"host": "localhost", "port": 7899})),
            entry(
                "pac",
                json!({"enabled": true, "url": "http://127.0.0.1:19099/pac"}),
            ),
        ];
        assert!(recover(&f.state, &os).unwrap());
        assert!(os.borrow().eq(&before));
    }

    #[test]
    fn split_linux_settings_have_to_match_both_host_and_port() {
        let mut host = entry("host", json!("'127.0.0.1'"));
        host.service = "org.gnome.system.proxy.http".into();
        let mut port = entry("port", json!("7899"));
        port.service = host.service.clone();
        let mut mode = entry("mode", json!("'manual'"));
        mode.service = "org.gnome.system.proxy".into();
        let current = vec![host.clone(), port.clone(), mode.clone()];
        for e in &current {
            assert!(pending_owned(
                e,
                &current,
                7899,
                "http://127.0.0.1:19099/pac"
            ));
        }
        assert!(!pending_owned(
            &host,
            &current,
            899,
            "http://127.0.0.1:19099/pac"
        ));
        assert!(!pending_owned(
            &mode,
            &current,
            899,
            "http://127.0.0.1:19099/pac"
        ));
    }

    #[test]
    fn windows_proxy_map_cannot_mix_our_endpoint_with_an_external_one() {
        let ours = entry(
            "ProxyServer",
            json!({"type": "REG_SZ", "data": "http=127.0.0.1:7899;https=localhost:7899"}),
        );
        assert!(pending_owned(&ours, std::slice::from_ref(&ours), 7899, ""));
        let external = entry(
            "ProxyServer",
            json!({"type": "REG_SZ", "data": "http=127.0.0.1:7899;https=other:8080"}),
        );
        assert!(!pending_owned(
            &external,
            std::slice::from_ref(&external),
            7899,
            ""
        ));
    }

    #[test]
    fn corrupt_snapshot_is_kept_and_does_not_call_os_adapters() {
        let f = Fixture::new();
        std::fs::write(f.state.dirs.root.join(FILE), b"not valid json").unwrap();
        assert!(restore_with(
            &f.state,
            false,
            || panic!("must not read OS"),
            |_| panic!("must not write OS")
        )
        .is_err());
        assert_eq!(
            std::fs::read(f.state.dirs.root.join(FILE)).unwrap(),
            b"not valid json"
        );
    }

    #[test]
    fn environment_mismatch_keeps_snapshot_without_touching_os() {
        let f = Fixture::new();
        let mut journal = lease(vec![], Some(vec![]));
        journal.fake = true;
        save(&f.state, &journal).unwrap();
        assert!(restore_with(
            &f.state,
            false,
            || panic!("must not read OS"),
            |_| panic!("must not write OS")
        )
        .is_err());
        assert!(f.state.dirs.root.join(FILE).exists());
    }

    #[test]
    fn private_snapshot_replaces_atomically_and_leaves_no_temporary_files() {
        let f = Fixture::new();
        let mut journal = lease(vec![], None);
        save(&f.state, &journal).unwrap();
        journal.after = Some(vec![]);
        save(&f.state, &journal).unwrap();
        let stored: Lease =
            serde_json::from_slice(&std::fs::read(f.state.dirs.root.join(FILE)).unwrap()).unwrap();
        assert!(stored.after.is_some());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(f.state.dirs.root.join(FILE))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        assert!(!std::fs::read_dir(&f.state.dirs.root).unwrap().any(|e| e
            .unwrap()
            .path()
            .extension()
            .is_some_and(|v| v == "tmp")));
    }

    #[test]
    fn pending_unattributed_changes_keep_the_snapshot_for_manual_review() {
        let f = Fixture::new();
        let before = entry(
            "pac",
            json!({"enabled": true, "url": "https://previous.example/pac"}),
        );
        let incomplete = entry(
            "pac",
            json!({"enabled": false, "url": "https://previous.example/pac"}),
        );
        save(&f.state, &lease(vec![before.clone()], None)).unwrap();
        let os = RefCell::new(vec![incomplete.clone()]);
        assert!(recover(&f.state, &os).unwrap_err().contains("归属无法确认"));
        assert!(os.borrow()[0] == incomplete);
        assert!(f.state.dirs.root.join(FILE).exists());
        *os.borrow_mut() = vec![before];
        assert!(recover(&f.state, &os).unwrap());
        assert!(!f.state.dirs.root.join(FILE).exists());
    }

    #[test]
    fn snapshot_write_failure_does_not_start_apply_or_leave_temporary_files() {
        let f = Fixture::new();
        std::fs::create_dir(f.state.dirs.root.join(FILE)).unwrap();
        let failed = acquire_with(
            &f.state,
            false,
            || Ok(vec![]),
            || panic!("must persist snapshot before touching OS"),
            || panic!("apply must not run"),
        );
        assert!(failed.is_err());
        assert!(f.state.connection.lease.lock().unwrap().is_none());
        assert!(!std::fs::read_dir(&f.state.dirs.root).unwrap().any(|e| e
            .unwrap()
            .path()
            .extension()
            .is_some_and(|v| v == "tmp")));
    }

    #[test]
    fn old_snapshots_without_pac_url_remain_readable() {
        let f = Fixture::new();
        let old = json!({"before": [], "after": [], "port": 7899, "fake": false});
        std::fs::write(
            f.state.dirs.root.join(FILE),
            serde_json::to_vec(&old).unwrap(),
        )
        .unwrap();
        assert!(restore_with(
            &f.state,
            false,
            || Ok(vec![]),
            |_| panic!("empty snapshot must not write OS")
        )
        .unwrap());
    }
}
