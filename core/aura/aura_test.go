package aura

import (
	"encoding/binary"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"testing"
)

func TestParseTarget(t *testing.T) {
	cases := []struct {
		in   string
		host string
		ip   string
		port uint16
	}{
		{"https://claude.ai/chats", "claude.ai", "", 443},
		{"http://example.com/a?b", "example.com", "", 80},
		{"Example.COM:8443", "example.com", "", 8443},
		{"github.com/path", "github.com", "", 443},
		{"1.1.1.1", "", "1.1.1.1", 443},
		{"[2606:4700::1111]:53", "", "2606:4700::1111", 53},
		{"2606:4700::1111", "", "2606:4700::1111", 443},
	}
	for _, c := range cases {
		host, ip, port, err := ParseTarget(c.in)
		if err != nil {
			t.Fatalf("%s: %v", c.in, err)
		}
		gotIP := ""
		if ip.IsValid() {
			gotIP = ip.String()
		}
		if host != c.host || gotIP != c.ip || port != c.port {
			t.Errorf("%s => (%q,%q,%d)，期望 (%q,%q,%d)", c.in, host, gotIP, port, c.host, c.ip, c.port)
		}
	}
	if _, _, _, err := ParseTarget("  "); err == nil {
		t.Error("空目标应报错")
	}
}

func TestStunRoundTrip(t *testing.T) {
	req, tx := BuildBindingRequest()
	if binary.BigEndian.Uint16(req) != 0x0001 || len(req) != 20 {
		t.Fatal("请求格式错误")
	}
	want := netip.MustParseAddrPort("203.0.113.7:54321")
	resp := make([]byte, 20+12)
	binary.BigEndian.PutUint16(resp[0:], 0x0101)
	binary.BigEndian.PutUint16(resp[2:], 12)
	binary.BigEndian.PutUint32(resp[4:], stunMagic)
	copy(resp[8:20], tx)
	binary.BigEndian.PutUint16(resp[20:], 0x0020)
	binary.BigEndian.PutUint16(resp[22:], 8)
	resp[25] = 0x01
	binary.BigEndian.PutUint16(resp[26:], want.Port()^uint16(stunMagic>>16))
	ip := want.Addr().As4()
	for i := range ip {
		ip[i] ^= resp[4+i]
	}
	copy(resp[28:], ip[:])

	got, err := ParseBindingResponse(resp, tx)
	if err != nil || got != want {
		t.Fatalf("解析得到 %v, %v", got, err)
	}
	other := append([]byte(nil), tx...)
	other[0] ^= 0xff
	if _, err := ParseBindingResponse(resp, other); err == nil {
		t.Error("事务 ID 不匹配时应报错")
	}
}

func TestClassifyNAT(t *testing.T) {
	if typ, _ := ClassifyNAT(nil); typ != "blocked" {
		t.Error(typ)
	}
	if typ, _ := ClassifyNAT([]string{"1.1.1.1:1", "1.1.1.1:1"}); typ != "endpoint-independent" {
		t.Error(typ)
	}
	if typ, _ := ClassifyNAT([]string{"1.1.1.1:1", "1.1.1.1:2"}); typ != "dependent" {
		t.Error(typ)
	}
}

func TestParseIPAPI(t *testing.T) {
	body := `{"ip":"8.8.8.8","is_datacenter":true,"is_proxy":false,"is_vpn":false,
	"company":{"name":"Google LLC","type":"hosting","abuser_score":"0.0039 (Low)"},
	"asn":{"asn":15169,"org":"Google LLC","type":"hosting"},
	"location":{"country":"United States","country_code":"US","city":"Mountain View"}}`
	info, err := ParseIPAPI([]byte(body))
	if err != nil {
		t.Fatal(err)
	}
	if info.ASN != "AS15169" || info.CountryCode != "US" || !info.IsDatacenter || info.AbuseScore < 0.003 || info.AbuseScore > 0.004 {
		t.Errorf("解析结果不符: %+v", info)
	}
	if !info.AbuseKnown {
		t.Fatal("有 abuser_score 时应标记为有滥用依据")
	}
	if info.Quality == nil || info.Quality.Score != 70 || info.Quality.Label != "良好" || info.Quality.TypeLabel != "机房" {
		t.Errorf("质量评分不符: %+v", info.Quality)
	}
}

func TestScoreResidential(t *testing.T) {
	body := `{"ip":"203.0.113.10","is_datacenter":false,"is_proxy":false,"is_vpn":false,"is_mobile":false,
	"company":{"name":"AT&T Services","type":"isp","network":"203.0.113.0/24","abuser_score":"0.0008 (Very Low)"},
	"asn":{"asn":7018,"org":"AT&T Services, Inc.","type":"isp","route":"203.0.113.0/24"},
	"location":{"country":"United States","country_code":"US","city":"Dallas","latitude":32.78,"longitude":-96.8},"rir":"ARIN"}`
	info, err := ParseIPAPI([]byte(body))
	if err != nil {
		t.Fatal(err)
	}
	if info.Quality == nil || info.Quality.Score != 100 || info.Quality.Label != "优秀" || info.Quality.Risk != 0 || info.Quality.RiskLabel != "极低" || info.Network != "203.0.113.0/24" || info.RIR != "ARIN" {
		t.Fatalf("住宅评分不符: %+v quality=%+v", info, info.Quality)
	}
	var ai string
	for _, s := range info.Quality.Scenes {
		if s.Name == "AI 工具" {
			ai = s.Fit
		}
	}
	if ai != "good" {
		t.Errorf("AI 场景应为推荐，得到 %s", ai)
	}
	if !publicIP(netip.MustParseAddr("1.1.1.1")) {
		t.Error("1.1.1.1 应为公网")
	}
	if publicIP(netip.MustParseAddr("100.64.0.1")) || publicIP(netip.MustParseAddr("192.168.1.1")) || publicIP(netip.MustParseAddr("127.0.0.1")) {
		t.Error("内网地址被当成公网")
	}
	if q := nonPublicInfo("192.168.1.1").Quality; q == nil || q.Label != "不适用" || q.Score != 0 {
		t.Errorf("非公网结果不符: %+v", q)
	}
}

func TestApplyRDAP(t *testing.T) {
	info := &IPInfo{IP: "203.0.113.45", CountryCode: "CN"}
	body := `{"country":"CN","port43":"whois.apnic.net","cidr0_cidrs":[{"v4prefix":"203.0.113.0","length":24}]}`
	if !applyRDAP(info, []byte(body)) {
		t.Fatal("解析失败")
	}
	finishQuality(info)
	if info.RegisteredCountry != "CN" || info.RIR != "APNIC" || info.Network != "203.0.113.0/24" || !info.IsNative || !info.IsResidential {
		t.Fatalf("注册信息不符: %+v", info)
	}
	if info.Quality == nil || info.Quality.TypeLabel != "家庭宽带" {
		t.Fatalf("类型不符: %+v", info.Quality)
	}
}

func TestApplyIPAPIComMarksHosting(t *testing.T) {
	info, err := ParseIPAPI([]byte(`{"ip":"1.1.1.1","company":"Cloudflare","asn":"AS13335 Cloudflare, Inc.","city":"Brisbane","country":"Australia"}`))
	if err != nil {
		t.Fatal(err)
	}
	body := `{"status":"success","country":"Australia","countryCode":"AU","city":"South Brisbane","lat":-27.47,"lon":153.01,"isp":"Cloudflare, Inc","org":"APNIC and Cloudflare DNS Resolver project","as":"AS13335 Cloudflare, Inc.","mobile":false,"proxy":false,"hosting":true}`
	if !applyIPAPICom(info, []byte(body)) {
		t.Fatal("解析失败")
	}
	q := ScoreQuality(info)
	info.Quality = &q
	if !info.IsDatacenter || info.CountryCode != "AU" || info.Quality.TypeLabel != "机房" || info.Quality.Score != 75 {
		t.Fatalf("机房补全不符: %+v quality=%+v", info, info.Quality)
	}
}

func TestTraceField(t *testing.T) {
	if v := traceField("fl=1\nloc=JP\nip=1.2.3.4\n", "loc"); v != "JP" {
		t.Error(v)
	}
}

func TestParseIPAPIFreeTier(t *testing.T) {
	body := `{"ip":"198.51.100.56","company":"NTT America, Inc.","asn":"AS2914 NTT America, Inc.","city":"Los Angeles","country":"United States"}`
	info, err := ParseIPAPI([]byte(body))
	if err != nil {
		t.Fatal(err)
	}
	if info.AbuseKnown || (info.Quality != nil && info.Quality.Risk != -1) {
		t.Fatalf("免费档没有滥用字段，不能给出风险值: known=%v quality=%+v", info.AbuseKnown, info.Quality)
	}
	if info.ASN != "AS2914" || info.Org != "NTT America, Inc." || info.Country != "United States" {
		t.Errorf("解析结果不符: %+v", info)
	}
}

func TestClassifyAI(t *testing.T) {
	if s, _ := ClassifyClaude(401, `{"error":{"type":"authentication_error"}}`); s != StatusOK {
		t.Error(s)
	}
	if s, _ := ClassifyClaude(403, `{"error":{"type":"forbidden","message":"Request not allowed"}}`); s != StatusBlocked {
		t.Error(s)
	}
	if s, _ := ClassifyGemini(400, `"reason": "API_KEY_INVALID"`); s != StatusOK {
		t.Error(s)
	}
	if s, _ := ClassifyGemini(400, `User location is not supported for the API use.`); s != StatusBlocked {
		t.Error(s)
	}
}

func TestShutdownEndpointRequiresSecret(t *testing.T) {
	h := NewHandler("s3cret")
	for len(ShutdownRequested) > 0 {
		<-ShutdownRequested
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodPost, "/aura/shutdown", nil))
	if rec.Code != http.StatusUnauthorized || len(ShutdownRequested) != 0 {
		t.Fatalf("未鉴权不应触发退出：%d", rec.Code)
	}
	req := httptest.NewRequest(http.MethodPost, "/aura/shutdown", nil)
	req.Header.Set("Authorization", "Bearer s3cret")
	for range 2 { // 重复请求不能阻塞
		rec = httptest.NewRecorder()
		h.ServeHTTP(rec, req)
		if rec.Code != http.StatusNoContent {
			t.Fatalf("状态码 %d", rec.Code)
		}
	}
	if len(ShutdownRequested) != 1 {
		t.Fatal("未触发退出")
	}
	<-ShutdownRequested
}
