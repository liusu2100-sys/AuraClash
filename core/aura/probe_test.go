package aura

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/metacubex/mihomo/adapter"
	"github.com/metacubex/mihomo/adapter/outbound"
	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/tunnel"
)

func TestProbeMixedValidAndMissingNames(t *testing.T) {
	oldProxies, oldProviders := tunnel.Proxies(), tunnel.Providers()
	t.Cleanup(func() { tunnel.UpdateProxies(oldProxies, oldProviders) })
	proxies := make(map[string]C.Proxy)
	names := make([]string, 0, 128)
	for i := range 64 {
		name := fmt.Sprintf("valid-%d", i)
		proxies[name] = adapter.NewProxy(outbound.NewDirect())
		names = append(names, name, fmt.Sprintf("missing-%d", i))
	}
	tunnel.UpdateProxies(proxies, nil)
	// 未知服务不会拨号；通过真实 handler 覆盖有效与失效名称交错的并发路径。
	for range 12 {
		body, _ := json.Marshal(ProbeRequest{Proxies: names, Services: []string{"unknown-test-service"}})
		req := httptest.NewRequest(http.MethodPost, "/aura/probe", bytes.NewReader(body))
		req.Header.Set("Authorization", "Bearer test-secret")
		rec := httptest.NewRecorder()
		NewHandler("test-secret").ServeHTTP(rec, req)
		var got map[string][]ProbeResult
		if rec.Code != http.StatusOK || json.Unmarshal(rec.Body.Bytes(), &got) != nil || len(got) != 128 {
			t.Fatalf("探测结果不完整：HTTP %d，%s", rec.Code, rec.Body.String())
		}
		if got["valid-0"][0].Detail != "未知服务" || got["missing-0"][0].Detail != "代理不存在" {
			t.Fatalf("有效与失效代理的错误分类不正确：%+v", got)
		}
	}
}

func TestProbeRejectsUnboundedInput(t *testing.T) {
	for _, body := range []string{
		`{"proxies":[]}`,
		`{"proxies":[` + strings.Repeat(`"A",`, 128) + `"A"]}`,
		`{"proxies":["A"],"services":[` + strings.Repeat(`"x",`, 16) + `"x"]}`,
		`{"proxies":["A"],"timeoutMs":15001}`,
		`{"proxies":["A"],"timeoutMs":-1}`,
		`{"proxies":["A"]} {"extra":true}`,
		`{"proxies":["A"]}` + strings.Repeat(" ", 65*1024),
		`{"proxies":["` + strings.Repeat("x", 65*1024) + `"]}`,
	} {
		rec := httptest.NewRecorder()
		handleProbe(rec, httptest.NewRequest(http.MethodPost, "/aura/probe", strings.NewReader(body)))
		if rec.Code != http.StatusBadRequest {
			t.Fatalf("应拒绝超限输入，实际 HTTP %d", rec.Code)
		}
	}
}

func TestProbeCancellation(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	req := httptest.NewRequest(http.MethodPost, "/aura/probe", strings.NewReader(`{"proxies":["missing"]}`)).WithContext(ctx)
	rec := httptest.NewRecorder()
	handleProbe(rec, req)
	if rec.Code != http.StatusRequestTimeout {
		t.Fatalf("取消请求不应显示成功：HTTP %d", rec.Code)
	}
}
