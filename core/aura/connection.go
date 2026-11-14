package aura

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/url"
	"sync"
	"time"

	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/tunnel"
)

type connectionRequest struct {
	Proxy   string `json:"proxy"`
	URL     string `json:"url"`
	Timeout int    `json:"timeoutMs"`
}

type connectionResult struct {
	Node    string   `json:"node"`
	Chain   []string `json:"chain"`
	Latency int64    `json:"latencyMs"`
}

func validConnectionURL(raw string) bool {
	u, err := url.Parse(raw)
	if err != nil || u.Hostname() == "" || u.User != nil || u.Fragment != "" {
		return false
	}
	return u.Scheme == "https" || u.Scheme == "http" && (u.Hostname() == "localhost" || net.ParseIP(u.Hostname()) != nil && net.ParseIP(u.Hostname()).IsLoopback())
}

func proxyNode(chain []string, proxies map[string]C.Proxy) string {
	for _, name := range chain {
		p := proxies[name]
		if p == nil {
			continue
		}
		switch p.Type() {
		case C.Direct, C.Reject, C.RejectDrop, C.Compatible, C.Pass, C.PassRule, C.Rematch, C.Dns, C.Relay, C.Selector, C.URLTest, C.Fallback, C.LoadBalance:
			continue
		default:
			return name
		}
	}
	return ""
}

func checkConnection(ctx context.Context, p C.Proxy, target string, timeout time.Duration) (*connectionResult, error) {
	if !validConnectionURL(target) {
		return nil, fmt.Errorf("检测地址必须为 HTTPS，本机测试地址除外")
	}
	var mu sync.Mutex
	result := &connectionResult{}
	dial := func(ctx context.Context, network, addr string) (net.Conn, error) {
		md := &C.Metadata{NetWork: C.TCP, Type: C.INNER}
		if err := md.SetRemoteAddress(addr); err != nil {
			return nil, err
		}
		conn, err := p.DialContext(ctx, md)
		if err != nil {
			return nil, err
		}
		chain := []string(conn.Chains())
		node := proxyNode(chain, tunnel.Proxies())
		if node == "" {
			_ = conn.Close()
			return nil, fmt.Errorf("当前出口为直连、拒绝或没有可验证的代理节点")
		}
		mu.Lock()
		result.Node, result.Chain = node, chain
		mu.Unlock()
		return conn, nil
	}
	client := newClient(dial, timeout, false)
	defer client.CloseIdleConnections()
	req, err := http.NewRequestWithContext(ctx, http.MethodHead, target, nil)
	if err != nil {
		return nil, err
	}
	begin := time.Now()
	resp, err := client.Do(req)
	if err != nil {
		return nil, fmt.Errorf("节点链路检测失败: %s", shortErr(err))
	}
	_ = resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return nil, fmt.Errorf("检测目标返回 HTTP %d", resp.StatusCode)
	}
	mu.Lock()
	defer mu.Unlock()
	if result.Node == "" {
		return nil, fmt.Errorf("未验证到代理出口")
	}
	result.Latency = max(1, time.Since(begin).Milliseconds())
	return result, nil
}

func handleConnection(w http.ResponseWriter, r *http.Request) {
	var req connectionRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192)).Decode(&req); err != nil || req.Proxy == "" {
		writeError(w, http.StatusBadRequest, "需要有效的代理和检测地址")
		return
	}
	p, err := lookupProxy(req.Proxy)
	if err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	timeout := time.Duration(req.Timeout) * time.Millisecond
	if timeout <= 0 || timeout > 8*time.Second {
		timeout = 5 * time.Second
	}
	ctx, cancel := context.WithTimeout(r.Context(), timeout)
	defer cancel()
	result, err := checkConnection(ctx, p, req.URL, timeout)
	if err != nil {
		writeError(w, http.StatusBadGateway, err.Error())
		return
	}
	writeJSON(w, http.StatusOK, result)
}
