package aura

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/netip"
	"slices"
	"sync"
	"time"

	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/tunnel"
)

type egressEvidence struct {
	IP      string `json:"ip"`
	Country string `json:"country"`
	Source  string `json:"source"`
}

type protectionProof struct {
	IP       string   `json:"ip"`
	Country  string   `json:"country"`
	Sources  []string `json:"sources"`
	Chain    []string `json:"chain"`
	Endpoint string   `json:"endpoint"`
}

func protectedPublicIP(ip netip.Addr) bool {
	ip = ip.Unmap()
	if !publicIP(ip) || !ip.IsGlobalUnicast() {
		return false
	}
	for _, prefix := range []string{"0.0.0.0/8", "192.0.0.0/24", "192.0.2.0/24", "198.18.0.0/15", "198.51.100.0/24", "203.0.113.0/24", "240.0.0.0/4", "2001:db8::/32"} {
		if netip.MustParsePrefix(prefix).Contains(ip) {
			return false
		}
	}
	return true
}

func approveEgress(a, b egressEvidence) error {
	ip, err := netip.ParseAddr(a.IP)
	if err != nil || !protectedPublicIP(ip) {
		return fmt.Errorf("COUNTRY_UNKNOWN: 出口不是可核验的公网地址")
	}
	other, err := netip.ParseAddr(b.IP)
	if err != nil || ip.Unmap() != other.Unmap() || a.Source == b.Source || a.Source == "" || b.Source == "" {
		return fmt.Errorf("EVIDENCE_CONFLICT: 两个来源未确认同一个出口")
	}
	if a.Country != "US" || b.Country != "US" {
		return fmt.Errorf("COUNTRY_MISMATCH: 两个来源均须确认美国出口")
	}
	return nil
}

func verifyProtectedEgress(ctx context.Context, p C.Proxy) (*protectionProof, error) {
	if proxyNode([]string{p.Name()}, map[string]C.Proxy{p.Name(): p}) == "" {
		return nil, fmt.Errorf("NODE_UNSUPPORTED: 必须选择具体代理节点")
	}
	var mu sync.Mutex
	var chain []string
	var dialEndpoint string
	dial := func(ctx context.Context, network, addr string) (net.Conn, error) {
		md := &C.Metadata{NetWork: C.TCP, Type: C.INNER}
		if err := md.SetRemoteAddress(addr); err != nil {
			return nil, err
		}
		conn, err := p.DialContext(ctx, md)
		if err != nil {
			return nil, fmt.Errorf("NODE_UNREACHABLE: 节点拨号失败")
		}
		current := []string(conn.Chains())
		host, _, err := net.SplitHostPort(conn.RemoteAddr().String())
		endpoint, parseErr := netip.ParseAddr(host)
		if err != nil || parseErr != nil || !protectedPublicIP(endpoint) || proxyNode(current, tunnel.Proxies()) != p.Name() {
			_ = conn.Close()
			return nil, fmt.Errorf("PATH_UNVERIFIED: 未确认具体节点和公网拨号上游")
		}
		mu.Lock()
		defer mu.Unlock()
		if dialEndpoint != "" && dialEndpoint != conn.RemoteAddr().String() {
			_ = conn.Close()
			return nil, fmt.Errorf("NODE_ENDPOINT_CHANGED: 两次核验的拨号上游不同")
		}
		dialEndpoint = conn.RemoteAddr().String()
		if len(chain) > 0 && !slices.Equal(chain, current) {
			_ = conn.Close()
			return nil, fmt.Errorf("NODE_IDENTITY_CHANGED: 两次请求的节点链路不同")
		}
		chain = current
		return conn, nil
	}
	client := newClient(dial, 8*time.Second, false)
	defer client.CloseIdleConnections()
	first, err := fetch(ctx, client, "https://www.cloudflare.com/cdn-cgi/trace", nil)
	if err != nil || first.status != http.StatusOK {
		return nil, fmt.Errorf("COUNTRY_UNKNOWN: Cloudflare 出口核验失败")
	}
	second, err := fetch(ctx, client, "https://ipapi.co/json/", nil)
	if err != nil || second.status != http.StatusOK {
		return nil, fmt.Errorf("COUNTRY_UNKNOWN: ipapi 出口核验失败")
	}
	var location struct {
		IP      string `json:"ip"`
		Country string `json:"country_code"`
		Error   bool   `json:"error"`
	}
	if json.Unmarshal([]byte(second.body), &location) != nil || location.Error {
		return nil, fmt.Errorf("COUNTRY_UNKNOWN: 出口核验数据无效")
	}
	a := egressEvidence{traceField(first.body, "ip"), traceField(first.body, "loc"), "cloudflare"}
	b := egressEvidence{location.IP, location.Country, "ipapi"}
	if err := approveEgress(a, b); err != nil {
		return nil, err
	}
	mu.Lock()
	defer mu.Unlock()
	if len(chain) == 0 {
		return nil, fmt.Errorf("PATH_UNVERIFIED: 未确认实际代理路径")
	}
	return &protectionProof{a.IP, "US", []string{a.Source, b.Source}, chain, dialEndpoint}, nil
}

func handleProtectionVerify(w http.ResponseWriter, r *http.Request) {
	var req struct {
		Proxy string `json:"proxy"`
	}
	if json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&req) != nil || req.Proxy == "" || len(req.Proxy) > 512 {
		writeError(w, http.StatusBadRequest, "INVALID_NODE: 需要具体节点")
		return
	}
	p, err := lookupProxy(req.Proxy)
	if err != nil {
		writeError(w, http.StatusBadRequest, "NODE_NOT_FOUND: 节点不存在")
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 18*time.Second)
	defer cancel()
	proof, err := verifyProtectedEgress(ctx, p)
	if err != nil {
		writeError(w, http.StatusBadGateway, err.Error())
		return
	}
	writeJSON(w, http.StatusOK, proof)
}
