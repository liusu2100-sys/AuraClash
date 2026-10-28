package aura

import (
	"context"
	"crypto/rand"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"net/netip"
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

// IPInfo 出口 IP 画像
type IPInfo struct {
	IP           string  `json:"ip"`
	Country      string  `json:"country"`
	CountryCode  string  `json:"countryCode"`
	City         string  `json:"city"`
	ASN          string  `json:"asn"`
	Org          string  `json:"org"`
	Type         string  `json:"type"` // isp / hosting / business / education
	IsDatacenter bool    `json:"isDatacenter"`
	IsProxy      bool    `json:"isProxy"`
	IsVPN        bool    `json:"isVpn"`
	AbuseScore   float64 `json:"abuseScore"` // 0~1，越低越干净
	Latency      int64   `json:"latencyMs"`
}

func handleIPInfo(w http.ResponseWriter, r *http.Request) {
	var req proxyRequest
	_ = json.NewDecoder(r.Body).Decode(&req)
	p, err := lookupProxy(req.Proxy)
	if err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
	defer cancel()
	begin := time.Now()
	info, err := QueryIPInfo(ctx, ProxyDialer(p))
	if err != nil {
		writeError(w, http.StatusBadGateway, shortErr(err))
		return
	}
	info.Latency = time.Since(begin).Milliseconds()
	writeJSON(w, http.StatusOK, info)
}

// QueryIPInfo 通过 ipapi.is（免费、无需密钥）查询出口画像。
func QueryIPInfo(ctx context.Context, dial Dialer) (*IPInfo, error) {
	f, err := fetch(ctx, newClient(dial, 8*time.Second, true), "https://api.ipapi.is/", nil)
	if err != nil {
		return nil, err
	}
	if f.status != 200 {
		return nil, fmt.Errorf("ipapi.is 返回 HTTP %d", f.status)
	}
	return ParseIPAPI([]byte(f.body))
}

// ParseIPAPI 解析 ipapi.is 的响应，兼容完整格式与免费精简格式（company/asn 为字符串）。
func ParseIPAPI(b []byte) (*IPInfo, error) {
	var raw struct {
		IP           string          `json:"ip"`
		IsDatacenter bool            `json:"is_datacenter"`
		IsProxy      bool            `json:"is_proxy"`
		IsVPN        bool            `json:"is_vpn"`
		Company      json.RawMessage `json:"company"`
		ASN          json.RawMessage `json:"asn"`
		Location     struct {
			Country     string `json:"country"`
			CountryCode string `json:"country_code"`
			City        string `json:"city"`
		} `json:"location"`
		Country string `json:"country"`
		City    string `json:"city"`
	}
	if err := json.Unmarshal(b, &raw); err != nil {
		return nil, err
	}
	info := &IPInfo{IP: raw.IP, Country: raw.Location.Country, CountryCode: raw.Location.CountryCode, City: raw.Location.City,
		IsDatacenter: raw.IsDatacenter, IsProxy: raw.IsProxy, IsVPN: raw.IsVPN}
	if info.Country == "" {
		info.Country, info.City = raw.Country, raw.City
	}

	var company struct {
		Name        string `json:"name"`
		Type        string `json:"type"`
		AbuserScore string `json:"abuser_score"`
	}
	if err := json.Unmarshal(raw.Company, &company); err != nil {
		_ = json.Unmarshal(raw.Company, &company.Name)
	}
	var asn struct {
		ASN  int    `json:"asn"`
		Org  string `json:"org"`
		Type string `json:"type"`
	}
	if err := json.Unmarshal(raw.ASN, &asn); err == nil {
		if asn.ASN > 0 {
			info.ASN = fmt.Sprintf("AS%d", asn.ASN)
		}
		info.Org, info.Type = asn.Org, asn.Type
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
	if info.Type == "" {
		info.Type = company.Type
	}
	// abuser_score 形如 "0.0039 (Low)"
	_, _ = fmt.Sscanf(company.AbuserScore, "%f", &info.AbuseScore)
	return info, nil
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
