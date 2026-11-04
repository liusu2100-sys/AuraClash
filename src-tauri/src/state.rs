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
}

impl AppState {
    pub fn load(dirs: Dirs) -> Self {
        let mut s: Settings = load_json(&dirs.settings_file());
        if s.secret.is_empty() {
            s.secret = settings::random_secret();
            let _ = settings::save_json(&dirs.settings_file(), &s);
        }
        let profiles: ProfileIndex = load_json(&dirs.profiles_file());
        let aurasub: AuraSubConfig = load_json(&dirs.aurasub_file());
        AppState {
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
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn save_settings(&self, s: Settings) -> Result<(), String> {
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
