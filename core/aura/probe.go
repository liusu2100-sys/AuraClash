package aura

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"regexp"
	"strings"
	"sync"
	"time"

	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/tunnel"
)

const probeUA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36"

// ProbeStatus 解锁探测结果
type ProbeStatus string

const (
	StatusOK      ProbeStatus = "ok"
	StatusPartial ProbeStatus = "partial"
	StatusBlocked ProbeStatus = "blocked"
	StatusError   ProbeStatus = "error"
)

type ProbeResult struct {
	Service string      `json:"service"`
	Status  ProbeStatus `json:"status"`
	Region  string      `json:"region,omitempty"`
	Detail  string      `json:"detail,omitempty"`
	Latency int64       `json:"latencyMs"`
}

type ProbeRequest struct {
	Proxies  []string `json:"proxies"`
	Services []string `json:"services"` // 为空表示全部
	Timeout  int      `json:"timeoutMs"`
}

// Dialer 抽象出“经由某个出口建立 TCP 连接”，便于测试替换。
type Dialer func(ctx context.Context, network, addr string) (net.Conn, error)

// ProxyDialer 返回经由指定 mihomo 代理/策略组的拨号函数。
func ProxyDialer(p C.Proxy) Dialer {
	return func(ctx context.Context, network, addr string) (net.Conn, error) {
		md := &C.Metadata{NetWork: C.TCP, Type: C.INNER}
		if err := md.SetRemoteAddress(addr); err != nil {
			return nil, err
		}
		return p.DialContext(ctx, md)
	}
}

func newClient(dial Dialer, timeout time.Duration, follow bool) *http.Client {
	tr := &http.Transport{
		DialContext:         dial,
		TLSClientConfig:     &tls.Config{},
		TLSHandshakeTimeout: timeout,
		DisableKeepAlives:   true,
		ForceAttemptHTTP2:   true,
	}
	c := &http.Client{Transport: tr, Timeout: timeout}
	if !follow {
		c.CheckRedirect = func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }
	}
	return c
}

type fetched struct {
	status   int
	body     string
	finalURL string
	location string
}

func fetch(ctx context.Context, c *http.Client, url string, header map[string]string) (*fetched, error) {
	return send(ctx, c, http.MethodGet, url, "", header)
}

func send(ctx context.Context, c *http.Client, method, url, body string, header map[string]string) (*fetched, error) {
	var rd io.Reader
	if body != "" {
		rd = strings.NewReader(body)
	}
	req, err := http.NewRequestWithContext(ctx, method, url, rd)
	if err != nil {
		return nil, err
	}
	req.Header.Set("User-Agent", probeUA)
	req.Header.Set("Accept-Language", "en-US,en;q=0.9")
	for k, v := range header {
		req.Header.Set(k, v)
	}
	resp, err := c.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close()
	b, _ := io.ReadAll(io.LimitReader(resp.Body, 512*1024))
	return &fetched{status: resp.StatusCode, body: string(b), finalURL: resp.Request.URL.String(), location: resp.Header.Get("Location")}, nil
}

type checker func(ctx context.Context, dial Dialer, timeout time.Duration) ProbeResult

// Services 为全部支持的探测项，键为服务标识。
var Services = map[string]checker{
	"claude":  checkClaude,
	"openai":  checkOpenAI,
	"gemini":  checkGemini,
	"netflix": checkNetflix,
	"youtube": checkYouTube,
	"disney":  checkDisney,
	"tiktok":  checkTikTok,
}

var ServiceOrder = []string{"claude", "openai", "gemini", "netflix", "youtube", "disney", "tiktok"}

func checkClaude(ctx context.Context, dial Dialer, timeout time.Duration) ProbeResult {
	r := ProbeResult{Service: "claude"}
	c := newClient(dial, timeout, false)
	// 网页端对非浏览器请求一律返回 Cloudflare 挑战，改用官方 API 的鉴权错误类型判断地区可用性
	f, err := send(ctx, c, http.MethodPost, "https://api.anthropic.com/v1/messages", "{}",
		map[string]string{"Content-Type": "application/json", "anthropic-version": "2023-06-01"})
	if err != nil {
		return errResult(r, err)
	}
	r.Status, r.Detail = ClassifyClaude(f.status, f.body)
	if t, err := fetch(ctx, c, "https://claude.ai/cdn-cgi/trace", nil); err == nil {
		r.Region = traceField(t.body, "loc")
	}
	return r
}

// ClassifyClaude 根据 Anthropic API 的错误响应判断可用性
func ClassifyClaude(status int, body string) (ProbeStatus, string) {
	switch {
	case strings.Contains(body, "authentication_error"):
		return StatusOK, ""
	case strings.Contains(body, "forbidden") || strings.Contains(body, "Request not allowed") || status == 403:
		return StatusBlocked, "所在地区不受支持"
	}
	return StatusError, fmt.Sprintf("HTTP %d", status)
}

func checkOpenAI(ctx context.Context, dial Dialer, timeout time.Duration) ProbeResult {
	r := ProbeResult{Service: "openai"}
	c := newClient(dial, timeout, false)
	f, err := fetch(ctx, c, "https://api.openai.com/compliance/cookie_requirements", map[string]string{"Authorization": "Bearer null"})
	if err != nil {
		return errResult(r, err)
	}
	if strings.Contains(f.body, "unsupported_country") {
		r.Status, r.Detail = StatusBlocked, "所在地区不受支持"
		return r
	}
	f2, err := fetch(ctx, c, "https://ios.chat.openai.com/", nil)
	if err == nil && strings.Contains(f2.body, "VPN") {
		r.Status, r.Detail = StatusPartial, "网页可用，移动端判定为 VPN"
		return r
	}
	r.Status = StatusOK
	if t, err := fetch(ctx, c, "https://chatgpt.com/cdn-cgi/trace", nil); err == nil {
		r.Region = traceField(t.body, "loc")
	}
	return r
}

func checkGemini(ctx context.Context, dial Dialer, timeout time.Duration) ProbeResult {
	r := ProbeResult{Service: "gemini"}
	f, err := fetch(ctx, newClient(dial, timeout, false), "https://generativelanguage.googleapis.com/v1beta/models?key=aura", nil)
	if err != nil {
		return errResult(r, err)
	}
	r.Status, r.Detail = ClassifyGemini(f.status, f.body)
	return r
}

// ClassifyGemini 根据 Gemini API 的错误响应判断可用性
func ClassifyGemini(status int, body string) (ProbeStatus, string) {
	switch {
	case strings.Contains(body, "location is not supported"):
		return StatusBlocked, "所在地区不受支持"
	case strings.Contains(body, "API_KEY_INVALID") || status == 200:
		return StatusOK, ""
	}
	return StatusError, fmt.Sprintf("HTTP %d", status)
}

func checkNetflix(ctx context.Context, dial Dialer, timeout time.Duration) ProbeResult {
	r := ProbeResult{Service: "netflix"}
	c := newClient(dial, timeout, false)
	// 81280792 为非自制剧，70143836 为《绝命毒师》
	f1, err := fetch(ctx, c, "https://www.netflix.com/title/81280792", nil)
	if err != nil {
		return errResult(r, err)
	}
	f2, _ := fetch(ctx, c, "https://www.netflix.com/title/70143836", nil)
	r.Region = netflixRegion(f1)
	switch {
	case f1.status == 403:
		r.Status, r.Detail = StatusBlocked, "IP 被封锁"
	case f1.status == 200 || (f1.status >= 300 && f1.status < 400 && !strings.Contains(f1.location, "/browse")) || (f2 != nil && f2.status == 200):
		r.Status, r.Detail = StatusOK, "完整解锁"
	case f1.status == 404:
		r.Status, r.Detail = StatusPartial, "仅自制剧"
	default:
		r.Status, r.Detail = StatusError, fmt.Sprintf("HTTP %d", f1.status)
	}
	return r
}

func netflixRegion(f *fetched) string {
	for _, s := range []string{f.location, f.finalURL} {
		if m := regexp.MustCompile(`netflix\.com/([a-z]{2})(-[a-z]{2})?/`).FindStringSubmatch(s); len(m) >= 2 {
			return strings.ToUpper(m[1])
		}
	}
	if m := regexp.MustCompile(`"requestCountry":\{"id":"([A-Z]{2})"`).FindStringSubmatch(f.body); len(m) == 2 {
		return m[1]
	}
	return ""
}

func checkYouTube(ctx context.Context, dial Dialer, timeout time.Duration) ProbeResult {
	r := ProbeResult{Service: "youtube"}
	f, err := fetch(ctx, newClient(dial, timeout, true), "https://www.youtube.com/premium", map[string]string{"Cookie": "CONSENT=YES+1"})
	if err != nil {
		return errResult(r, err)
	}
	if m := regexp.MustCompile(`"INNERTUBE_CONTEXT_GL":"([A-Z]{2})"`).FindStringSubmatch(f.body); len(m) == 2 {
		r.Region = m[1]
	}
	switch {
	case strings.Contains(f.body, "www.google.cn"):
		r.Status, r.Region, r.Detail = StatusBlocked, "CN", "被重定向到中国区"
	case strings.Contains(f.body, "Premium is not available in your country"):
		r.Status, r.Detail = StatusBlocked, "Premium 不可用"
	case f.status < 400:
		r.Status = StatusOK
	default:
		r.Status, r.Detail = StatusError, fmt.Sprintf("HTTP %d", f.status)
	}
	return r
}

func checkDisney(ctx context.Context, dial Dialer, timeout time.Duration) ProbeResult {
	r := ProbeResult{Service: "disney"}
	f, err := fetch(ctx, newClient(dial, timeout, true), "https://www.disneyplus.com/", nil)
	if err != nil {
		return errResult(r, err)
	}
	if m := regexp.MustCompile(`"region"\s*:\s*"([A-Za-z]{2})"`).FindStringSubmatch(f.body); len(m) == 2 {
		r.Region = strings.ToUpper(m[1])
	}
	switch {
	case strings.Contains(f.finalURL, "unavailable") || strings.Contains(f.finalURL, "preview"):
		r.Status, r.Detail = StatusBlocked, "所在地区不可用"
	case f.status == 403:
		r.Status, r.Detail = StatusBlocked, "IP 被封锁"
	case f.status < 400:
		r.Status = StatusOK
	default:
		r.Status, r.Detail = StatusError, fmt.Sprintf("HTTP %d", f.status)
	}
	return r
}

func checkTikTok(ctx context.Context, dial Dialer, timeout time.Duration) ProbeResult {
	r := ProbeResult{Service: "tiktok"}
	f, err := fetch(ctx, newClient(dial, timeout, true), "https://www.tiktok.com/", nil)
	if err != nil {
		return errResult(r, err)
	}
	if m := regexp.MustCompile(`"region"\s*:\s*"([A-Z]{2})"`).FindStringSubmatch(f.body); len(m) == 2 {
		r.Region = m[1]
	}
	switch {
	case f.status == 403 || strings.Contains(f.body, "is not available in your region"):
		r.Status, r.Detail = StatusBlocked, "所在地区不可用"
	case f.status < 400:
		r.Status = StatusOK
	default:
		r.Status, r.Detail = StatusError, fmt.Sprintf("HTTP %d", f.status)
	}
	return r
}

func traceField(body, key string) string {
	for _, line := range strings.Split(body, "\n") {
		if v, ok := strings.CutPrefix(line, key+"="); ok {
			return strings.TrimSpace(v)
		}
	}
	return ""
}

func errResult(r ProbeResult, err error) ProbeResult {
	r.Status = StatusError
	r.Detail = shortErr(err)
	return r
}

func shortErr(err error) string {
	s := err.Error()
	switch {
	case strings.Contains(s, "deadline exceeded") || strings.Contains(s, "Timeout"):
		return "超时"
	case strings.Contains(s, "connection refused"):
		return "连接被拒绝"
	case strings.Contains(s, "EOF") || strings.Contains(s, "reset"):
		return "连接被重置"
	}
	if len(s) > 80 {
		s = s[:80] + "…"
	}
	return s
}

// RunProbes 对单个出口并发执行若干探测项。
func RunProbes(ctx context.Context, dial Dialer, services []string, timeout time.Duration) []ProbeResult {
	if len(services) == 0 {
		services = ServiceOrder
	}
	out := make([]ProbeResult, len(services))
	var wg sync.WaitGroup
	for i, name := range services {
		ck, ok := Services[name]
		if !ok {
			out[i] = ProbeResult{Service: name, Status: StatusError, Detail: "未知服务"}
			continue
		}
		wg.Add(1)
		go func(i int, name string, ck checker) {
			defer wg.Done()
			begin := time.Now()
			res := ck(ctx, dial, timeout)
			res.Service = name
			res.Latency = time.Since(begin).Milliseconds()
			out[i] = res
		}(i, name, ck)
	}
	wg.Wait()
	return out
}

func handleProbe(w http.ResponseWriter, r *http.Request) {
	var req ProbeRequest
	decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, 64*1024))
	if err := decoder.Decode(&req); err != nil {
		writeError(w, http.StatusBadRequest, "请求格式错误或超过 64 KB")
		return
	}
	var trailing any
	if decoder.Decode(&trailing) != io.EOF {
		writeError(w, http.StatusBadRequest, "请求只能包含一个 JSON 对象且不超过 64 KB")
		return
	}
	if len(req.Proxies) == 0 || len(req.Proxies) > 128 || len(req.Services) > 16 {
		writeError(w, http.StatusBadRequest, "每次需要 1~128 个代理，最多 16 个服务")
		return
	}
	if req.Timeout < 0 || req.Timeout > 15000 {
		writeError(w, http.StatusBadRequest, "探测超时必须在 0~15000 毫秒之间")
		return
	}
	timeout := time.Duration(req.Timeout) * time.Millisecond
	if timeout <= 0 {
		timeout = 6 * time.Second
	}
	proxies := tunnel.Proxies()
	result := make(map[string][]ProbeResult, len(req.Proxies))
	var mu sync.Mutex
	var wg sync.WaitGroup
	sem := make(chan struct{}, 4) // 限制同时探测的节点数，避免触发风控
	type job struct {
		name  string
		proxy C.Proxy
	}
	jobs := make([]job, 0, len(req.Proxies))
	seen := make(map[string]bool, len(req.Proxies))
	// 先完成无效名称和重复项处理，再启动协程，避免主循环与协程并发写结果。
	for _, name := range req.Proxies {
		if seen[name] {
			continue
		}
		seen[name] = true
		p, ok := proxies[name]
		if !ok {
			result[name] = []ProbeResult{{Service: "*", Status: StatusError, Detail: "代理不存在"}}
			continue
		}
		jobs = append(jobs, job{name, p})
	}
launch:
	for _, job := range jobs {
		select {
		case sem <- struct{}{}:
		case <-r.Context().Done():
			break launch
		}
		wg.Add(1)
		go func(name string, p C.Proxy) {
			defer wg.Done()
			defer func() { <-sem }()
			ctx, cancel := context.WithTimeout(r.Context(), timeout*3)
			defer cancel()
			res := RunProbes(ctx, ProxyDialer(p), req.Services, timeout)
			mu.Lock()
			result[name] = res
			mu.Unlock()
		}(job.name, job.proxy)
	}
	wg.Wait()
	if r.Context().Err() != nil {
		writeError(w, http.StatusRequestTimeout, "探测请求已取消")
		return
	}
	writeJSON(w, http.StatusOK, result)
}
