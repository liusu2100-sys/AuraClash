//! 安全描述符、用户身份、文件归属。

use super::{from_wide, wide};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, ERROR_SUCCESS, HANDLE};
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT};
use windows_sys::Win32::Security::{
    CheckTokenMembership, CreateWellKnownSid, GetTokenInformation, TokenUser, WinBuiltinAdministratorsSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, SECURITY_MAX_SID_SIZE, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// 只有系统和管理员能进
const PRIVATE: &str = "O:BAG:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

pub struct Descriptor {
    sd: PSECURITY_DESCRIPTOR,
    len: u32,
}

impl Descriptor {
    pub fn parse(sddl: &str) -> Option<Self> {
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let mut len = 0;
        let r = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(sddl).as_ptr(), SDDL_REVISION_1, &mut sd, &mut len) };
        (r != 0).then_some(Descriptor { sd, len })
    }
    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.sd, bInheritHandle: 0 }
    }
    pub fn bytes(&self) -> Vec<u8> {
        unsafe { std::slice::from_raw_parts(self.sd.cast::<u8>(), self.len as usize) }.to_vec()
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        unsafe { LocalFree(self.sd) };
    }
}

fn sid_text(sid: PSID) -> Option<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return None;
    }
    let out = unsafe { from_wide(text) };
    unsafe { LocalFree(text.cast()) };
    Some(out)
}

/// 令牌属于哪个用户
pub fn token_user(token: HANDLE) -> Option<String> {
    let mut len = 0;
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len) };
    // 按指针对齐
    let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
    if unsafe { GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) } == 0 {
        return None;
    }
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    sid_text(user.User.Sid)
}

/// 令牌里管理员组是启用的（已提权）
pub fn is_admin(token: HANDLE) -> bool {
    let mut sid = [0u8; SECURITY_MAX_SID_SIZE as usize];
    let mut len = sid.len() as u32;
    let mut member = 0;
    unsafe { CreateWellKnownSid(WinBuiltinAdministratorsSid, std::ptr::null_mut(), sid.as_mut_ptr().cast(), &mut len) != 0 && CheckTokenMembership(token, sid.as_mut_ptr().cast(), &mut member) != 0 && member != 0 }
}

/// 当前进程的用户和是不是已提权
pub fn current() -> Option<(String, bool)> {
    let mut token: HANDLE = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let user = token_user(token);
    unsafe { CloseHandle(token) };
    // 空令牌表示当前线程
    user.map(|u| (u, is_admin(std::ptr::null_mut())))
}

/// 文件或目录的归属者是系统、管理员或者系统安装程序
pub fn owned_by_system(path: &Path) -> bool {
    let mut owner: PSID = std::ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let name = wide(&path.to_string_lossy());
    let r = unsafe { GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, &mut owner, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), &mut sd) };
    if r != ERROR_SUCCESS {
        return false;
    }
    let sid = sid_text(owner).unwrap_or_default();
    unsafe { LocalFree(sd) };
    // LocalSystem、Administrators、TrustedInstaller
    sid == "S-1-5-18" || sid == "S-1-5-32-544" || sid.starts_with("S-1-5-80-956008885-")
}

/// 归属改成管理员组。有的系统上管理员建的文件归个人，之后会被当成不可信
pub fn own(path: &Path) -> Result<(), String> {
    let mut sid = [0u8; SECURITY_MAX_SID_SIZE as usize];
    let mut len = sid.len() as u32;
    let name = wide(&path.to_string_lossy());
    let r = unsafe {
        if CreateWellKnownSid(WinBuiltinAdministratorsSid, std::ptr::null_mut(), sid.as_mut_ptr().cast(), &mut len) == 0 {
            return Err("安全标识无效".into());
        }
        SetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, sid.as_mut_ptr().cast(), std::ptr::null_mut(), std::ptr::null(), std::ptr::null())
    };
    if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("改不了 {} 的归属（{r}）", path.display())) }
}

pub fn program_dir() -> PathBuf {
    let base = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| r"C:\Program Files".into());
    base.join("AuraClash Isolation")
}

/// 服务自己的数据：恢复记录、授权名单、运行目录
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| r"C:\ProgramData".into());
    base.join("AuraClash Isolation")
}

/// 建只有系统和管理员能进的目录。已经在的要核对归属，防止被普通用户先占着
pub fn private_dir(path: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_ok() {
        let meta = std::fs::symlink_metadata(path).map_err(|_| "读不了目录")?;
        if !meta.is_dir() || meta.file_type().is_symlink() || !owned_by_system(path) {
            return Err(format!("{} 的归属不对", path.display()));
        }
        return Ok(());
    }
    let sd = Descriptor::parse(PRIVATE).ok_or("安全描述符无效")?;
    let attributes = sd.attributes();
    if unsafe { CreateDirectoryW(wide(&path.to_string_lossy()).as_ptr(), &attributes) } == 0 {
        return Err(format!("建不了 {}", path.display()));
    }
    Ok(())
}
