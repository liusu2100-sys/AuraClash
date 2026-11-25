//! 隔离期间的流量账。普通内核这时停着，统计不到，由隔离内核的累计值算增量，按小时记到所属订阅上，
//! 和平时的统计合在一起上报，开隔离绕不过流量保护。
//!
//! 服务给的是累计值：本程序没在运行的那段时间，下次启动时一次补上。

use aura_guard::protocol::Usage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const KEEP: i64 = 9 * 86400;

/// 只记每小时的字节数。base 是已经按用户授权级别裁剪过、本来就会上报的内容
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Ledger {
    /// 已经记到哪里
    seen: Usage,
    /// 订阅 → 小时 → [上传, 下载]
    hours: BTreeMap<String, BTreeMap<i64, [i64; 2]>>,
    /// 开启隔离前，普通内核在当前小时已经有的统计。上报按小时覆盖，少了它会比上一次报的少
    base: BTreeMap<String, Vec<Value>>,
    /// 开启隔离前，普通内核当天已经用掉的：订阅、从什么时候算起、字节数
    normal: Option<(String, i64, i64)>,
}

impl Ledger {
    /// 开启隔离前记下普通内核的统计
    pub fn open(&mut self, profile: &str, base: Vec<Value>, normal: Option<(i64, i64)>) {
        self.base.insert(profile.into(), base);
        self.normal = normal.map(|(from, bytes)| (profile.into(), from, bytes));
    }

    /// 收到服务的累计值，返回有没有变化
    pub fn meter(&mut self, profile: Option<&str>, usage: &Usage, now: i64) -> bool {
        if usage.id.is_empty() {
            return false;
        }
        if usage.id != self.seen.id {
            self.seen = Usage { id: usage.id.clone(), ..Usage::default() };
        }
        // 服务崩溃后累计值可能退回到一分钟前，退回的部分不重复记
        let up = usage.up.saturating_sub(self.seen.up);
        let down = usage.down.saturating_sub(self.seen.down);
        if up == 0 && down == 0 {
            return false;
        }
        self.seen.up += up;
        self.seen.down += down;
        if let Some(profile) = profile {
            let hour = self.hours.entry(profile.into()).or_default().entry(now / 3600 * 3600).or_default();
            hour[0] = hour[0].saturating_add(up.min(i64::MAX as u64) as i64);
            hour[1] = hour[1].saturating_add(down.min(i64::MAX as u64) as i64);
        }
        true
    }

    /// 删掉已经上报不到的旧数据
    pub fn prune(&mut self, now: i64) {
        for hours in self.hours.values_mut() {
            hours.retain(|h, _| *h > now - KEEP);
        }
        self.hours.retain(|_, hours| !hours.is_empty());
        for base in self.base.values_mut() {
            base.retain(|h| h["h"].as_i64().unwrap_or(0) > now - KEEP);
        }
        self.base.retain(|_, base| !base.is_empty());
    }

    /// 某个订阅从 from 开始、隔离期间用掉的
    pub fn bytes(&self, profile: &str, from: i64) -> i64 {
        self.hours.get(profile).map_or(0, |hours| hours.range(from..).map(|(_, v)| v[0].saturating_add(v[1])).sum())
    }

    /// 普通内核停着时，开启隔离前当天用掉的
    pub fn normal_bytes(&self, profile: &str, from: i64) -> i64 {
        self.normal.as_ref().filter(|(id, start, _)| id == profile && *start == from).map_or(0, |(_, _, bytes)| *bytes)
    }

    /// 把隔离期间的合计加进要上报的小时数据。exported 为 None 表示普通内核没在运行。
    pub fn merge(&self, profile: &str, exported: Option<Vec<Value>>, from: i64) -> Option<Vec<Value>> {
        let live = exported.is_some();
        let hours: Vec<(i64, [i64; 2])> = self.hours.get(profile).map(|h| h.range(from..).map(|(k, v)| (*k, *v)).collect()).unwrap_or_default();
        if !live && hours.is_empty() {
            return None;
        }
        let mut out = exported.unwrap_or_else(|| self.base.get(profile).cloned().unwrap_or_default().into_iter().filter(|h| h["h"].as_i64().unwrap_or(0) >= from).collect());
        for (hour, [up, down]) in hours {
            match out.iter_mut().find(|h| h["h"].as_i64() == Some(hour)) {
                Some(h) => {
                    for (key, add) in [("up", up), ("down", down)] {
                        h["total"][key] = h["total"][key].as_i64().unwrap_or(0).saturating_add(add).into();
                    }
                }
                None => out.push(json!({ "h": hour, "total": { "up": up, "down": down, "conns": 0 } })),
            }
        }
        out.sort_by_key(|h| h["h"].as_i64().unwrap_or(0));
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(id: &str, up: u64, down: u64) -> Usage {
        Usage { id: id.into(), up, down }
    }

    #[test]
    fn counts_increments_by_hour_and_survives_restarts() {
        let mut l = Ledger::default();
        assert!(!l.meter(Some("p"), &Usage::default(), 3600), "没开过隔离");
        assert!(l.meter(Some("p"), &usage("a", 10, 100), 3700));
        assert!(!l.meter(Some("p"), &usage("a", 10, 100), 3800), "没变化");
        assert!(l.meter(Some("p"), &usage("a", 15, 130), 7300));
        assert_eq!(l.bytes("p", 0), 145);
        assert_eq!(l.bytes("p", 7200), 35);
        // 存下来再读：程序没运行的那段一次补上
        let mut l: Ledger = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        l.meter(Some("p"), &usage("a", 20, 200), 10_900);
        assert_eq!(l.bytes("p", 10_800), 75);
        // 服务崩溃退回一点：不重复记
        assert!(!l.meter(Some("p"), &usage("a", 18, 190), 11_000));
        l.meter(Some("p"), &usage("a", 21, 200), 11_000);
        assert_eq!(l.bytes("p", 0), 221);
        // 重新开启换了编号，从 0 算起
        l.meter(Some("p"), &usage("b", 1, 1), 11_000);
        assert_eq!(l.bytes("p", 0), 223);
        assert_eq!(l.bytes("other", 0), 0);
        // 自己导入的配置也可以用隔离，不属于任何账号订阅时只记进度
        assert!(l.meter(None, &usage("b", 5, 5), 11_000));
        assert_eq!(l.bytes("p", 0), 223);
    }

    #[test]
    fn report_never_shrinks_the_hour_isolation_started_in() {
        let mut l = Ledger::default();
        let base = json!({ "h": 3600, "total": { "up": 5, "down": 50, "conns": 2 }, "node": { "A": { "up": 5, "down": 50 } } });
        l.open("p", vec![base.clone()], Some((0, 55)));
        l.meter(Some("p"), &usage("a", 1, 10), 3700);
        l.meter(Some("p"), &usage("a", 3, 30), 7300);
        // 普通内核停着
        let hours = l.merge("p", None, 3600).unwrap();
        assert_eq!(hours[0]["total"], json!({ "up": 6, "down": 60, "conns": 2 }));
        assert_eq!(hours[0]["node"]["A"]["down"], 50, "明细还在");
        assert_eq!(hours[1], json!({ "h": 7200, "total": { "up": 2, "down": 20, "conns": 0 } }));
        // 普通内核又起来了：以它导出的为准，再加上隔离的
        let hours = l.merge("p", Some(vec![base]), 3600).unwrap();
        assert_eq!(hours[0]["total"]["down"], 60);
        assert_eq!(hours.len(), 2);
        // 已经报过的小时不再带
        assert_eq!(l.merge("p", None, 7200).unwrap().len(), 1);
        assert_eq!(l.merge("other", None, 0), None, "没用过隔离，内核又没运行：没有可报的");
        assert_eq!(l.merge("other", Some(vec![]), 0), Some(vec![]));
        assert_eq!((l.normal_bytes("p", 0), l.normal_bytes("p", 86400), l.normal_bytes("x", 0)), (55, 0, 0));
    }

    #[test]
    fn prunes_what_can_no_longer_be_reported() {
        let mut l = Ledger::default();
        l.open("p", vec![json!({ "h": 3600, "total": { "up": 1, "down": 1 } })], None);
        l.meter(Some("p"), &usage("a", 1, 1), 3700);
        l.prune(3700 + KEEP + 7200);
        assert_eq!((l.hours.len(), l.base.len()), (0, 0));
        assert!(!l.meter(Some("p"), &usage("a", 1, 1), 9 * KEEP), "进度留着，不会重新算一遍");
    }
}
