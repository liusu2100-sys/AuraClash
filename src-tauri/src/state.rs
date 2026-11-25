//! 全局状态与数据目录。

use crate::aurasub::AuraSubConfig;
use crate::config::RuleSource;
use crate::profiles::ProfileIndex;
use crate::settings::{self, load_json, Settings};
use std::fs;
use std::path::PathBuf;
use std::process::Child;
use std::sync::Mutex;

pub struct Dirs {
    pub root: PathBuf,
    /// mihomo 的工作目录（GEO 数据、缓存、运行配置）
    pub core_home: PathBuf,
    pub profiles: PathBuf,
    pub logs: PathBuf,
}

impl Dirs {
    pub fn new(root: PathBuf) -> std::io::Result<Self> {
        let d = Dirs { core_home: root.join("core"), profiles: root.join("profiles"), logs: root.join("logs"), root };
        for p in [&d.root, &d.core_home, &d.profiles, &d.logs, &d.root.join("extend"), &d.root.join("backups")] {
            fs::create_dir_all(p)?;
        }
        // 目录里有控制器密钥、WebDAV 密码和订阅凭证，不让本机其他用户读取
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&d.root, fs::Permissions::from_mode(0o700))?;
        }
        Ok(d)
    }
    pub fn settings_file(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn profiles_file(&self) -> PathBuf {
        self.root.join("profiles.json")
    }
    pub fn aurasub_file(&self) -> PathBuf {
        self.root.join("aurasub.json")
    }
    pub fn runtime_config(&self) -> PathBuf {
        self.core_home.join("config.yaml")
    }
    pub fn profile_file(&self, id: &str) -> PathBuf {
        self.profiles.join(format!("{id}.yaml"))
    }
    pub fn extend_file(&self, scope: &str, kind: &str) -> PathBuf {
        let ext = if kind == "script" { "js" } else { "yaml" };
        self.root.join("extend").join(format!("{scope}.{kind}.{ext}"))
    }
    pub fn backups(&self) -> PathBuf {
        self.root.join("backups")
    }
    pub fn core_log(&self) -> PathBuf {
        self.logs.join("core.log")
    }
}

#[derive(Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreStatus {
    pub running: bool,
    pub starting: bool,
    pub error: Option<String>,
    pub version: Option<String>,
}

pub struct AppState {
    pub guard: crate::guard::GuardRuntime,
    pub protection: crate::protection::ProtectionRuntime,
    pub isolation: crate::isolation::IsolationRuntime,
    pub connection: crate::connection::ConnectionRuntime,
    pub dirs: Dirs,
    pub settings: Mutex<Settings>,
    pub profiles: Mutex<ProfileIndex>,
    pub aurasub: Mutex<AuraSubConfig>,
    pub rule_sources: Mutex<Vec<RuleSource>>,
    /// 最近一次构建配置时扩展产生的提示与日志
    pub notices: Mutex<Vec<crate::extend::Notice>>,
    pub core: Mutex<Option<Child>>,
    /// 当前内核进程的扩展 API 端口与密钥。设置可能已改，优雅退出要用启动时的那一组
    pub core_ctl: Mutex<Option<(u16, String)>>,
    /// 用户手动停止了内核：改设置时只保存，不把内核拉起来，崩溃监视也不介入
    pub user_stopped: std::sync::atomic::AtomicBool,
    pub status: Mutex<CoreStatus>,
    /// 串行化内核启动/重载，避免并发写配置
    pub op_lock: tokio::sync::Mutex<()>,
    /// 本进程是否设置过系统代理（退出时只清理自己设置的）
    pub sysproxy_owned: Mutex<bool>,
    /// 撤回或调整授权时唤醒上报任务，取消仍在读取/发送的旧授权请求。
    pub panel_consent_changed: tokio::sync::watch::Sender<u64>,
}

impl AppState {
    pub fn load(dirs: Dirs) -> Self {
        let mut s: Settings = load_json(&dirs.settings_file());
        if s.secret.is_empty() {
            s.secret = settings::random_secret();
            let _ = settings::save_json(&dirs.settings_file(), &s);
        }
        let mut profiles: ProfileIndex = load_json(&dirs.profiles_file());
        let now = crate::profiles::now();
        let mut defaults_changed = false;
        for profile in &mut profiles.items {
            if let Some(link) = &mut profile.panel {
                defaults_changed |= link.apply_default_consent(now);
            }
        }
        if defaults_changed {
            if let Err(e) = settings::save_json(&dirs.profiles_file(), &profiles) {
                log::warn!("保存默认基础统计设置失败: {e}");
            }
        }
        let aurasub: AuraSubConfig = load_json(&dirs.aurasub_file());
        let protection = crate::protection::ProtectionRuntime::load(&dirs.root);
        if protection.enabled() && s.mode != "rule" {
            s.mode = "rule".into();
            let _ = settings::save_json(&dirs.settings_file(), &s);
        }
        AppState {
            guard: crate::guard::GuardRuntime::default(),
            protection,
            isolation: crate::isolation::IsolationRuntime::load(&dirs.root),
            connection: crate::connection::ConnectionRuntime::default(),
            dirs,
            settings: Mutex::new(s),
            profiles: Mutex::new(profiles),
            aurasub: Mutex::new(aurasub),
            rule_sources: Mutex::new(vec![]),
            notices: Mutex::new(vec![]),
            core: Mutex::new(None),
            core_ctl: Mutex::new(None),
            user_stopped: std::sync::atomic::AtomicBool::new(false),
            status: Mutex::new(CoreStatus::default()),
            op_lock: tokio::sync::Mutex::new(()),
            sysproxy_owned: Mutex::new(false),
            panel_consent_changed: tokio::sync::watch::channel(0).0,
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn save_settings(&self, s: Settings) -> Result<(), String> {
        crate::protection::validate_mode(&self.protection.record(), &s.mode)?;
        settings::save_json(&self.dirs.settings_file(), &s)?;
        *self.settings.lock().unwrap() = s;
        Ok(())
    }

    pub fn save_profiles(&self) -> Result<(), String> {
        let idx = self.profiles.lock().unwrap().clone();
        settings::save_json(&self.dirs.profiles_file(), &idx)
    }

    /// 读取扩展文件内容，不存在时返回空串
    pub fn read_extend(&self, scope: &str, kind: &str) -> String {
        std::fs::read_to_string(self.dirs.extend_file(scope, kind)).unwrap_or_default()
    }

    pub fn save_aurasub(&self) -> Result<(), String> {
        let cfg = self.aurasub.lock().unwrap().clone();
        settings::save_json(&self.dirs.aurasub_file(), &cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::{consent, PanelLink};
    use crate::profiles::Profile;

    #[test]
    fn pending_statistics_defaults_are_persisted_once_without_overriding_choices() {
        let root = std::env::temp_dir().join(format!("aura-default-stats-{}", uuid::Uuid::new_v4().simple()));
        let dirs = Dirs::new(root.clone()).unwrap();
        let index = ProfileIndex { items: [consent::PENDING, consent::DENIED, consent::FULL].iter().enumerate().map(|(i, level)| Profile {
            id: i.to_string(), panel: Some(PanelLink { consent: (*level).into(), consented_at: if i == 0 { 0 } else { 42 }, ..Default::default() }), ..Default::default()
        }).collect() };
        settings::save_json(&dirs.profiles_file(), &index).unwrap();
        let state = AppState::load(dirs);
        let profiles = state.profiles.lock().unwrap().clone();
        assert_eq!(profiles.items[0].panel.as_ref().unwrap().consent, consent::BASIC);
        let granted_at = profiles.items[0].panel.as_ref().unwrap().consented_at;
        assert!(granted_at > 0);
        assert_eq!(profiles.items[1], index.items[1]);
        assert_eq!(profiles.items[2], index.items[2]);
        drop(state);
        let state = AppState::load(Dirs::new(root.clone()).unwrap());
        assert_eq!(state.profiles.lock().unwrap().items, profiles.items);
        let persisted: ProfileIndex = settings::load_json(&state.dirs.profiles_file());
        assert_eq!(persisted.items[0].panel.as_ref().unwrap().consented_at, granted_at);
        drop(state);
        fs::remove_dir_all(root).unwrap();
    }
}
