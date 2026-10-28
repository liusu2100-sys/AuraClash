// 从节点名识别国家/地区代码，与 Rust 端 aurasub::region 规则保持一致（精简版）

const WORDS: [string, RegExp][] = [
  ['hk', /香港|hong ?kong/i],
  ['tw', /台湾|台灣|臺灣|台北|taiwan/i],
  ['mo', /澳门|澳門|macau/i],
  ['jp', /日本|东京|東京|大阪|japan|tokyo|osaka/i],
  ['kr', /韩国|韓國|首尔|korea|seoul/i],
  ['sg', /新加坡|狮城|獅城|singapore/i],
  ['us', /美国|美國|洛杉矶|硅谷|西雅图|纽约|united ?states|america|los ?angeles|seattle|new ?york/i],
  ['ca', /加拿大|canada|toronto/i],
  ['gb', /英国|英國|伦敦|united ?kingdom|britain|london/i],
  ['de', /德国|德國|法兰克福|germany|frankfurt/i],
  ['fr', /法国|法國|巴黎|france|paris/i],
  ['nl', /荷兰|荷蘭|netherlands|amsterdam/i],
  ['ru', /俄罗斯|俄羅斯|莫斯科|russia|moscow/i],
  ['tr', /土耳其|turkey|istanbul/i],
  ['ae', /阿联酋|迪拜|dubai/i],
  ['id', /印尼|印度尼西亚|indonesia/i],
  ['in', /印度|india|mumbai/i],
  ['my', /马来西亚|malaysia/i],
  ['th', /泰国|thailand|bangkok/i],
  ['vn', /越南|vietnam/i],
  ['ph', /菲律宾|philippines/i],
  ['au', /澳大利亚|澳洲|悉尼|australia|sydney/i],
  ['br', /巴西|brazil/i],
  ['ar', /阿根廷|argentina/i],
  ['cn', /中国|回国|china/i],
];

const CODES = /(?:^|[^A-Za-z])(HK|HKG|TW|TPE|MO|JP|NRT|KR|SG|SIN|US|USA|LAX|SJC|CA|UK|GB|DE|FR|NL|RU|TR|AE|IN|ID|MY|TH|VN|PH|AU|BR|AR|CN)(?:[^A-Za-z]|$)/;
const ALIAS: Record<string, string> = { HKG: 'hk', TPE: 'tw', NRT: 'jp', SIN: 'sg', USA: 'us', LAX: 'us', SJC: 'us', UK: 'gb' };

/** 国旗 Emoji → ISO 代码 */
export function flagToCode(text: string): string | null {
  const cps = Array.from(text).map((c) => c.codePointAt(0) ?? 0);
  for (let i = 0; i < cps.length - 1; i++) {
    const a = cps[i];
    const b = cps[i + 1];
    if (a >= 0x1f1e6 && a <= 0x1f1ff && b >= 0x1f1e6 && b <= 0x1f1ff) {
      const code = String.fromCharCode(a - 0x1f1e6 + 97, b - 0x1f1e6 + 97);
      return code === 'uk' ? 'gb' : code;
    }
  }
  return null;
}

export function detectRegion(name: string): string | null {
  const flag = flagToCode(name);
  if (flag) return flag;
  for (const [code, re] of WORDS) {
    if (code === 'in' && /印度尼西亚/.test(name)) continue;
    if (re.test(name)) return code;
  }
  const m = name.match(CODES);
  if (m) return ALIAS[m[1]] ?? m[1].toLowerCase();
  return null;
}

/** 去掉名称中的国旗 Emoji（界面用 SVG 国旗替代，避免 Windows 显示为字母） */
export function stripFlag(name: string): string {
  return name.replace(/[\u{1F1E6}-\u{1F1FF}]{2}\s*/gu, '').replace(/^🌐\s*/u, '').trim();
}

const SPECIAL_ICONS: [RegExp, string][] = [
  [/DIRECT|直连/i, 'direct'],
  [/REJECT|拦截|广告/i, 'reject'],
];

export function specialKind(name: string): string | null {
  // 以 Emoji 开头的是策略组名，保留其自带图标
  if (/^\p{Extended_Pictographic}/u.test(name)) return null;
  for (const [re, kind] of SPECIAL_ICONS) if (re.test(name)) return kind;
  return null;
}
