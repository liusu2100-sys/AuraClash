//! 过滤平台（WFP）：打开、增删、读回过滤器。换规则在一个事务里完成。

use super::security::Descriptor;
use super::{from_wide, wide};
use crate::wfp::{Cond, Filter, Layer, Life};
use std::collections::BTreeMap;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{FWP_E_ALREADY_EXISTS, FWP_E_FILTER_NOT_FOUND, FWP_E_PROVIDER_NOT_FOUND, FWP_E_SUBLAYER_NOT_FOUND, HANDLE};
use windows_sys::Win32::NetworkManagement::WindowsFilteringPlatform::*;
use windows_sys::Win32::System::Rpc::RPC_C_AUTHN_WINNT;

const PROVIDER: GUID = GUID::from_u128(0x6f0c_3f52_8d1e_4c1b_9a57_1d2f_5b7a_c001);
const SUBLAYER: GUID = GUID::from_u128(0x6f0c_3f52_8d1e_4c1b_9a57_1d2f_5b7a_c002);

type Win<T> = Result<T, u32>;

fn check(code: u32, ignore: &[i32]) -> Win<()> {
    if code == 0 || ignore.contains(&(code as i32)) { Ok(()) } else { Err(code) }
}

/// WFP 的错误常量在库里是有符号数
fn is(code: u32, want: i32) -> bool {
    code as i32 == want
}

pub struct Engine(HANDLE);

// 句柄可以跨线程用，访问由引擎的锁串起来
unsafe impl Send for Engine {}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { FwpmEngineClose0(self.0) };
    }
}

fn layer(l: Layer) -> GUID {
    match l {
        Layer::ConnectV4 => FWPM_LAYER_ALE_AUTH_CONNECT_V4,
        Layer::ConnectV6 => FWPM_LAYER_ALE_AUTH_CONNECT_V6,
        Layer::AcceptV4 => FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V4,
        Layer::AcceptV6 => FWPM_LAYER_ALE_AUTH_RECV_ACCEPT_V6,
        Layer::ForwardV4 => FWPM_LAYER_IPFORWARD_V4,
        Layer::ForwardV6 => FWPM_LAYER_IPFORWARD_V6,
    }
}

fn guid(key: [u8; 16]) -> GUID {
    GUID::from_u128(u128::from_be_bytes(key))
}

fn key_of(g: &GUID) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&g.data1.to_be_bytes());
    out[4..6].copy_from_slice(&g.data2.to_be_bytes());
    out[6..8].copy_from_slice(&g.data3.to_be_bytes());
    out[8..].copy_from_slice(&g.data4);
    out
}

fn flags(f: &Filter) -> u32 {
    let life = match f.life {
        Life::Persistent => FWPM_FILTER_FLAG_PERSISTENT,
        Life::Boot => FWPM_FILTER_FLAG_BOOTTIME,
        Life::Volatile => 0,
    };
    // 阻断是最终结论，别的子层放行也盖不过
    let hard = if f.permit { 0 } else { FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT };
    life | hard
}

/// 读回来的过滤器里用来核对的部分
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub permit: bool,
    pub flags: u32,
    pub conditions: u32,
    pub weight: u8,
    pub layer: [u8; 16],
}

pub fn expected(f: &Filter) -> Seen {
    Seen { permit: f.permit, flags: flags(f), conditions: conditions(f), weight: f.weight, layer: key_of(&layer(f.layer)) }
}

fn conditions(f: &Filter) -> u32 {
    f.conds.len() as u32
}

/// 条件里要用指针带的值，装的时候要一直活着。装箱是为了列表变长时地址不变
#[allow(clippy::vec_box)]
#[derive(Default)]
struct Keep {
    blobs: Vec<Box<FWP_BYTE_BLOB>>,
    bytes: Vec<Vec<u8>>,
    nets: Vec<Box<FWP_V4_ADDR_AND_MASK>>,
    nets6: Vec<Box<FWP_V6_ADDR_AND_MASK>>,
    longs: Vec<Box<u64>>,
}

impl Keep {
    fn blob(&mut self, bytes: Vec<u8>) -> *mut FWP_BYTE_BLOB {
        self.bytes.push(bytes);
        let data = self.bytes.last_mut().expect("刚放进去");
        self.blobs.push(Box::new(FWP_BYTE_BLOB { size: data.len() as u32, data: data.as_mut_ptr() }));
        &mut **self.blobs.last_mut().expect("刚放进去")
    }
}

fn condition(c: &Cond, keep: &mut Keep) -> Option<FWPM_FILTER_CONDITION0> {
    let mut out: FWPM_FILTER_CONDITION0 = unsafe { std::mem::zeroed() };
    out.matchType = FWP_MATCH_EQUAL;
    let v = &mut out.conditionValue;
    match c {
        Cond::Loopback => {
            out.fieldKey = FWPM_CONDITION_FLAGS;
            out.matchType = FWP_MATCH_FLAGS_ALL_SET;
            v.r#type = FWP_UINT32;
            v.Anonymous.uint32 = FWP_CONDITION_FLAG_IS_LOOPBACK;
        }
        Cond::App(id) => {
            out.fieldKey = FWPM_CONDITION_ALE_APP_ID;
            v.r#type = FWP_BYTE_BLOB_TYPE;
            v.Anonymous.byteBlob = keep.blob(id.clone());
        }
        Cond::LocalSystem => {
            // 给 LocalSystem 的“匹配”权限就是“以它的身份运行”
            let sd = Descriptor::parse("O:SYG:SYD:(A;;CC;;;SY)")?;
            out.fieldKey = FWPM_CONDITION_ALE_USER_ID;
            v.r#type = FWP_SECURITY_DESCRIPTOR_TYPE;
            v.Anonymous.sd = keep.blob(sd.bytes());
        }
        Cond::Protocol(p) => {
            out.fieldKey = FWPM_CONDITION_IP_PROTOCOL;
            v.r#type = FWP_UINT8;
            v.Anonymous.uint8 = *p;
        }
        Cond::RemoteIp(ip) => {
            out.fieldKey = FWPM_CONDITION_IP_REMOTE_ADDRESS;
            v.r#type = FWP_UINT32;
            v.Anonymous.uint32 = u32::from(*ip);
        }
        Cond::RemoteNet(ip, bits) => {
            out.fieldKey = FWPM_CONDITION_IP_REMOTE_ADDRESS;
            v.r#type = FWP_V4_ADDR_MASK;
            keep.nets.push(Box::new(FWP_V4_ADDR_AND_MASK { addr: u32::from(*ip), mask: u32::MAX.checked_shl(32 - u32::from(*bits)).unwrap_or(0) }));
            v.Anonymous.v4AddrMask = &mut **keep.nets.last_mut()?;
        }
        Cond::RemoteNet6(ip, bits) => {
            out.fieldKey = FWPM_CONDITION_IP_REMOTE_ADDRESS;
            v.r#type = FWP_V6_ADDR_MASK;
            let mut addr = [0u8; 16];
            for (i, part) in ip.iter().enumerate() {
                addr[i * 2..i * 2 + 2].copy_from_slice(&part.to_be_bytes());
            }
            keep.nets6.push(Box::new(FWP_V6_ADDR_AND_MASK { addr, prefixLength: *bits }));
            v.Anonymous.v6AddrMask = &mut **keep.nets6.last_mut()?;
        }
        Cond::RemotePort(p) => {
            out.fieldKey = FWPM_CONDITION_IP_REMOTE_PORT;
            v.r#type = FWP_UINT16;
            v.Anonymous.uint16 = *p;
        }
        Cond::LocalPort(p) => {
            out.fieldKey = FWPM_CONDITION_IP_LOCAL_PORT;
            v.r#type = FWP_UINT16;
            v.Anonymous.uint16 = *p;
        }
        Cond::IcmpType(t) => {
            // ICMP 的类型放在本地端口的位置
            out.fieldKey = FWPM_CONDITION_IP_LOCAL_PORT;
            v.r#type = FWP_UINT16;
            v.Anonymous.uint16 = *t;
        }
        Cond::Interface(luid) => {
            out.fieldKey = FWPM_CONDITION_IP_LOCAL_INTERFACE;
            v.r#type = FWP_UINT64;
            keep.longs.push(Box::new(*luid));
            v.Anonymous.uint64 = &mut **keep.longs.last_mut()?;
        }
    }
    Some(out)
}

impl Engine {
    pub fn open() -> Win<Engine> {
        let mut handle: HANDLE = null_mut();
        check(unsafe { FwpmEngineOpen0(null(), RPC_C_AUTHN_WINNT, null(), null(), &mut handle) }, &[])?;
        Ok(Engine(handle))
    }

    fn transaction(&self, work: impl FnOnce() -> Win<()>) -> Win<()> {
        check(unsafe { FwpmTransactionBegin0(self.0, 0) }, &[])?;
        match work() {
            Ok(()) => check(unsafe { FwpmTransactionCommit0(self.0) }, &[]),
            Err(e) => {
                unsafe { FwpmTransactionAbort0(self.0) };
                Err(e)
            }
        }
    }

    fn setup(&self) -> Win<()> {
        let mut name = wide("AuraClash 严格隔离");
        let mut provider: FWPM_PROVIDER0 = unsafe { std::mem::zeroed() };
        provider.providerKey = PROVIDER;
        provider.displayData.name = name.as_mut_ptr();
        provider.flags = FWPM_PROVIDER_FLAG_PERSISTENT;
        check(unsafe { FwpmProviderAdd0(self.0, &provider, null_mut()) }, &[FWP_E_ALREADY_EXISTS])?;
        let mut key = PROVIDER;
        let mut sub: FWPM_SUBLAYER0 = unsafe { std::mem::zeroed() };
        sub.subLayerKey = SUBLAYER;
        sub.displayData.name = name.as_mut_ptr();
        sub.flags = FWPM_SUBLAYER_FLAG_PERSISTENT;
        sub.providerKey = &mut key;
        sub.weight = u16::MAX;
        check(unsafe { FwpmSubLayerAdd0(self.0, &sub, null_mut()) }, &[FWP_E_ALREADY_EXISTS])
    }

    fn add(&self, f: &Filter) -> Win<()> {
        let mut keep = Keep::default();
        let mut list = vec![];
        for c in &f.conds {
            list.push(condition(c, &mut keep).ok_or(u32::MAX)?);
        }
        let mut name = wide(f.name);
        let mut provider = PROVIDER;
        let mut out: FWPM_FILTER0 = unsafe { std::mem::zeroed() };
        out.filterKey = guid(crate::wfp::key(f));
        out.displayData.name = name.as_mut_ptr();
        out.flags = flags(f);
        out.providerKey = &mut provider;
        out.layerKey = layer(f.layer);
        out.subLayerKey = SUBLAYER;
        out.weight.r#type = FWP_UINT8;
        out.weight.Anonymous.uint8 = f.weight;
        out.numFilterConditions = list.len() as u32;
        out.filterCondition = list.as_mut_ptr();
        out.action.r#type = if f.permit { FWP_ACTION_PERMIT } else { FWP_ACTION_BLOCK };
        check(unsafe { FwpmFilterAdd0(self.0, &out, null_mut(), null_mut()) }, &[FWP_E_ALREADY_EXISTS])
    }

    fn delete(&self, key: [u8; 16]) -> Win<()> {
        check(unsafe { FwpmFilterDeleteByKey0(self.0, &guid(key)) }, &[FWP_E_FILTER_NOT_FOUND])
    }

    /// 换成这一整套。已经在的不动，多余的删掉
    pub fn apply(&self, want: &[Filter]) -> Win<()> {
        let have = self.list()?;
        let keys: BTreeMap<[u8; 16], &Filter> = want.iter().map(|f| (crate::wfp::key(f), f)).collect();
        self.transaction(|| {
            self.setup()?;
            for (key, f) in &keys {
                match have.get(key) {
                    Some(seen) if *seen == expected(f) => {}
                    // 编号一样内容不一样，被人动过：删了重加
                    Some(_) => {
                        self.delete(*key)?;
                        self.add(f)?;
                    }
                    None => self.add(f)?,
                }
            }
            for key in have.keys().filter(|k| !keys.contains_key(*k)) {
                self.delete(*key)?;
            }
            Ok(())
        })
    }

    /// 完全一致才返回真：一条不多、一条不少、内容没被动过，子层也在
    pub fn matches(&self, want: &[Filter]) -> Win<bool> {
        let have = self.list()?;
        let keys: BTreeMap<[u8; 16], Seen> = want.iter().map(|f| (crate::wfp::key(f), expected(f))).collect();
        Ok(have == keys && self.sublayer_weight()? == Some(u16::MAX))
    }

    fn sublayer_weight(&self) -> Win<Option<u16>> {
        let mut sub: *mut FWPM_SUBLAYER0 = null_mut();
        let r = unsafe { FwpmSubLayerGetByKey0(self.0, &SUBLAYER, &mut sub) };
        if is(r, FWP_E_SUBLAYER_NOT_FOUND) {
            return Ok(None);
        }
        check(r, &[])?;
        let weight = unsafe { (*sub).weight };
        unsafe { FwpmFreeMemory0((&mut sub as *mut *mut FWPM_SUBLAYER0).cast()) };
        Ok(Some(weight))
    }

    /// 我们子层里现有的过滤器
    pub fn list(&self) -> Win<BTreeMap<[u8; 16], Seen>> {
        let mut out = BTreeMap::new();
        for l in [Layer::ConnectV4, Layer::ConnectV6, Layer::AcceptV4, Layer::AcceptV6, Layer::ForwardV4, Layer::ForwardV6] {
            self.each(Some(layer(l)), |f| {
                if key_of(&f.subLayerKey) == key_of(&SUBLAYER) {
                    let weight = if f.weight.r#type == FWP_UINT8 { unsafe { f.weight.Anonymous.uint8 } } else { u8::MAX };
                    // 只看我们会设的标记，系统会自己加别的（例如“已索引”）
                    let known = FWPM_FILTER_FLAG_PERSISTENT | FWPM_FILTER_FLAG_BOOTTIME | FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT | FWPM_FILTER_FLAG_DISABLED;
                    out.insert(
                        key_of(&f.filterKey),
                        Seen { permit: f.action.r#type == FWP_ACTION_PERMIT, flags: f.flags & known, conditions: f.numFilterConditions, weight, layer: key_of(&f.layerKey) },
                    );
                }
            })?;
        }
        Ok(out)
    }

    fn each(&self, layer_key: Option<GUID>, mut visit: impl FnMut(&FWPM_FILTER0)) -> Win<()> {
        let mut template: FWPM_FILTER_ENUM_TEMPLATE0 = unsafe { std::mem::zeroed() };
        template.enumType = FWP_FILTER_ENUM_OVERLAPPING;
        template.flags = FWP_FILTER_ENUM_FLAG_INCLUDE_BOOTTIME | FWP_FILTER_ENUM_FLAG_INCLUDE_DISABLED;
        template.actionMask = u32::MAX;
        if let Some(k) = layer_key {
            template.layerKey = k;
        }
        let mut handle: HANDLE = null_mut();
        check(unsafe { FwpmFilterCreateEnumHandle0(self.0, &template, &mut handle) }, &[])?;
        let result = loop {
            let mut entries: *mut *mut FWPM_FILTER0 = null_mut();
            let mut count = 0;
            let r = unsafe { FwpmFilterEnum0(self.0, handle, 256, &mut entries, &mut count) };
            if r != 0 {
                break Err(r);
            }
            for i in 0..count as usize {
                visit(unsafe { &**entries.add(i) });
            }
            unsafe { FwpmFreeMemory0((&mut entries as *mut *mut *mut FWPM_FILTER0).cast()) };
            if count < 256 {
                break Ok(());
            }
        };
        unsafe { FwpmFilterDestroyEnumHandle0(self.0, handle) };
        result
    }

    /// 别的程序在同样高的子层里“硬放行”所有流量的过滤器，会盖过我们的阻断。返回名字
    pub fn hard_permit(&self) -> Win<Option<String>> {
        let mut found = None;
        for l in [Layer::ConnectV4, Layer::ConnectV6] {
            self.each(Some(layer(l)), |f| {
                let broad = f.numFilterConditions == 0 && f.action.r#type == FWP_ACTION_PERMIT && f.flags & FWPM_FILTER_FLAG_CLEAR_ACTION_RIGHT != 0;
                if broad && key_of(&f.subLayerKey) != key_of(&SUBLAYER) {
                    found = Some(unsafe { from_wide(f.displayData.name) });
                }
            })?;
        }
        Ok(found)
    }

    /// 测试用：偷偷删掉一条阻断
    #[cfg(feature = "test-hooks")]
    pub fn sabotage(&self) -> Win<()> {
        let have = self.list()?;
        let key = have.iter().find(|(_, s)| !s.permit && s.flags & FWPM_FILTER_FLAG_PERSISTENT != 0 && s.layer == key_of(&FWPM_LAYER_ALE_AUTH_CONNECT_V4)).map(|(k, _)| *k);
        self.delete(key.ok_or(u32::MAX)?)
    }

    /// 移除我们的一切
    pub fn remove(&self) -> Win<()> {
        let have = self.list()?;
        self.transaction(|| {
            for key in have.keys() {
                self.delete(*key)?;
            }
            check(unsafe { FwpmSubLayerDeleteByKey0(self.0, &SUBLAYER) }, &[FWP_E_SUBLAYER_NOT_FOUND])?;
            check(unsafe { FwpmProviderDeleteByKey0(self.0, &PROVIDER) }, &[FWP_E_PROVIDER_NOT_FOUND])
        })
    }

    pub fn absent(&self) -> Win<bool> {
        Ok(self.list()?.is_empty() && self.sublayer_weight()?.is_none())
    }
}

/// 有过滤器被删时调用 notify。会话要一直开着，所以不释放
pub fn watch(notify: fn()) -> Win<()> {
    unsafe extern "system" fn changed(context: *mut core::ffi::c_void, _: *const FWPM_FILTER_CHANGE0) {
        // 不能在回调里再调过滤平台，只发个信号
        let notify: fn() = std::mem::transmute(context);
        notify();
    }
    let engine = Engine::open()?;
    let mut subscription: FWPM_FILTER_SUBSCRIPTION0 = unsafe { std::mem::zeroed() };
    subscription.flags = FWPM_SUBSCRIPTION_FLAG_NOTIFY_ON_DELETE;
    let mut handle: HANDLE = null_mut();
    check(unsafe { FwpmFilterSubscribeChanges0(engine.0, &subscription, Some(changed), notify as *mut core::ffi::c_void, &mut handle) }, &[])?;
    std::mem::forget(engine);
    Ok(())
}

/// 程序文件在过滤平台里的标识
pub fn app_id(path: &Path) -> Option<Vec<u8>> {
    let mut blob: *mut FWP_BYTE_BLOB = null_mut();
    if unsafe { FwpmGetAppIdFromFileName0(wide(&path.to_string_lossy()).as_ptr(), &mut blob) } != 0 {
        return None;
    }
    let out = unsafe { std::slice::from_raw_parts((*blob).data, (*blob).size as usize) }.to_vec();
    unsafe { FwpmFreeMemory0((&mut blob as *mut *mut FWP_BYTE_BLOB).cast()) };
    Some(out)
}
