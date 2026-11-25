//! 恢复记录：放在只有系统和管理员能进的目录，原子替换并落盘。

use super::{fail, security, wide};
use aura_guard::platform::{Journal, Loaded, Outcome};
use aura_guard::protocol::Code;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};

const MAX: u64 = 1024 * 1024;

fn path() -> PathBuf {
    security::data_dir().join("journal.json")
}

pub fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let r = unsafe { MoveFileExW(wide(&from.to_string_lossy()).as_ptr(), wide(&to.to_string_lossy()).as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) };
    if r == 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

pub fn write(to: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = to.with_extension("tmp");
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).open(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        security::own(&tmp).map_err(std::io::Error::other)?;
        replace(&tmp, to)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn load() -> Outcome<Loaded> {
    let meta = match fs::symlink_metadata(path()) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Loaded::None),
        Err(_) => return Ok(Loaded::Corrupt),
        Ok(m) => m,
    };
    if !meta.is_file() || meta.len() > MAX || !security::owned_by_system(&path()) || !security::owned_by_system(&security::data_dir()) {
        return Ok(Loaded::Corrupt);
    }
    Ok(match fs::read(path()).ok().and_then(|b| serde_json::from_slice::<Journal>(&b).ok()) {
        Some(j) => Loaded::Journal(Box::new(j)),
        None => Loaded::Corrupt,
    })
}

pub fn save(journal: &Journal) -> Outcome<()> {
    security::private_dir(&security::data_dir()).map_err(|e| fail(Code::JournalFailed, e))?;
    let text = serde_json::to_vec(journal).map_err(|_| fail(Code::JournalFailed, "编码失败"))?;
    write(&path(), &text).map_err(|_| fail(Code::JournalFailed, "写不进去"))
}

pub fn erase() -> Outcome<()> {
    match fs::remove_file(path()) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(fail(Code::JournalFailed, "删不掉")),
        _ => Ok(()),
    }
}

pub fn archive_corrupt() -> Outcome<()> {
    if fs::symlink_metadata(path()).is_err() {
        return Ok(());
    }
    replace(&path(), &security::data_dir().join("journal.corrupt")).map_err(|_| fail(Code::JournalFailed, "挪不走"))
}
