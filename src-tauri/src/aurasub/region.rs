//! 节点名称中的地区、倍率、线路类型识别。

use regex::Regex;
use std::sync::LazyLock;

pub struct Region {
    pub code: &'static str,
    pub zh: &'static str,
    /// 中文/英文关键词（大小写不敏感）
    words: &'static str,
}

const REGIONS: &[Region] = &[
    Region { code: "HK", zh: "香港", words: "香港|港|hong ?kong|hongkong" },
    Region { code: "TW", zh: "台湾", words: "台湾|台灣|臺灣|台北|新北|彰化|taiwan|taipei" },
    Region { code: "MO", zh: "澳门", words: "澳门|澳門|macau|macao" },
    Region { code: "JP", zh: "日本", words: "日本|东京|東京|大阪|埼玉|japan|tokyo|osaka" },
    Region { code: "KR", zh: "韩国", words: "韩国|韓國|首尔|首爾|春川|korea|seoul" },
    Region { code: "SG", zh: "新加坡", words: "新加坡|狮城|獅城|singapore" },
    Region { code: "US", zh: "美国", words: "美国|美國|洛杉矶|洛杉磯|圣何塞|聖何塞|硅谷|西雅图|芝加哥|纽约|紐約|达拉斯|凤凰城|波特兰|united ?states|america|los ?angeles|san ?jose|silicon|seattle|chicago|new ?york|dallas" },
    Region { code: "CA", zh: "加拿大", words: "加拿大|多伦多|温哥华|蒙特利尔|canada|toronto|vancouver|montreal" },
    Region { code: "GB", zh: "英国", words: "英国|英國|伦敦|倫敦|united ?kingdom|britain|london|england" },
    Region { code: "DE", zh: "德国", words: "德国|德國|法兰克福|法蘭克福|germany|frankfurt" },
    Region { code: "FR", zh: "法国", words: "法国|法國|巴黎|france|paris" },
    Region { code: "NL", zh: "荷兰", words: "荷兰|荷蘭|阿姆斯特丹|netherlands|amsterdam" },
    Region { code: "IE", zh: "爱尔兰", words: "爱尔兰|愛爾蘭|ireland|dublin" },
    Region { code: "CH", zh: "瑞士", words: "瑞士|苏黎世|switzerland|zurich" },
    Region { code: "IT", zh: "意大利", words: "意大利|米兰|italy|milan" },
    Region { code: "ES", zh: "西班牙", words: "西班牙|马德里|spain|madrid" },
    Region { code: "SE", zh: "瑞典", words: "瑞典|sweden|stockholm" },
    Region { code: "FI", zh: "芬兰", words: "芬兰|finland|helsinki" },
    Region { code: "NO", zh: "挪威", words: "挪威|norway|oslo" },
    Region { code: "PL", zh: "波兰", words: "波兰|poland|warsaw" },
    Region { code: "UA", zh: "乌克兰", words: "乌克兰|ukraine|kyiv" },
    Region { code: "RU", zh: "俄罗斯", words: "俄罗斯|俄羅斯|莫斯科|伯力|russia|moscow" },
    Region { code: "TR", zh: "土耳其", words: "土耳其|伊斯坦布尔|turkey|türkiye|istanbul" },
    Region { code: "AE", zh: "阿联酋", words: "阿联酋|迪拜|dubai|emirates" },
    Region { code: "IL", zh: "以色列", words: "以色列|israel" },
    Region { code: "IN", zh: "印度", words: "印度(?!尼)|孟买|india|mumbai" },
    Region { code: "ID", zh: "印尼", words: "印尼|印度尼西亚|雅加达|indonesia|jakarta" },
    Region { code: "MY", zh: "马来西亚", words: "马来西亚|馬來西亞|吉隆坡|malaysia|kuala" },
    Region { code: "TH", zh: "泰国", words: "泰国|泰國|曼谷|thailand|bangkok" },
    Region { code: "VN", zh: "越南", words: "越南|胡志明|vietnam" },
    Region { code: "PH", zh: "菲律宾", words: "菲律宾|菲律賓|马尼拉|philippines|manila" },
    Region { code: "KH", zh: "柬埔寨", words: "柬埔寨|cambodia" },
    Region { code: "AU", zh: "澳大利亚", words: "澳大利亚|澳洲|悉尼|墨尔本|australia|sydney|melbourne" },
    Region { code: "NZ", zh: "新西兰", words: "新西兰|紐西蘭|new ?zealand" },
    Region { code: "BR", zh: "巴西", words: "巴西|圣保罗|brazil|sao ?paulo" },
    Region { code: "AR", zh: "阿根廷", words: "阿根廷|argentina" },
    Region { code: "MX", zh: "墨西哥", words: "墨西哥|mexico" },
    Region { code: "CL", zh: "智利", words: "智利|chile" },
    Region { code: "ZA", zh: "南非", words: "南非|约翰内斯堡|south ?africa" },
    Region { code: "EG", zh: "埃及", words: "埃及|egypt" },
    Region { code: "NG", zh: "尼日利亚", words: "尼日利亚|nigeria" },
    Region { code: "KZ", zh: "哈萨克斯坦", words: "哈萨克|kazakhstan" },
    Region { code: "PK", zh: "巴基斯坦", words: "巴基斯坦|pakistan" },
    Region { code: "CN", zh: "中国", words: "中国|回国|china|beijing|shanghai" },
];

static WORD_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    REGIONS
        .iter()
        .map(|r| {
            // regex crate 不支持负向前瞻，这里手动去掉并在匹配时处理“印度尼西亚”
            let words = r.words.replace("(?!尼)", "");
            Regex::new(&format!("(?i){words}")).unwrap()
        })
        .collect()
});

static CODE_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    REGIONS
        .iter()
        .map(|r| {
            // 机场三字码等短别名只按完整单词匹配，避免 “BUSINESS” 命中 “SIN”
            let extra = match r.code {
                "GB" => "|UK",
                "US" => "|USA|LAX|SJC",
                "HK" => "|HKG",
                "TW" => "|TPE",
                "JP" => "|NRT|KIX|HND",
                "KR" => "|ICN",
                "SG" => "|SIN",
                "AE" => "|UAE",
                _ => "",
            };
            Regex::new(&format!(r"(?:^|[^A-Za-z])(?:{}{})(?:[^A-Za-z]|$)", r.code, extra)).unwrap()
        })
        .collect()
});

static MULT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:[x×]\s*(\d+(?:\.\d+)?)|(\d+(?:\.\d+)?)(?:x|×|倍))").unwrap());

static LINE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(IEPL|IPLC|专线|BGP|中转|家宽|住宅|residential|原生|native)").unwrap());

pub fn region_by_code(code: &str) -> Option<&'static Region> {
    REGIONS.iter().find(|r| r.code.eq_ignore_ascii_case(code))
}

/// 国旗 Emoji 转 ISO 代码，例如 🇭🇰 → HK
pub fn flag_to_code(name: &str) -> Option<String> {
    let chars: Vec<char> = name.chars().collect();
    for w in chars.windows(2) {
        let a = w[0] as u32;
        let b = w[1] as u32;
        if (0x1F1E6..=0x1F1FF).contains(&a) && (0x1F1E6..=0x1F1FF).contains(&b) {
            let code: String = [a, b].iter().map(|c| char::from_u32(c - 0x1F1E6 + 'A' as u32).unwrap()).collect();
            // 台湾旗帜常被 🇨🇳 替代，这里不做二次猜测
            return Some(if code == "UK" { "GB".into() } else { code });
        }
    }
    None
}

/// ISO 代码转国旗 Emoji
pub fn code_to_flag(code: &str) -> String {
    code.to_ascii_uppercase()
        .chars()
        .filter(|c| c.is_ascii_uppercase())
        .map(|c| char::from_u32(0x1F1E6 + (c as u32 - 'A' as u32)).unwrap())
        .collect()
}

/// 识别节点所属地区：先看国旗，再看中英文关键词，最后看大写地区码。
pub fn detect_region(name: &str) -> Option<&'static str> {
    if let Some(code) = flag_to_code(name) {
        if let Some(r) = region_by_code(&code) {
            return Some(r.code);
        }
    }
    for (i, re) in WORD_RES.iter().enumerate() {
        if let Some(m) = re.find(name) {
            // 处理“印度尼西亚”误判为印度
            if REGIONS[i].code == "IN" && name[m.end()..].starts_with("尼") {
                continue;
            }
            // 单字“港”只在不是“港口/港澳”等明显非地区语境下采用：要求后面不是“澳”
            if REGIONS[i].code == "HK" && m.as_str() == "港" && name[m.end()..].starts_with('澳') {
                continue;
            }
            return Some(REGIONS[i].code);
        }
    }
    for (i, re) in CODE_RES.iter().enumerate() {
        if re.is_match(name) {
            return Some(REGIONS[i].code);
        }
    }
    None
}

/// 识别倍率，如 “x1.5”、“2倍”、“0.5x”。返回 None 表示 1 倍或未标注。
pub fn detect_multiplier(name: &str) -> Option<f64> {
    // 优先采用 “x1.5” 前缀写法，其次 “1.5x / 2倍” 后缀写法
    let mut prefix = None;
    let mut suffix = None;
    for caps in MULT_RE.captures_iter(name) {
        if let Some(m) = caps.get(1) {
            prefix.get_or_insert(m.as_str());
        } else if let Some(m) = caps.get(2) {
            suffix.get_or_insert(m.as_str());
        }
    }
    let v: f64 = prefix.or(suffix)?.parse().ok()?;
    if (v - 1.0).abs() < f64::EPSILON || v <= 0.0 || v > 100.0 {
        None
    } else {
        Some(v)
    }
}

/// 识别线路类型（IEPL/IPLC/家宽等）
pub fn detect_line(name: &str) -> Option<String> {
    let m = LINE_RE.find(name)?.as_str();
    Some(match m.to_ascii_lowercase().as_str() {
        "residential" | "住宅" => "家宽".into(),
        "native" => "原生".into(),
        _ => m.to_ascii_uppercase(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions() {
        assert_eq!(detect_region("🇭🇰 香港 IEPL 01"), Some("HK"));
        assert_eq!(detect_region("香港 01"), Some("HK"));
        assert_eq!(detect_region("[V2] Tokyo-02"), Some("JP"));
        assert_eq!(detect_region("US-AT&T 家宽"), Some("US"));
        assert_eq!(detect_region("UK London"), Some("GB"));
        assert_eq!(detect_region("印度尼西亚 01"), Some("ID"));
        assert_eq!(detect_region("印度 孟买"), Some("IN"));
        assert_eq!(detect_region("RUSSIA"), Some("RU"));
        assert_eq!(detect_region("BUSINESS 01"), None);
        assert_eq!(detect_region("SG-01"), Some("SG"));
    }

    #[test]
    fn multipliers() {
        assert_eq!(detect_multiplier("香港 01 x1.5"), Some(1.5));
        assert_eq!(detect_multiplier("日本 2倍"), Some(2.0));
        assert_eq!(detect_multiplier("美国 0.5x"), Some(0.5));
        assert_eq!(detect_multiplier("新加坡 01"), None);
        assert_eq!(detect_multiplier("香港 x1"), None);
    }

    #[test]
    fn flags() {
        assert_eq!(flag_to_code("🇯🇵 东京"), Some("JP".into()));
        assert_eq!(code_to_flag("hk"), "🇭🇰");
        assert_eq!(detect_line("香港 IEPL 专线"), Some("IEPL".into()));
    }
}
