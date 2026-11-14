package aura

import (
	"context"
	"github.com/metacubex/mihomo/adapter"
	"github.com/metacubex/mihomo/adapter/outbound"
	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/tunnel"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
	"time"
)

func TestDirectReachabilityDoesNotProveProxyConnection(t *testing.T) {
	oldProxies, oldProviders := tunnel.Proxies(), tunnel.Providers()
	t.Cleanup(func() { tunnel.UpdateProxies(oldProxies, oldProviders) })
	direct := adapter.NewProxy(outbound.NewDirect())
	tunnel.UpdateProxies(map[string]C.Proxy{"DIRECT": direct}, nil)
	var hits atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { hits.Add(1); w.WriteHeader(http.StatusNoContent) }))
	defer server.Close()
	if _, err := checkConnection(context.Background(), direct, server.URL, time.Second); err == nil {
		t.Fatal("direct route must not appear connected")
	}
	if hits.Load() != 0 {
		t.Fatal("direct route must be rejected before sending HTTP traffic")
	}
}

func TestConnectionTargetValidation(t *testing.T) {
	for _, target := range []string{"https://example.com/check", "http://127.0.0.1:1234/check", "http://[::1]/check"} {
		if !validConnectionURL(target) {
			t.Fatal(target)
		}
	}
	for _, target := range []string{"http://example.com", "ftp://example.com", "https://user:pass@example.com", "https://example.com/#fragment", "not a url"} {
		if validConnectionURL(target) {
			t.Fatal(target)
		}
	}
	if proxyNode([]string{"DIRECT", "REJECT"}, nil) != "" {
		t.Fatal("built-ins cannot prove proxy connectivity")
	}
}
