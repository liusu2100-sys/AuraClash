//! 流量保护：账号订阅的上传加下载按天、按月有限额，防止大量下载和上传。
//!
//! 限额和已用量由后台给出（/me 的 traffic），同一账号的所有 AuraClash 设备合计。两次上报之间用掉的流量后台还不知道，
//! 这里把本机今天的实时用量加进去，所以不用等上报也能及时提醒、暂停。
//! 暂停只停正在用账号订阅的代理，订阅不删，到下一个周期自动恢复。签名凭证里的 tpu 是同一个结论，改本机缓存绕不过去。

use serde::{Deserialize, Serialize};

pub const ACTION_PAUSE: &str = "pause";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Period {
    pub start_at: i64,
    pub reset_at: i64,
    pub up: i64,
    pub down: i64,
    /// 所有设备合计
    pub used: i64,
    /// 其中本机上报的部分
    pub device: i64,
    /// 0 表示不限
    pub limit: i64,
    /// off / ok / near / over
    pub state: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Traffic {
    /// 后台开了流量保护：账号订阅至少要上报流量合计
    pub enabled: bool,
    /// notice 只提醒，pause 暂停到下一个周期
    pub action: String,
    pub warn_percent: i64,
    pub state: String,
    pub paused: bool,
    pub resume_at: Option<i64>,
    /// 管理员临时放行到什么时候
    pub pass_until: Option<i64>,
    pub updated_at: i64,
    pub day: Period,
    pub month: Period,
}

/// 给界面看的实时用量
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Live {
    pub enabled: bool,
    pub action: String,
    /// off / ok / near / over
    pub state: String,
    pub paused: bool,
    pub resume_at: Option<i64>,
    pub pass_until: Option<i64>,
    pub day: LivePeriod,
    pub month: LivePeriod,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LivePeriod {
    pub used: i64,
    pub limit: i64,
    pub reset_at: i64,
    pub state: String,
}

/// 本机从 from 开始的实时用量
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Local {
    pub from: i64,
    pub bytes: i64,
}

/// 现在这一天从什么时候算起。跨过零点、还没刷新时，从上次给的重置时间算起。
pub fn day_start(traffic: &Traffic, now: i64) -> i64 {
    if now >= traffic.day.reset_at && traffic.day.reset_at > 0 {
        traffic.day.reset_at + (now - traffic.day.reset_at) / 86400 * 86400
    } else {
        traffic.day.start_at
    }
}

/// 后台给的用量加上本机还没上报的部分。
pub fn live(traffic: &Traffic, local: Option<Local>, now: i64) -> Live {
    let start = day_start(traffic, now);
    let rolled = start != traffic.day.start_at;
    // 本机今天的实时用量比后台记的多出来的，就是还没上报的
    let pending = match local {
        Some(l) if l.from >= start => (l.bytes - if rolled { 0 } else { traffic.day.device }).max(0),
        _ => 0,
    };
    let period = |p: &Period, expired: bool| {
        let used = if expired { pending } else { p.used + pending };
        let limit = if traffic.enabled { p.limit.max(0) } else { 0 };
        let state = if limit == 0 {
            "off"
        } else if used >= limit {
            "over"
        } else if used.saturating_mul(100) >= limit.saturating_mul(traffic.warn_percent.clamp(1, 100)) {
            "near"
        } else {
            "ok"
        };
        LivePeriod { used, limit, reset_at: p.reset_at, state: state.into() }
    };
    let mut day = period(&traffic.day, rolled);
    if rolled {
        day.reset_at = start + 86400;
    }
    let month = period(&traffic.month, now >= traffic.month.reset_at && traffic.month.reset_at > 0);

    let over: Vec<&LivePeriod> = [&day, &month].into_iter().filter(|p| p.state == "over").collect();
    let resume_at = over.iter().map(|p| p.reset_at).max();
    let state = if !over.is_empty() {
        "over"
    } else if day.state == "near" || month.state == "near" {
        "near"
    } else if day.state == "off" && month.state == "off" {
        "off"
    } else {
        "ok"
    };
    let pass_until = traffic.pass_until.filter(|until| *until > now);
    Live {
        enabled: traffic.enabled,
        action: traffic.action.clone(),
        state: state.into(),
        paused: traffic.enabled && state == "over" && traffic.action == ACTION_PAUSE && pass_until.is_none() && resume_at.is_some_and(|at| at > now),
        resume_at,
        pass_until,
        day,
        month,
    }
}

/// 现在要不要因为流量用完停代理，返回给用户看的原因。
/// signed_until 是签名凭证里的暂停截止时间；管理员放行后，新凭证里就没有它了。
pub fn block(traffic: Option<&Traffic>, signed_until: Option<i64>, local: Option<Local>, now: i64) -> Option<String> {
    if let Some(until) = signed_until.filter(|until| now < *until) {
        return Some(reason(until, now));
    }
    let live = live(traffic?, local, now);
    if live.paused { live.resume_at.map(|at| reason(at, now)) } else { None }
}

fn reason(until: i64, now: i64) -> String {
    let minutes = ((until - now).max(0) + 59) / 60;
    let left = match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, m) => format!("{m} 分钟"),
        (0, h, _) => format!("{h} 小时"),
        (d, _, _) => format!("{d} 天"),
    };
    format!("流量已用完，代理已暂停，约 {left}后自动恢复")
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: i64 = 1 << 30;

    fn traffic(day_used: i64, device: i64) -> Traffic {
        Traffic {
            enabled: true,
            action: ACTION_PAUSE.into(),
            warn_percent: 80,
            day: Period { start_at: 1000, reset_at: 87400, used: day_used, device, limit: 10 * GB, ..Default::default() },
            month: Period { start_at: 0, reset_at: 2_000_000, used: day_used + 5 * GB, device, limit: 100 * GB, ..Default::default() },
            ..Default::default()
        }
    }

    #[test]
    fn adds_local_usage_that_is_not_reported_yet() {
        // 后台记本机 2GB、其他设备 3GB；本机实际已经 4GB，还有 2GB 没上报
        let l = live(&traffic(5 * GB, 2 * GB), Some(Local { from: 1000, bytes: 4 * GB }), 50_000);
        assert_eq!(l.day.used, 7 * GB);
        assert_eq!(l.month.used, 12 * GB);
        assert_eq!(l.state, "ok");
        // 清空过本机统计，本机比后台少：按后台的算，不会变少
        assert_eq!(live(&traffic(5 * GB, 2 * GB), Some(Local { from: 1000, bytes: 0 }), 50_000).day.used, 5 * GB);
        // 查不到本机用量时只看后台
        assert_eq!(live(&traffic(5 * GB, 2 * GB), None, 50_000).day.used, 5 * GB);
    }

    #[test]
    fn pauses_in_real_time_and_resumes_at_midnight() {
        let t = traffic(9 * GB, 9 * GB);
        let near = live(&t, Some(Local { from: 1000, bytes: 9 * GB }), 50_000);
        assert_eq!((near.state.as_str(), near.paused), ("near", false));
        let over = live(&t, Some(Local { from: 1000, bytes: 10 * GB }), 50_000);
        assert!(over.paused);
        assert_eq!(over.resume_at, Some(87400));
        assert!(block(Some(&t), None, Some(Local { from: 1000, bytes: 10 * GB }), 50_000).unwrap().contains("流量已用完"));
        // 过了零点，还没刷新账号也恢复；昨天的本机用量不算到今天
        assert_eq!(block(Some(&t), None, Some(Local { from: 1000, bytes: 10 * GB }), 87400), None);
        let next = live(&t, Some(Local { from: 87400, bytes: GB }), 90_000);
        assert_eq!(next.day.used, GB);
        assert_eq!(next.day.reset_at, 87400 + 86400);
        assert_eq!(day_start(&t, 90_000), 87400);
    }

    #[test]
    fn month_limit_keeps_blocking_after_midnight() {
        let mut t = traffic(0, 0);
        t.month.used = 120 * GB;
        assert_eq!(live(&t, None, 50_000).resume_at, Some(2_000_000));
        assert!(block(Some(&t), None, None, 100_000).is_some());
        assert_eq!(block(Some(&t), None, None, 2_000_000), None);
    }

    #[test]
    fn notice_only_pass_and_disabled_do_not_pause() {
        let mut t = traffic(20 * GB, 0);
        t.action = "notice".into();
        let l = live(&t, None, 50_000);
        assert_eq!((l.state.as_str(), l.paused), ("over", false));
        t.action = ACTION_PAUSE.into();
        t.pass_until = Some(60_000);
        assert_eq!(block(Some(&t), None, None, 50_000), None);
        assert!(block(Some(&t), None, None, 60_000).is_some());
        t.pass_until = None;
        t.enabled = false;
        assert_eq!(block(Some(&t), None, None, 50_000), None);
        assert_eq!(live(&t, None, 50_000).state, "off");
    }

    #[test]
    fn signed_pause_wins_over_an_edited_cache() {
        // 缓存里的 traffic 被改成没用流量，签名凭证仍然说暂停
        assert!(block(Some(&traffic(0, 0)), Some(60_000), None, 50_000).is_some());
        assert_eq!(block(Some(&traffic(0, 0)), Some(60_000), None, 60_000), None);
        assert_eq!(block(None, None, None, 50_000), None);
    }

    #[test]
    fn reason_tells_how_long_is_left() {
        assert!(reason(60 * 25, 0).contains("约 25 分钟后"));
        assert!(reason(3600 * 5 + 60, 0).contains("约 5 小时后"));
        assert!(reason(86400 * 3 + 60, 0).contains("约 3 天后"));
    }

    #[test]
    fn unlimited_periods_are_off() {
        let mut t = traffic(500 * GB, 0);
        t.day.limit = 0;
        t.month.limit = 0;
        assert_eq!(live(&t, None, 50_000).state, "off");
    }

    #[test]
    fn parses_the_backend_shape() {
        let t: Traffic = serde_json::from_value(serde_json::json!({
            "enabled": true, "action": "notice", "warnPercent": 80, "state": "near", "over": [], "paused": false, "resumeAt": null, "passUntil": null, "updatedAt": 5,
            "day": { "startAt": 1, "resetAt": 2, "up": 3, "down": 4, "used": 7, "device": 7, "limit": 8, "state": "near" },
            "month": { "startAt": 1, "resetAt": 2, "up": 3, "down": 4, "used": 7, "device": 7, "limit": 0, "state": "off" },
        }))
        .unwrap();
        assert_eq!((t.day.used, t.day.limit, t.warn_percent), (7, 8, 80));
        // 旧后台没有这一项
        assert_eq!(serde_json::from_value::<Traffic>(serde_json::json!({})).unwrap(), Traffic::default());
    }
}
