package aura

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/metacubex/mihomo/adapter"
	"github.com/metacubex/mihomo/adapter/outbound"
	"github.com/metacubex/mihomo/adapter/outboundgroup"
	"github.com/metacubex/mihomo/adapter/provider"
	"github.com/metacubex/mihomo/component/resolver"
	C "github.com/metacubex/mihomo/constant"
	P "github.com/metacubex/mihomo/constant/provider"
	"github.com/metacubex/mihomo/tunnel"
)

// 本机 HTTP 代理，当作节点用
func connectProxy(t *testing.T, ln net.Listener) *net.TCPAddr {
	t.Helper()
	server := httptest.NewUnstartedServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodConnect {
			w.WriteHeader(http.StatusMethodNotAllowed)
			return
		}
		up, err := net.DialTimeout("tcp", r.Host, time.Second)
		if err != nil {
			w.WriteHeader(http.StatusBadGateway)
			return
		}
		down, buf, err := w.(http.Hijacker).Hijack()
		if err != nil {
			_ = up.Close()
			return
		}
		_, _ = down.Write([]byte("HTTP/1.1 200 OK\r\n\r\n"))
		go func() { _, _ = io.Copy(up, buf); _ = up.Close() }()
		go func() { _, _ = io.Copy(down, up); _ = down.Close() }()
	}))
	if ln != nil {
		_ = server.Listener.Close()
		server.Listener = ln
	}
	server.Start()
	t.Cleanup(server.Close)
	return server.Listener.Addr().(*net.TCPAddr)
}

func useProxies(t *testing.T, proxies map[string]C.Proxy) {
	t.Helper()
	oldProxies, oldProviders := tunnel.Proxies(), tunnel.Providers()
	t.Cleanup(func() { tunnel.UpdateProxies(oldProxies, oldProviders) })
	tunnel.UpdateProxies(proxies, nil)
}

func httpNode(t *testing.T, name string, addr *net.TCPAddr) C.Proxy {
	t.Helper()
	node, err := outbound.NewHttp(outbound.HttpOption{Name: name, Server: addr.IP.String(), Port: addr.Port})
	if err != nil {
		t.Fatal(err)
	}
	return adapter.NewProxy(node)
}

func target(t *testing.T, status int) string {
	t.Helper()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(status) }))
	t.Cleanup(server.Close)
	return server.URL
}

func TestIsolationPinReturnsTheAddressActuallyDialled(t *testing.T) {
	addr := connectProxy(t, nil)
	useProxies(t, map[string]C.Proxy{"node": httpNode(t, "node", addr)})
	handler := NewHandler("")
	body, _ := json.Marshal(map[string]any{"proxy": "node", "url": target(t, http.StatusNoContent), "timeoutMs": 2000})
	w := httptest.NewRecorder()
	handler.ServeHTTP(w, httptest.NewRequest(http.MethodPost, "/aura/isolation/pin", bytes.NewReader(body)))
	if w.Code != http.StatusOK {
		t.Fatal(w.Code, w.Body.String())
	}
	var pin isolationPin
	if err := json.Unmarshal(w.Body.Bytes(), &pin); err != nil || pin.Endpoint != "127.0.0.1:"+strconv.Itoa(addr.Port) || pin.Latency < 1 {
		t.Fatal(pin, err)
	}
}

func TestIsolationPinNeedsAWorkingConcreteNode(t *testing.T) {
	addr := connectProxy(t, nil)
	node := httpNode(t, "node", addr)
	direct := adapter.NewProxy(outbound.NewDirect())
	pd, err := provider.NewCompatibleProvider("auto", []C.Proxy{node}, provider.NewHealthCheck([]C.Proxy{node}, "", 1000, 0, true, nil))
	if err != nil {
		t.Fatal(err)
	}
	selector, err := outboundgroup.NewSelector(outboundgroup.GroupCommonOption{Name: "auto"}, outboundgroup.SelectorOption{}, direct, []P.ProxyProvider{pd})
	if err != nil {
		t.Fatal(err)
	}
	group := adapter.NewProxy(selector)
	useProxies(t, map[string]C.Proxy{"node": node, "DIRECT": direct, "auto": group})
	ok, broken := target(t, http.StatusNoContent), target(t, http.StatusInternalServerError)
	for name, c := range map[string]struct {
		proxy C.Proxy
		url   string
		code  string
	}{
		"直连":     {direct, ok, "NODE_UNSUPPORTED"},
		"分组":     {group, ok, "NODE_UNSUPPORTED"},
		"外部明文目标": {node, "http://example.com/", "TARGET_INVALID"},
		"目标报错":   {node, broken, "NODE_UNREACHABLE"},
		"节点不通":   {httpNode(t, "dead", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 1}), ok, "NODE_UNREACHABLE"},
	} {
		if _, err := pinEndpoint(context.Background(), c.proxy, c.url, time.Second); err == nil || !strings.HasPrefix(err.Error(), c.code+":") {
			t.Fatal(name, err)
		}
	}
	// 错误信息里不带节点地址
	_, err = pinEndpoint(context.Background(), httpNode(t, "dead", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 1}), ok, time.Second)
	if err == nil || strings.Contains(err.Error(), "127.0.0.1") {
		t.Fatal(err)
	}
}

func TestIsolationPinRejectsIPv6(t *testing.T) {
	ln, err := net.Listen("tcp6", "[::1]:0")
	if err != nil {
		t.Skip("这台机器没有 IPv6")
	}
	old := resolver.DisableIPv6
	t.Cleanup(func() { resolver.DisableIPv6 = old })
	resolver.DisableIPv6 = false
	node := httpNode(t, "six", connectProxy(t, ln))
	useProxies(t, map[string]C.Proxy{"six": node})
	if _, err := pinEndpoint(context.Background(), node, target(t, http.StatusNoContent), time.Second); err == nil || !strings.HasPrefix(err.Error(), "ENDPOINT_NOT_IPV4:") {
		t.Fatal(err)
	}
}
