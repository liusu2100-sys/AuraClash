//! 账号令牌的本机保存。令牌不进 settings.json 和 profiles.json，所以不会进入备份。
//!
//! macOS 用钥匙串，Windows 用凭据管理器。Linux 和安卓暂时存在数据目录下权限为 600 的文件里：
//! Linux 不一定有密钥服务；安卓的数据目录有系统沙盒保护，换成 Keystore 要写 Kotlin 插件，
//! 留到安卓版接入虚拟网卡时一起做。

use std::fs;
use std::path::Path;

const TOKEN_FILE: &str = "account.token";

pub fn load_resources(root: &Path, key: &str) -> Result<Option<String>, String> {
    if use_file_store() {
        load_file(&resource_dir(root, key))
    } else {
        native::load(&format!("{key}|resources"))
    }
}

pub fn save_resources(root: &Path, key: &str, value: &str) -> Result<(), String> {
    if use_file_store() {
        let dir = resource_dir(root, key);
        fs::create_dir_all(&dir).map_err(|e| format!("保存设备凭据失败：{e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
        }
        save_file(&dir, value)
    } else {
        native::save(&format!("{key}|resources"), value)
    }
}

fn resource_dir(root: &Path, key: &str) -> std::path::PathBuf {
    use sha2::{Digest, Sha256};
    let digest: String = Sha256::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    root.join(format!("managed-{digest}"))
}

/// 调试构建可以设置 AURA_TOKEN_STORE=file，隔离测试时不碰真实钥匙串。
fn use_file_store() -> bool {
    !cfg!(any(target_os = "macos", windows)) || (cfg!(debug_assertions) && std::env::var("AURA_TOKEN_STORE").as_deref() == Ok("file"))
}

pub fn load(root: &Path, key: &str) -> Result<Option<String>, String> {
    if use_file_store() {
        return load_file(root);
    }
    native::load(key)
}

pub fn save(root: &Path, key: &str, token: &str) -> Result<(), String> {
    if use_file_store() {
        return save_file(root, token);
    }
    native::save(key, token)
}

pub fn delete(root: &Path, key: &str) -> Result<(), String> {
    if use_file_store() {
        return delete_file(root);
    }
    native::delete(key)
}

fn load_file(root: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(root.join(TOKEN_FILE)) {
        Ok(s) => Ok(Some(s.trim().to_string()).filter(|s| !s.is_empty())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("读取登录状态失败：{e}")),
    }
}

fn save_file(root: &Path, token: &str) -> Result<(), String> {
    use std::io::Write;
    let path = root.join(TOKEN_FILE);
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|e| format!("保存登录状态失败：{e}"))?;
    // 文件之前就存在时，打开时的 mode 不生效
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(|e| format!("保存登录状态失败：{e}"))?;
    }
    file.write_all(token.as_bytes()).map_err(|e| format!("保存登录状态失败：{e}"))
}

fn delete_file(root: &Path) -> Result<(), String> {
    match fs::remove_file(root.join(TOKEN_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("清除登录状态失败：{e}")),
    }
}

#[cfg(any(target_os = "macos", windows))]
mod native {
    const SERVICE: &str = "AuraClash Account";

    fn entry(key: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, key).map_err(|e| format!("系统钥匙串不可用：{e}"))
    }

    pub fn load(key: &str) -> Result<Option<String>, String> {
        match entry(key)?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("读取登录状态失败：{e}")),
        }
    }

    pub fn save(key: &str, token: &str) -> Result<(), String> {
        entry(key)?.set_password(token).map_err(|e| format!("保存登录状态失败：{e}"))
    }

    pub fn delete(key: &str) -> Result<(), String> {
        match entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("清除登录状态失败：{e}")),
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod native {
    pub fn load(_: &str) -> Result<Option<String>, String> {
        Err("当前系统没有钥匙串".into())
    }
    pub fn save(_: &str, _: &str) -> Result<(), String> {
        Err("当前系统没有钥匙串".into())
    }
    pub fn delete(_: &str) -> Result<(), String> {
        Err("当前系统没有钥匙串".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 会写入系统钥匙串（用完即删），默认不跑：cargo test keychain_roundtrip -- --ignored
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore]
    fn keychain_roundtrip() {
        let key = format!("test|{}", uuid::Uuid::new_v4().simple());
        assert_eq!(native::load(&key).unwrap(), None);
        native::save(&key, "nbc_keychain_test").unwrap();
        assert_eq!(native::load(&key).unwrap().as_deref(), Some("nbc_keychain_test"));
        native::save(&key, "nbc_keychain_test_2").unwrap();
        assert_eq!(native::load(&key).unwrap().as_deref(), Some("nbc_keychain_test_2"));
        native::delete(&key).unwrap();
        assert_eq!(native::load(&key).unwrap(), None);
        native::delete(&key).unwrap();
    }

    #[test]
    fn file_store_roundtrip_is_private() {
        let dir = std::env::temp_dir().join(format!("aura-token-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(load_file(&dir).unwrap(), None);
        delete_file(&dir).unwrap();

        save_file(&dir, "nbc_first_longer_value").unwrap();
        save_file(&dir, "nbc_second").unwrap();
        assert_eq!(load_file(&dir).unwrap().as_deref(), Some("nbc_second"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(dir.join(TOKEN_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }

        delete_file(&dir).unwrap();
        assert_eq!(load_file(&dir).unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
