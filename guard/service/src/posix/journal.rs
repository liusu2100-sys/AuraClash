//! 恢复记录：只有系统权限能读写，原子替换并落盘。

use super::STATE_DIR;
use aura_guard::platform::{Journal, Loaded, Outcome};
use aura_guard::protocol::{Code, Failure};

fn fail(code: Code, detail: impl Into<String>) -> Failure {
    Failure::with(code, detail)
}
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const MAX: u64 = 1024 * 1024;

fn path() -> PathBuf {
    Path::new(STATE_DIR).join("journal.json")
}

/// 有恢复记录（隔离开着，或者没正常结束）
pub fn exists() -> bool {
    fs::symlink_metadata(path()).is_ok()
}

/// 目录必须归 root、别人不能写，不然记录可能被换掉
pub fn private_dir(dir: &str, mode: u32) -> Result<(), String> {
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => fs::DirBuilder::new().recursive(true).mode(mode).create(dir).map_err(|_| format!("建不了 {dir}"))?,
        Err(_) => return Err(format!("读不了 {dir}")),
        Ok(m) if !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0 => return Err(format!("{dir} 的归属或权限不对")),
        Ok(_) => {}
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(mode)).map_err(|_| format!("设置 {dir} 的权限失败"))
}

fn sync_dir() -> std::io::Result<()> {
    File::open(STATE_DIR)?.sync_all()
}

pub fn load() -> Outcome<Loaded> {
    let meta = match fs::symlink_metadata(path()) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Loaded::None),
        Err(_) => return Ok(Loaded::Corrupt),
        Ok(m) => m,
    };
    if !meta.is_file() || meta.uid() != 0 || meta.mode() & 0o077 != 0 || meta.len() > MAX {
        return Ok(Loaded::Corrupt);
    }
    let mut text = vec![];
    let read = File::open(path()).and_then(|f| f.take(MAX).read_to_end(&mut text));
    Ok(match read.ok().and_then(|_| serde_json::from_slice::<Journal>(&text).ok()) {
        Some(j) => Loaded::Journal(Box::new(j)),
        None => Loaded::Corrupt,
    })
}

pub fn save(journal: &Journal) -> Outcome<()> {
    private_dir(STATE_DIR, 0o700).map_err(|e| fail(Code::JournalFailed, e))?;
    let tmp = Path::new(STATE_DIR).join(".journal.tmp");
    let result = (|| -> std::io::Result<()> {
        let _ = fs::remove_file(&tmp);
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        file.write_all(&serde_json::to_vec(journal).map_err(std::io::Error::other)?)?;
        file.sync_all()?;
        fs::rename(&tmp, path())?;
        sync_dir()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|_| fail(Code::JournalFailed, "写不进去"))
}

pub fn erase() -> Outcome<()> {
    match fs::remove_file(path()) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(fail(Code::JournalFailed, "删不掉")),
        _ => {}
    }
    sync_dir().or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) }).map_err(|_| fail(Code::JournalFailed, "没能落盘"))
}

pub fn archive_corrupt() -> Outcome<()> {
    if !exists() {
        return Ok(());
    }
    let to = Path::new(STATE_DIR).join("journal.corrupt");
    fs::rename(path(), to).and_then(|()| sync_dir()).map_err(|_| fail(Code::JournalFailed, "挪不走"))
}
