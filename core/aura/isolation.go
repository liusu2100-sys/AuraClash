package aura

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/netip"
	"sync"
	"time"

	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/tunnel"
)

type isolationPin struct {
	Endpoint string `json:"endpoint"`
	Latency  int64  `json:"latency"`
}

// pinEndpoint 经指定节点完成一次访问，返回这次实际拨号的 IPv4:端口。
// 严格隔离只放行这个地址，所以不能用解析结果猜，要用真正连通的那一个。
func pinEndpoint(ctx context.Context, p C.Proxy, target string, timeout time.Duration) (*isolationPin, error) {
	if proxyNode([]string{p.Name()}, map[string]C.Proxy{p.Name(): p}) == "" {
		return nil, fmt.Errorf("NODE_UNSUPPORTED: 必须选择具体代理节点")
	}
	if !validConnectionURL(target) {
		return nil, fmt.Errorf("TARGET_INVALID: 检测地址必须为 HTTPS，本机测试地址除外")
	}
	var mu sync.Mutex
	var used []net.Conn
	dial := func(ctx context.Context, network, addr string) (net.Conn, error) {
		md := &C.Metadata{NetWork: C.TCP, Type: C.INNER}
		if err := md.SetRemoteAddress(addr); err != nil {
			return nil, err
		}
		conn, err := p.DialContext(ctx, md)
		if err != nil {
			return nil, err
		}
		if proxyNode([]string(conn.Chains()), tunnel.Proxies()) != p.Name() {
			_ = conn.Close()
			return nil, fmt.Errorf("没有走指定的节点")
		}
		mu.Lock()
		used = append(used, conn)
		mu.Unlock()
		return conn, nil
	}
	client := newClient(dial, timeout, false)
	defer client.CloseIdleConnections()
	req, err := http.NewRequestWithContext(ctx, http.MethodHead, target, nil)
	if err != nil {
		return nil, fmt.Errorf("TARGET_INVALID: 检测地址无效")
	}
	begin := time.Now()
	resp, err := client.Do(req)
	if err != nil {
		return nil, fmt.Errorf("NODE_UNREACHABLE: 节点连不通")
	}
	_ = resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return nil, fmt.Errorf("NODE_UNREACHABLE: 检测目标返回 HTTP %d", resp.StatusCode)
	}
	mu.Lock()
	defer mu.Unlock()
	if len(used) != 1 {
		return nil, fmt.Errorf("PATH_UNVERIFIED: 没能确认节点的拨号地址")
	}
	// gRPC 要等收到应答才知道远端地址，所以放到最后读
	remote := used[0].RemoteAddr()
	if remote == nil {
		return nil, fmt.Errorf("PATH_UNVERIFIED: 没能确认节点的拨号地址")
	}
	endpoint, err := netip.ParseAddrPort(remote.String())
	if err != nil || endpoint.Port() == 0 {
		return nil, fmt.Errorf("PATH_UNVERIFIED: 没能确认节点的拨号地址")
	}
	ip := endpoint.Addr().Unmap()
	if !ip.Is4() {
		return nil, fmt.Errorf("ENDPOINT_NOT_IPV4: 节点走的是 IPv6，隔离只支持 IPv4")
	}
	return &isolationPin{netip.AddrPortFrom(ip, endpoint.Port()).String(), max(1, time.Since(begin).Milliseconds())}, nil
}

func handleIsolationPin(w http.ResponseWriter, r *http.Request) {
	var req connectionRequest
	if json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192)).Decode(&req) != nil || req.Proxy == "" || len(req.Proxy) > 512 {
		writeError(w, http.StatusBadRequest, "NODE_UNSUPPORTED: 需要具体节点")
		return
	}
	p, err := lookupProxy(req.Proxy)
	if err != nil {
		writeError(w, http.StatusBadRequest, "NODE_NOT_FOUND: 节点不存在")
		return
	}
	timeout := time.Duration(req.Timeout) * time.Millisecond
	if timeout <= 0 || timeout > 10*time.Second {
		timeout = 8 * time.Second
	}
	ctx, cancel := context.WithTimeout(r.Context(), timeout)
	defer cancel()
	pin, err := pinEndpoint(ctx, p, req.URL, timeout)
	if err != nil {
		writeError(w, http.StatusBadGateway, err.Error())
		return
	}
	writeJSON(w, http.StatusOK, pin)
}
