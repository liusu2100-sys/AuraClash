package aura

import (
	"context"
	"crypto/rand"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"net"
	"net/http"
	"net/netip"
	"net/url"
	"strings"
	"time"

	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/tunnel"
)

type proxyRequest struct {
	Proxy string `json:"proxy"`
}

func lookupProxy(name string) (C.Proxy, error) {
	if name == "" {
		name = "GLOBAL"
	}
	p, ok := tunnel.Proxies()[name]
	if !ok {
		return nil, fmt.Errorf("代理 %s 不存在", name)
	}
	return p, nil
}

// IPInfo 出口 IP 画像与质量评分。
type IPInfo struct {
	IP                string     `json:"ip"`
	Country           string     `json:"country"`
	CountryCode       string     `json:"countryCode"`
	City              string     `json:"city"`
	Latitude          float64    `json:"latitude,omitempty"`
	Longitude         float64    `json:"longitude,omitempty"`
	ASN               string     `json:"asn"`
	Org               string     `json:"org"`
	Company           string     `json:"company,omitempty"`
	Network           string     `json:"network,omitempty"`
	RIR               string     `json:"rir,omitempty"`
	Timezone          string     `json:"timezone,omitempty"`
	AsnDomain         string     `json:"asnDomain,omitempty"`
	CompanyDomain     string     `json:"companyDomain,omitempty"`
	RegisteredCountry string     `json:"registeredCountry,omitempty"`
	Type              string     `json:"type"` // isp / hosting / business / education / private
	IsDatacenter      bool       `json:"isDatacenter"`
	IsProxy           bool       `json:"isProxy"`
	IsVPN             bool       `json:"isVpn"`
	IsTor             bool       `json:"isTor"`
	IsAbuser          bool       `json:"isAbuser"`
	AbuseKnown        bool       `json:"abuseKnown"` // 响应里确实带了滥用评分；缺字段时不能当成 0
	IsMobile          bool       `json:"isMobile"`
	IsResidential     bool       `json:"isResidential"`
	IsNative          bool       `json:"isNative"`
	AbuseScore        float64    `json:"abuseScore"` // 0~1，越低越干净
	Latency           int64      `json:"latencyMs"`
	Quality           *IPQuality `json:"quality,omitempty"`
}

// IPQuality 本机根据公开字段估算的纯净度，不是平台官方风控结论。
type IPQuality struct {
	Score     int             `json:"score"`
	Risk      int             `json:"risk"` // 滥用风险 0~100；-1 表示没有滥用数据，不能判定
	RiskLabel string          `json:"riskLabel"`
	Level     string          `json:"level"` // good / warn / bad
	Label     string          `json:"label"`
	TypeLabel string          `json:"typeLabel"`
	Factors   []QualityFactor `json:"factors"`
	Scenes    []QualityScene  `json:"scenes"`
}

// QualityFactor 一项扣分原因。
type QualityFactor struct {
	Label  string `json:"label"`
	Delta  int    `json:"delta"`
	Detail string `json:"detail"`
}

// QualityScene 某个使用场景的参考结论。
type QualityScene struct {
	Name   string `json:"name"`
	Fit    string `json:"fit"` // good / warn / bad
	Detail string `json:"detail"`
}

type ipInfoRequest struct {
	Proxy string `json:"proxy"`
	IP    string `json:"ip"`
}

func handleIPInfo(w http.ResponseWriter, r *http.Request) {
	var req ipInfoRequest
	_ = json.NewDecoder(r.Body).Decode(&req)
	if ip := strings.TrimSpace(req.IP); ip != "" {
		addr, err := netip.ParseAddr(ip)
		if err != nil {
			writeError(w, http.StatusBadRequest, "IP 地址无效")
			return
		}
		req.IP = addr.String()
		if !publicIP(addr) {
			writeJSON(w, http.StatusOK, nonPublicInfo(req.IP))
			return
		}
	}
	p, err := lookupProxy(req.Proxy)
	if err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 12*time.Second)
	defer cancel()
	begin := time.Now()
	info, err := QueryIPInfo(ctx, ProxyDialer(p), req.IP)
	if err != nil {
		writeError(w, http.StatusBadGateway, shortErr(err))
		return
	}
	info.Latency = time.Since(begin).Milliseconds()
	writeJSON(w, http.StatusOK, info)
}

// QueryIPInfo 通过 ipapi.is（免费、无需密钥）查询出口画像。ip 为空时查询当前出口自己的地址。
func QueryIPInfo(ctx context.Context, dial Dialer, ip string) (*IPInfo, error) {
	u := "https://api.ipapi.is/"
	if ip != "" {
		u += "?q=" + url.QueryEscape(ip)
	}
	f, err := fetch(ctx, newClient(dial, 8*time.Second, true), u, nil)
	if err != nil {
		return nil, err
	}
	if f.status != 200 {
		return nil, fmt.Errorf("ipapi.is 返回 HTTP %d", f.status)
	}
	info, err := ParseIPAPI([]byte(f.body))
	if err != nil {
		return nil, err
	}
	// ipapi.is 免费档经常不带机房/代理标记，用 ip-api.com 与 RDAP 补齐后再评分。
	client := newClient(dial, 8*time.Second, true)
	if extra, err := fetch(ctx, client, ipAPIComURL(info.IP), nil); err == nil && extra.status == 200 {
		applyIPAPICom(info, []byte(extra.body))
	}
	if info.IP != "" {
		if rdap, err := fetch(ctx, client, "https://rdap.org/ip/"+url.PathEscape(info.IP), nil); err == nil && rdap.status == 200 {
			applyRDAP(info, []byte(rdap.body))
		}
	}
	finishQuality(info)
	return info, nil
}

func ipAPIComURL(ip string) string {
	u := "http://ip-api.com/json/"
	if ip != "" {
		u += url.PathEscape(ip)
	}
	return u + "?fields=status,country,countryCode,regionName,city,lat,lon,timezone,isp,org,as,asname,mobile,proxy,hosting"
}

// applyIPAPICom 把 ip-api.com 的机房、代理、坐标等字段补进画像。返回是否解析成功。
func applyIPAPICom(info *IPInfo, body []byte) bool {
	var raw struct {
		Status      string  `json:"status"`
		Country     string  `json:"country"`
		CountryCode string  `json:"countryCode"`
		City        string  `json:"city"`
		Lat         float64 `json:"lat"`
		Lon         float64 `json:"lon"`
		Timezone    string  `json:"timezone"`
		ISP         string  `json:"isp"`
		Org         string  `json:"org"`
		AS          string  `json:"as"`
		AsName      string  `json:"asname"`
		Mobile      bool    `json:"mobile"`
		Proxy       bool    `json:"proxy"`
		Hosting     bool    `json:"hosting"`
	}
	if err := json.Unmarshal(body, &raw); err != nil || raw.Status != "success" {
		return false
	}
	if info.CountryCode == "" {
		info.CountryCode = raw.CountryCode
	}
	if info.Country == "" {
		info.Country = raw.Country
	}
	if info.City == "" {
		info.City = raw.City
	}
	if info.Latitude == 0 && info.Longitude == 0 {
		info.Latitude, info.Longitude = raw.Lat, raw.Lon
	}
	if info.ASN == "" {
		if num, org, ok := strings.Cut(raw.AS, " "); ok {
			info.ASN = num
			if info.Org == "" {
				info.Org = org
			}
		}
	}
	if info.Org == "" {
		info.Org = raw.ISP
	}
	if info.Company == "" {
		info.Company = raw.Org
	}
	if info.Org == "" && raw.AsName != "" {
		info.Org = raw.AsName
	}
	if info.Timezone == "" {
		info.Timezone = raw.Timezone
	}
	if raw.Hosting {
		info.IsDatacenter = true
		if info.Type == "" || strings.EqualFold(info.Type, "unknown") {
			info.Type = "hosting"
		}
	}
	if raw.Proxy {
		info.IsProxy = true
	}
	if raw.Mobile {
		info.IsMobile = true
	}
	return true
}

// applyRDAP 从注册数据补注册国家、CIDR 与注册局。
func applyRDAP(info *IPInfo, body []byte) bool {
	var raw struct {
		Country string `json:"country"`
		Port43  string `json:"port43"`
		Cidrs   []struct {
			V4  string `json:"v4prefix"`
			V6  string `json:"v6prefix"`
			Len int    `json:"length"`
		} `json:"cidr0_cidrs"`
	}
	if err := json.Unmarshal(body, &raw); err != nil {
		return false
	}
	if info.RegisteredCountry == "" && raw.Country != "" {
		info.RegisteredCountry = strings.ToUpper(raw.Country)
	}
	if info.RIR == "" {
		info.RIR = rirFromWhois(raw.Port43)
	}
	if info.Network == "" {
		for _, c := range raw.Cidrs {
			prefix := c.V4
			if prefix == "" {
				prefix = c.V6
			}
			if prefix != "" && c.Len > 0 {
				info.Network = fmt.Sprintf("%s/%d", prefix, c.Len)
				break
			}
		}
	}
	return info.RegisteredCountry != "" || info.RIR != "" || info.Network != ""
}

func rirFromWhois(port43 string) string {
	switch {
	case strings.Contains(port43, "apnic"):
		return "APNIC"
	case strings.Contains(port43, "arin"):
		return "ARIN"
	case strings.Contains(port43, "ripe"):
		return "RIPE"
	case strings.Contains(port43, "lacnic"):
		return "LACNIC"
	case strings.Contains(port43, "afrinic"):
		return "AFRINIC"
	default:
		return ""
	}
}

// finishQuality 根据补全后的字段判断家庭宽带、原生 IP，并重新评分。
func finishQuality(info *IPInfo) {
	info.IsResidential = !info.IsDatacenter && !strings.EqualFold(info.Type, "hosting") && !info.IsProxy && !info.IsVPN && !info.IsTor && info.Type != "private"
	reg := info.RegisteredCountry
	info.IsNative = info.IsResidential && info.CountryCode != "" && reg != "" && strings.EqualFold(reg, info.CountryCode)
	q := ScoreQuality(info)
	info.Quality = &q
}

func publicIP(ip netip.Addr) bool {
	if !ip.IsValid() || ip.IsPrivate() || ip.IsLoopback() || ip.IsLinkLocalUnicast() || ip.IsLinkLocalMulticast() || ip.IsMulticast() || ip.IsUnspecified() {
		return false
	}
	if ip.Is4() && netip.MustParsePrefix("100.64.0.0/10").Contains(ip) {
		return false
	}
	return true
}

func nonPublicInfo(ip string) *IPInfo {
	info := &IPInfo{IP: ip, Type: "private"}
	q := ScoreQuality(info)
	info.Quality = &q
	return info
}

// ParseIPAPI 解析 ipapi.is 的响应，兼容完整格式与免费精简格式（company/asn 为字符串）。
func ParseIPAPI(b []byte) (*IPInfo, error) {
	var raw struct {
		IP           string          `json:"ip"`
		RIR          string          `json:"rir"`
		IsDatacenter bool            `json:"is_datacenter"`
		IsProxy      bool            `json:"is_proxy"`
		IsVPN        bool            `json:"is_vpn"`
		IsTor        bool            `json:"is_tor"`
		IsAbuser     bool            `json:"is_abuser"`
		IsMobile     bool            `json:"is_mobile"`
		Company      json.RawMessage `json:"company"`
		ASN          json.RawMessage `json:"asn"`
		Location     struct {
			Country     string  `json:"country"`
			CountryCode string  `json:"country_code"`
			City        string  `json:"city"`
			Latitude    float64 `json:"latitude"`
			Longitude   float64 `json:"longitude"`
		} `json:"location"`
		Country string `json:"country"`
		City    string `json:"city"`
	}
	if err := json.Unmarshal(b, &raw); err != nil {
		return nil, err
	}
	info := &IPInfo{IP: raw.IP, Country: raw.Location.Country, CountryCode: raw.Location.CountryCode, City: raw.Location.City,
		Latitude: raw.Location.Latitude, Longitude: raw.Location.Longitude, RIR: raw.RIR,
		IsDatacenter: raw.IsDatacenter, IsProxy: raw.IsProxy, IsVPN: raw.IsVPN, IsTor: raw.IsTor, IsAbuser: raw.IsAbuser, IsMobile: raw.IsMobile}
	if info.Country == "" {
		info.Country, info.City = raw.Country, raw.City
	}

	var company struct {
		Name        string `json:"name"`
		Type        string `json:"type"`
		Network     string `json:"network"`
		Domain      string `json:"domain"`
		AbuserScore string `json:"abuser_score"`
	}
	if err := json.Unmarshal(raw.Company, &company); err != nil {
		_ = json.Unmarshal(raw.Company, &company.Name)
	}
	var asn struct {
		ASN     int    `json:"asn"`
		Org     string `json:"org"`
		Type    string `json:"type"`
		Route   string `json:"route"`
		Country string `json:"country"`
		Domain  string `json:"domain"`
	}
	if err := json.Unmarshal(raw.ASN, &asn); err == nil {
		if asn.ASN > 0 {
			info.ASN = fmt.Sprintf("AS%d", asn.ASN)
		}
		info.Org, info.Type, info.Network = asn.Org, asn.Type, asn.Route
		info.AsnDomain = asn.Domain
		if info.RegisteredCountry == "" {
			info.RegisteredCountry = strings.ToUpper(asn.Country)
		}
	} else {
		var s string
		_ = json.Unmarshal(raw.ASN, &s) // 形如 "AS2914 NTT America, Inc."
		if num, org, ok := strings.Cut(s, " "); ok {
			info.ASN, info.Org = num, org
		} else {
			info.ASN = s
		}
	}
	if info.Org == "" {
		info.Org = company.Name
	}
	info.Company = company.Name
	info.CompanyDomain = company.Domain
	if info.Network == "" {
		info.Network = company.Network
	}
	if info.Type == "" {
		info.Type = company.Type
	}
	// abuser_score 形如 "0.0039 (Low)"。字段缺失时不能当成 0 分风险。
	var present map[string]json.RawMessage
	_ = json.Unmarshal(b, &present)
	if _, ok := present["is_abuser"]; ok {
		info.AbuseKnown = true
	}
	if company.AbuserScore != "" {
		info.AbuseKnown = true
		_, _ = fmt.Sscanf(company.AbuserScore, "%f", &info.AbuseScore)
	}
	q := ScoreQuality(info)
	info.Quality = &q
	return info, nil
}

func has(set map[string]bool, code string) bool {
	return set[strings.ToUpper(code)]
}

// ScoreQuality 从 100 分扣减机房、代理、VPN、Tor 与滥用记录，并给出场景参考。
func ScoreQuality(info *IPInfo) IPQuality {
	if info.Type == "private" {
		return IPQuality{
			Score: 0, Risk: -1, RiskLabel: "无依据", Level: "bad", Label: "不适用", TypeLabel: "非公网地址",
			Factors: []QualityFactor{{Label: "非公网地址", Delta: -100, Detail: "内网、回环或运营商级 NAT 不能当作出口质量评估"}},
			Scenes:  []QualityScene{},
		}
	}
	score := 100
	var factors []QualityFactor
	deduct := func(n int, label, detail string) {
		score -= n
		factors = append(factors, QualityFactor{Label: label, Delta: -n, Detail: detail})
	}
	if info.IsTor {
		deduct(40, "Tor 出口", "出口落在 Tor 网络，多数平台会直接拦截")
	}
	switch {
	case info.AbuseKnown && (info.IsAbuser || info.AbuseScore >= 0.05):
		deduct(30, "滥用评分偏高", "ipapi.is 给出的公司滥用评分较高，没有黑名单或木马的分类明细")
	case info.AbuseKnown && info.AbuseScore >= 0.01:
		deduct(15, "存在滥用评分", "ipapi.is 滥用评分高于常见住宅网络")
	case info.AbuseKnown && info.AbuseScore >= 0.003:
		deduct(5, "少量滥用评分", "ipapi.is 有较低的滥用评分，没有攻击或端口扫描明细")
	}
	if info.IsDatacenter || strings.EqualFold(info.Type, "hosting") {
		deduct(25, "机房 IP", "数据中心地址更容易被识别为非住宅网络")
	}
	if info.IsProxy {
		deduct(20, "代理出口", "地址被标记为代理")
	}
	if info.IsVPN {
		deduct(15, "VPN 出口", "地址被标记为 VPN")
	}
	if score < 0 {
		score = 0
	}
	if factors == nil {
		factors = []QualityFactor{}
	}
	level, label := "bad", "风险"
	switch {
	case score >= 90:
		level, label = "good", "优秀"
	case score >= 70:
		level, label = "good", "良好"
	case score >= 50:
		level, label = "warn", "一般"
	}
	// 风险只看滥用评分。机房、VPN 已经体现在适用性评分里，不能倒推成“黑名单风险”。
	risk, riskLabel := -1, "无依据"
	if info.AbuseKnown {
		risk = int(math.Round(info.AbuseScore * 100))
		switch {
		case info.IsAbuser || info.AbuseScore >= 0.05:
			riskLabel = "高"
		case info.AbuseScore >= 0.01:
			riskLabel = "中"
		case info.AbuseScore >= 0.003:
			riskLabel = "低"
		default:
			riskLabel = "极低"
		}
	}
	clean := !info.IsTor && !info.IsAbuser && info.AbuseScore < 0.02
	residential := !info.IsDatacenter && !strings.EqualFold(info.Type, "hosting") && !info.IsVPN && !info.IsProxy
	aiRegion := has(map[string]bool{"US": true, "JP": true, "SG": true, "GB": true, "DE": true, "CA": true, "AU": true, "NL": true, "FR": true, "KR": true, "TW": true, "HK": true}, info.CountryCode)
	liveRegion := has(map[string]bool{"US": true, "JP": true, "GB": true, "DE": true, "KR": true, "TH": true, "ID": true, "BR": true, "VN": true, "MY": true, "SG": true, "TW": true, "HK": true}, info.CountryCode)
	scene := func(name, fit, detail string) QualityScene {
		return QualityScene{Name: name, Fit: fit, Detail: detail}
	}
	ai := scene("AI 工具", "bad", "滥用、Tor 或评分过低，不建议登录 AI 账号")
	if clean && residential && score >= 75 && aiRegion {
		ai = scene("AI 工具", "good", "住宅出口，且地区常见于 Claude、ChatGPT 等服务")
	} else if clean && score >= 55 && !info.IsTor {
		ai = scene("AI 工具", "warn", "可能可用，机房、VPN 或地区仍可能要求额外验证")
	}
	live := scene("TikTok", "bad", "机房或高风险出口容易被直播风控")
	if clean && residential && score >= 75 && liveRegion {
		live = scene("TikTok", "good", "住宅网络，地区也适合作为直播参考")
	} else if clean && residential && score >= 60 {
		live = scene("TikTok", "warn", "类型尚可，地区或评分一般，建议先小流量试播")
	}
	fb := scene("Facebook 广告", "bad", "代理、Tor 或高滥用记录不适合投放")
	if clean && residential && score >= 65 {
		fb = scene("Facebook 广告", "good", "未见明显代理或机房标记")
	} else if clean && score >= 50 && !info.IsTor {
		fb = scene("Facebook 广告", "warn", "可以访问，但长期投放仍有验证风险")
	}
	stream := scene("流媒体", "bad", "风险过高，不建议作为流媒体出口")
	if clean && score >= 70 && !info.IsTor {
		stream = scene("流媒体", "good", "评分足够，实际解锁以体检页实测为准")
	} else if score >= 45 && !info.IsTor {
		stream = scene("流媒体", "warn", "可能可用，解锁结果以实测为准")
	}
	recommend := clean && (info.IsResidential || residential) && score >= 80
	cautious := clean && score >= 55 && !info.IsTor
	pick := func(ok, mid bool, name, goodDetail, midDetail, badDetail string) QualityScene {
		switch {
		case ok:
			return scene(name, "good", goodDetail)
		case mid:
			return scene(name, "warn", midDetail)
		default:
			return scene(name, "bad", badDetail)
		}
	}
	scenes := []QualityScene{
		live, ai, fb, stream,
		pick(recommend, cautious, "社媒运营", "住宅出口，适合作为社媒运营参考", "可能可用，建议先小流量验证", "机房或高风险出口不适合养号"),
		pick(recommend, cautious, "跨境电商", "住宅出口，适合作为店铺环境参考", "可能可用，平台仍可能要求验证", "机房或高风险出口不适合店铺"),
		pick(recommend, cautious, "Google 广告", "未见明显代理或机房标记", "可能可用，投放前建议再实测", "不建议作为广告投放出口"),
		pick(recommend && liveRegion, cautious && residential, "地区解锁 / 内容访问", "地区与网络类型都比较常见", "可以访问，解锁以实测为准", "类型或地区不适合作为解锁出口"),
		pick(clean && score >= 70 && !info.IsTor, score >= 45 && !info.IsTor, "日常浏览", "适合日常浏览", "可以浏览，部分站点可能额外验证", "风险过高"),
		pick(score >= 60 && !info.IsTor, score >= 40, "线路测试", "可以用来测速和看线路", "能连通，但质量一般", "不适合作为测试出口"),
	}
	return IPQuality{Score: score, Risk: risk, RiskLabel: riskLabel, Level: level, Label: label, TypeLabel: ipTypeLabel(info), Factors: factors, Scenes: scenes}
}

func ipTypeLabel(info *IPInfo) string {
	switch {
	case info.IsTor:
		return "Tor"
	case info.IsVPN:
		return "VPN"
	case info.IsProxy:
		return "代理"
	case info.IsMobile:
		return "移动网络"
	case info.IsDatacenter || strings.EqualFold(info.Type, "hosting"):
		return "机房"
	case info.IsResidential || strings.EqualFold(info.Type, "isp"):
		return "家庭宽带"
	case strings.EqualFold(info.Type, "business"):
		return "企业"
	case strings.EqualFold(info.Type, "education"):
		return "教育网"
	default:
		if info.Type != "" {
			return info.Type
		}
		return "未知"
	}
}

// ===== NAT 类型检测（RFC 5389 STUN Binding）=====

type NATResult struct {
	Type      string   `json:"type"` // endpoint-independent / dependent / blocked / unsupported
	Label     string   `json:"label"`
	Mapped    []string `json:"mapped"`
	UDP       bool     `json:"udp"`
	LatencyMs int64    `json:"latencyMs"`
	Detail    string   `json:"detail,omitempty"`
}

var stunServers = []string{"stun.l.google.com:19302", "stun.cloudflare.com:3478", "stun.miwifi.com:3478"}

func handleNAT(w http.ResponseWriter, r *http.Request) {
	var req proxyRequest
	_ = json.NewDecoder(r.Body).Decode(&req)
	p, err := lookupProxy(req.Proxy)
	if err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 12*time.Second)
	defer cancel()
	writeJSON(w, http.StatusOK, DetectNAT(ctx, p))
}

// DetectNAT 通过同一 UDP 会话向多个 STUN 服务器发起绑定请求，比较映射地址判断 NAT 映射行为。
func DetectNAT(ctx context.Context, p C.Proxy) *NATResult {
	res := &NATResult{}
	if !p.SupportUDP() {
		res.Type, res.Label, res.Detail = "unsupported", "不支持 UDP", "该出口未开启 UDP 转发"
		return res
	}
	begin := time.Now()
	md := &C.Metadata{NetWork: C.UDP, Type: C.INNER}
	_ = md.SetRemoteAddress(stunServers[0])
	pc, err := p.ListenPacketContext(ctx, md)
	if err != nil {
		res.Type, res.Label, res.Detail = "blocked", "UDP 不可用", shortErr(err)
		return res
	}
	defer pc.Close()

	for _, server := range stunServers {
		addr, err := resolveUDP(ctx, pc, server)
		if err != nil {
			continue
		}
		mapped, err := stunBinding(pc, addr)
		if err != nil {
			continue
		}
		res.Mapped = append(res.Mapped, mapped.String())
	}
	res.LatencyMs = time.Since(begin).Milliseconds()
	res.Type, res.Label = ClassifyNAT(res.Mapped)
	res.UDP = len(res.Mapped) > 0
	return res
}

// ClassifyNAT 根据多个服务器看到的映射地址判断 NAT 映射类型。
func ClassifyNAT(mapped []string) (string, string) {
	switch len(mapped) {
	case 0:
		return "blocked", "UDP 被阻断"
	case 1:
		return "unknown", "仅 1 个服务器响应，无法判断"
	}
	for _, m := range mapped[1:] {
		if m != mapped[0] {
			return "dependent", "对称型 NAT（NAT4）"
		}
	}
	return "endpoint-independent", "锥型 NAT（NAT1~3，适合联机与语音）"
}

func resolveUDP(ctx context.Context, pc C.PacketConn, server string) (net.Addr, error) {
	host, _, err := net.SplitHostPort(server)
	if err != nil {
		return nil, err
	}
	md := &C.Metadata{NetWork: C.UDP, Type: C.INNER}
	_ = md.SetRemoteAddress(server)
	if err := pc.ResolveUDP(ctx, md); err != nil {
		return nil, err
	}
	if !md.DstIP.IsValid() {
		return nil, fmt.Errorf("无法解析 %s", host)
	}
	return net.UDPAddrFromAddrPort(netip.AddrPortFrom(md.DstIP, md.DstPort)), nil
}

const stunMagic = 0x2112A442

// BuildBindingRequest 构造 STUN Binding Request
func BuildBindingRequest() ([]byte, []byte) {
	msg := make([]byte, 20)
	binary.BigEndian.PutUint16(msg[0:], 0x0001)
	binary.BigEndian.PutUint16(msg[2:], 0)
	binary.BigEndian.PutUint32(msg[4:], stunMagic)
	_, _ = rand.Read(msg[8:20])
	return msg, msg[8:20]
}

// ParseBindingResponse 解析 XOR-MAPPED-ADDRESS / MAPPED-ADDRESS
func ParseBindingResponse(b, txID []byte) (netip.AddrPort, error) {
	if len(b) < 20 || binary.BigEndian.Uint16(b[0:]) != 0x0101 || binary.BigEndian.Uint32(b[4:]) != stunMagic {
		return netip.AddrPort{}, errors.New("不是有效的 STUN 响应")
	}
	if string(b[8:20]) != string(txID) {
		return netip.AddrPort{}, errors.New("事务 ID 不匹配")
	}
	length := int(binary.BigEndian.Uint16(b[2:]))
	if 20+length > len(b) {
		return netip.AddrPort{}, errors.New("STUN 响应长度错误")
	}
	attrs := b[20 : 20+length]
	var fallback netip.AddrPort
	for len(attrs) >= 4 {
		t := binary.BigEndian.Uint16(attrs[0:])
		l := int(binary.BigEndian.Uint16(attrs[2:]))
		if 4+l > len(attrs) {
			break
		}
		v := attrs[4 : 4+l]
		switch t {
		case 0x0020: // XOR-MAPPED-ADDRESS
			if ap, ok := decodeAddr(v, true, b[4:20]); ok {
				return ap, nil
			}
		case 0x0001: // MAPPED-ADDRESS
			if ap, ok := decodeAddr(v, false, nil); ok {
				fallback = ap
			}
		}
		attrs = attrs[4+(l+3)&^3:]
	}
	if fallback.IsValid() {
		return fallback, nil
	}
	return netip.AddrPort{}, errors.New("响应中没有映射地址")
}

func decodeAddr(v []byte, xor bool, key []byte) (netip.AddrPort, bool) {
	if len(v) < 8 {
		return netip.AddrPort{}, false
	}
	port := binary.BigEndian.Uint16(v[2:])
	ip := append([]byte(nil), v[4:]...)
	if xor {
		port ^= uint16(stunMagic >> 16)
		for i := range ip {
			ip[i] ^= key[i%len(key)]
		}
	}
	switch {
	case v[1] == 0x01 && len(ip) >= 4:
		return netip.AddrPortFrom(netip.AddrFrom4([4]byte(ip[:4])), port), true
	case v[1] == 0x02 && len(ip) >= 16:
		return netip.AddrPortFrom(netip.AddrFrom16([16]byte(ip[:16])), port), true
	}
	return netip.AddrPort{}, false
}

func stunBinding(pc net.PacketConn, addr net.Addr) (netip.AddrPort, error) {
	req, tx := BuildBindingRequest()
	buf := make([]byte, 1024)
	for attempt := 0; attempt < 2; attempt++ {
		if _, err := pc.WriteTo(req, addr); err != nil {
			return netip.AddrPort{}, err
		}
		_ = pc.SetReadDeadline(time.Now().Add(2 * time.Second))
		n, _, err := pc.ReadFrom(buf)
		if err != nil {
			continue
		}
		if ap, err := ParseBindingResponse(buf[:n], tx); err == nil {
			return ap, nil
		}
	}
	return netip.AddrPort{}, errors.New("STUN 无响应")
}
