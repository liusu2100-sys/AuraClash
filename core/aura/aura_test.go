package aura

import (
	"encoding/binary"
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
}

func TestTraceField(t *testing.T) {
	if v := traceField("fl=1\nloc=JP\nip=1.2.3.4\n", "loc"); v != "JP" {
		t.Error(v)
	}
}

func TestParseIPAPIFreeTier(t *testing.T) {
	body := `{"ip":"192.220.15.56","company":"NTT America, Inc.","asn":"AS2914 NTT America, Inc.","city":"Los Angeles","country":"United States"}`
	info, err := ParseIPAPI([]byte(body))
	if err != nil {
		t.Fatal(err)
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
