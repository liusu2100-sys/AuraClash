//! 代码签名：读程序文件的签名摘要（cdhash），核对套接字对面的进程就是那个程序。
//!
//! 不要求 Developer ID 证书，临时签名（ad-hoc）也有 cdhash。程序改动一个字节摘要就变，换掉文件冒充不了。
//! 另外要求开启 hardened runtime：没开的程序可以被同一用户用注入动态库的方式启动，借它的身份来操作。

use std::ffi::c_void;

type CFTypeRef = *const c_void;
type OSStatus = i32;

const UTF8: u32 = 0x0800_0100;
const SINT64: isize = 4;
const CHECK_ALL_ARCHITECTURES: u32 = 1 << 0;
const SIGNING_INFORMATION: u32 = 1 << 1;
const DYNAMIC_INFORMATION: u32 = 1 << 3;
const STRICT_VALIDATE: u32 = 1 << 4;

/// 签名里的标记（cs_blobs.h）
const CS_VALID: i64 = 0x1;
const CS_RUNTIME: i64 = 0x10000;
const CS_DEBUGGED: i64 = 0x1000_0000;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDataCreate(alloc: CFTypeRef, bytes: *const u8, len: isize) -> CFTypeRef;
    fn CFDataGetLength(data: CFTypeRef) -> isize;
    fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
    fn CFDictionaryCreate(alloc: CFTypeRef, keys: *const CFTypeRef, values: *const CFTypeRef, count: isize, key_callbacks: *const c_void, value_callbacks: *const c_void) -> CFTypeRef;
    fn CFDictionaryGetValue(dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
    fn CFStringCreateWithBytes(alloc: CFTypeRef, bytes: *const u8, len: isize, encoding: u32, external: u8) -> CFTypeRef;
    fn CFNumberGetValue(number: CFTypeRef, kind: isize, out: *mut c_void) -> u8;
    fn CFURLCreateFromFileSystemRepresentation(alloc: CFTypeRef, buf: *const u8, len: isize, directory: u8) -> CFTypeRef;
    fn CFRelease(value: CFTypeRef);
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
}

#[link(name = "Security", kind = "framework")]
extern "C" {
    fn SecCodeCopyGuestWithAttributes(host: CFTypeRef, attributes: CFTypeRef, flags: u32, guest: *mut CFTypeRef) -> OSStatus;
    fn SecCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> OSStatus;
    fn SecStaticCodeCreateWithPath(path: CFTypeRef, flags: u32, code: *mut CFTypeRef) -> OSStatus;
    fn SecStaticCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> OSStatus;
    fn SecCodeCopySigningInformation(code: CFTypeRef, flags: u32, info: *mut CFTypeRef) -> OSStatus;
    fn SecRequirementCreateWithString(text: CFTypeRef, flags: u32, requirement: *mut CFTypeRef) -> OSStatus;
    static kSecGuestAttributeAudit: CFTypeRef;
    static kSecCodeInfoUnique: CFTypeRef;
    static kSecCodeInfoStatus: CFTypeRef;
    static kSecCodeInfoFlags: CFTypeRef;
}

/// 用完自动释放
struct Cf(CFTypeRef);

impl Drop for Cf {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

impl Cf {
    fn new(value: CFTypeRef) -> Option<Cf> {
        (!value.is_null()).then_some(Cf(value))
    }
}

fn string(text: &str) -> Option<Cf> {
    Cf::new(unsafe { CFStringCreateWithBytes(std::ptr::null(), text.as_ptr(), text.len() as isize, UTF8, 0) })
}

fn number(dict: &Cf, key: CFTypeRef) -> Option<i64> {
    let value = unsafe { CFDictionaryGetValue(dict.0, key) };
    if value.is_null() {
        return None;
    }
    let mut out: i64 = 0;
    (unsafe { CFNumberGetValue(value, SINT64, (&mut out as *mut i64).cast()) } != 0).then_some(out)
}

fn hex(dict: &Cf, key: CFTypeRef) -> Option<String> {
    let value = unsafe { CFDictionaryGetValue(dict.0, key) };
    if value.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(CFDataGetBytePtr(value), CFDataGetLength(value) as usize) };
    (!bytes.is_empty()).then(|| bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// 签名摘要只能是十六进制，免得拼进要求文本时被改写
pub fn valid_cdhash(text: &str) -> bool {
    (40..=64).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    pub cdhash: String,
    pub runtime: bool,
}

/// 程序文件的签名。签名无效或没有签名时返回 None
pub fn of_file(path: &std::path::Path) -> Option<Signature> {
    use std::os::unix::ffi::OsStrExt;
    let raw = path.as_os_str().as_bytes();
    let url = Cf::new(unsafe { CFURLCreateFromFileSystemRepresentation(std::ptr::null(), raw.as_ptr(), raw.len() as isize, 0) })?;
    let mut code: CFTypeRef = std::ptr::null();
    if unsafe { SecStaticCodeCreateWithPath(url.0, 0, &mut code) } != 0 {
        return None;
    }
    let code = Cf::new(code)?;
    if unsafe { SecStaticCodeCheckValidity(code.0, STRICT_VALIDATE | CHECK_ALL_ARCHITECTURES, std::ptr::null()) } != 0 {
        return None;
    }
    let mut info: CFTypeRef = std::ptr::null();
    if unsafe { SecCodeCopySigningInformation(code.0, SIGNING_INFORMATION, &mut info) } != 0 {
        return None;
    }
    let info = Cf::new(info)?;
    let cdhash = hex(&info, unsafe { kSecCodeInfoUnique })?;
    let runtime = number(&info, unsafe { kSecCodeInfoFlags }).is_some_and(|f| f & CS_RUNTIME != 0);
    Some(Signature { cdhash, runtime })
}

/// 套接字对面的进程（由内核给的审计令牌认）签名有效、开了 hardened runtime、没被调试，摘要是名单里的一个
pub fn peer_matches(audit_token: &[u8; 32], allowed: &[String]) -> bool {
    let attributes = (|| {
        let data = Cf::new(unsafe { CFDataCreate(std::ptr::null(), audit_token.as_ptr(), audit_token.len() as isize) })?;
        let keys = [unsafe { kSecGuestAttributeAudit }];
        let values = [data.0];
        let dict = unsafe {
            CFDictionaryCreate(std::ptr::null(), keys.as_ptr(), values.as_ptr(), 1, (&kCFTypeDictionaryKeyCallBacks as *const u8).cast(), (&kCFTypeDictionaryValueCallBacks as *const u8).cast())
        };
        Cf::new(dict)
    })();
    let Some(attributes) = attributes else { return false };
    let mut code: CFTypeRef = std::ptr::null();
    if unsafe { SecCodeCopyGuestWithAttributes(std::ptr::null(), attributes.0, 0, &mut code) } != 0 {
        return false;
    }
    let Some(code) = Cf::new(code) else { return false };
    let mut info: CFTypeRef = std::ptr::null();
    if unsafe { SecCodeCopySigningInformation(code.0, DYNAMIC_INFORMATION, &mut info) } != 0 {
        return false;
    }
    let Some(info) = Cf::new(info) else { return false };
    let status = number(&info, unsafe { kSecCodeInfoStatus }).unwrap_or(0);
    if status & CS_VALID == 0 || status & CS_RUNTIME == 0 || status & CS_DEBUGGED != 0 {
        return false;
    }
    allowed.iter().filter(|h| valid_cdhash(h)).any(|h| {
        let Some(text) = string(&format!("cdhash H\"{h}\"")) else { return false };
        let mut requirement: CFTypeRef = std::ptr::null();
        if unsafe { SecRequirementCreateWithString(text.0, 0, &mut requirement) } != 0 {
            return false;
        }
        let Some(requirement) = Cf::new(requirement) else { return false };
        unsafe { SecCodeCheckValidity(code.0, STRICT_VALIDATE, requirement.0) == 0 }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdhash_text_is_strict() {
        assert!(valid_cdhash(&"ab".repeat(20)));
        assert!(!valid_cdhash(&"AB".repeat(20)), "统一小写");
        assert!(!valid_cdhash("ab\" or anchor apple"));
        assert!(!valid_cdhash(""));
    }

    /// 系统自带的程序都有签名
    #[test]
    fn reads_the_signature_of_a_system_program() {
        let sig = of_file(std::path::Path::new("/bin/ls")).expect("系统程序有签名");
        assert!(valid_cdhash(&sig.cdhash), "{sig:?}");
        assert!(of_file(std::path::Path::new("/etc/hosts")).is_none(), "不是程序");
    }

    /// 测试程序自己是链接器签的临时签名，没开 hardened runtime，不能通过
    #[test]
    fn a_process_without_hardened_runtime_is_refused() {
        let me = std::env::current_exe().unwrap();
        let Some(sig) = of_file(&me) else { return };
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let token = super::super::auth::audit_token(&a).expect("拿得到对面的审计令牌");
        drop(b);
        assert!(!sig.runtime);
        assert!(!peer_matches(&token, &[sig.cdhash]));
    }
}
