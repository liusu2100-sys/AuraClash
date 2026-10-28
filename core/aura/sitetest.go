package aura

import (
	"context"
	"encoding/json"
	"net/http"
	"sync"
	"time"

	"github.com/metacubex/mihomo/tunnel"
)

type SiteTestRequest struct {
	URLs    []string `json:"urls"`
	Timeout int      `json:"timeoutMs"`
}

type SiteTestResult struct {
	URL    string `json:"url"`
	Delay  int64  `json:"delayMs"` // 0 表示失败
	Status int    `json:"status"`
	Outlet string `json:"outlet"` // 命中的策略组
	Error  string `json:"error,omitempty"`
}

// SiteTest 按当前分流规则选择出口，测量访问各网站的首包延迟。
func SiteTest(ctx context.Context, urls []string, timeout time.Duration) []SiteTestResult {
	out := make([]SiteTestResult, len(urls))
	var wg sync.WaitGroup
	for i, u := range urls {
		wg.Add(1)
		go func(i int, u string) {
			defer wg.Done()
			r := SiteTestResult{URL: u}
			defer func() { out[i] = r }()
			sim, err := Simulate(SimulateRequest{Target: u})
			if err != nil {
				r.Error = err.Error()
				return
			}
			if len(sim.Chain) == 0 {
				r.Error = "没有可用出口"
				return
			}
			r.Outlet = sim.Chain[0]
			p, ok := tunnel.Proxies()[sim.Chain[0]]
			if !ok {
				r.Error = "出口不存在"
				return
			}
			c := newClient(ProxyDialer(p), timeout, false)
			req, err := http.NewRequestWithContext(ctx, http.MethodHead, u, nil)
			if err != nil {
				r.Error = err.Error()
				return
			}
			req.Header.Set("User-Agent", probeUA)
			begin := time.Now()
			resp, err := c.Do(req)
			if err != nil {
				r.Error = shortErr(err)
				return
			}
			_ = resp.Body.Close()
			r.Delay = time.Since(begin).Milliseconds()
			if r.Delay == 0 {
				r.Delay = 1
			}
			r.Status = resp.StatusCode
		}(i, u)
	}
	wg.Wait()
	return out
}

func handleSiteTest(w http.ResponseWriter, r *http.Request) {
	var req SiteTestRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil || len(req.URLs) == 0 || len(req.URLs) > 50 {
		writeError(w, http.StatusBadRequest, "需要 1~50 个网址")
		return
	}
	timeout := time.Duration(req.Timeout) * time.Millisecond
	if timeout <= 0 {
		timeout = 5 * time.Second
	}
	ctx, cancel := context.WithTimeout(r.Context(), timeout+2*time.Second)
	defer cancel()
	writeJSON(w, http.StatusOK, SiteTest(ctx, req.URLs, timeout))
}
