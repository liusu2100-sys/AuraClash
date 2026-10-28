package aura

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/netip"
	"net/url"
	"strconv"
	"strings"
	"time"

	"github.com/metacubex/mihomo/component/resolver"
	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/tunnel"
)

type SimulateRequest struct {
	Target  string `json:"target"`  // URL、域名或 IP
	Network string `json:"network"` // tcp / udp，默认 tcp
	Process string `json:"process"` // 可选：模拟的进程名
	Resolve bool   `json:"resolve"` // 是否允许为 IP 类规则真实解析域名
}

type SimulateStep struct {
	Kind   string `json:"kind"`
	Title  string `json:"title"`
	Detail string `json:"detail"`
}

type MatchedRule struct {
	Index   int    `json:"index"`
	Type    string `json:"type"`
	Payload string `json:"payload"`
	Proxy   string `json:"proxy"`
}

type SimulateResult struct {
	Host     string         `json:"host"`
	IP       string         `json:"ip"`
	Port     uint16         `json:"port"`
	Network  string         `json:"network"`
	Mode     string         `json:"mode"`
	Rule     *MatchedRule   `json:"rule"`
	Chain    []string       `json:"chain"`  // 从策略组到最终节点
	Dialer   []string       `json:"dialer"` // 最终节点的前置 dialer-proxy 链
	Checked  int            `json:"checked"`
	Steps    []SimulateStep `json:"steps"`
	Duration float64        `json:"durationMs"`
}

// ParseTarget 把用户输入解析为主机、IP 与端口。
func ParseTarget(target string) (host string, ip netip.Addr, port uint16, err error) {
	target = strings.TrimSpace(target)
	if target == "" {
		return "", ip, 0, fmt.Errorf("目标不能为空")
	}
	port = 443
	if strings.Contains(target, "://") {
		u, perr := url.Parse(target)
		if perr != nil {
			return "", ip, 0, fmt.Errorf("无法解析 URL: %w", perr)
		}
		if u.Scheme == "http" || u.Scheme == "ws" {
			port = 80
		}
		target = u.Host
	} else if i := strings.IndexAny(target, "/?#"); i >= 0 {
		target = target[:i]
	}
	if h, p, serr := splitHostPort(target); serr == nil {
		target = h
		port = p
	}
	target = strings.Trim(target, "[]")
	if addr, perr := netip.ParseAddr(target); perr == nil {
		return "", addr.Unmap(), port, nil
	}
	if target == "" {
		return "", ip, 0, fmt.Errorf("目标主机为空")
	}
	return strings.ToLower(target), ip, port, nil
}

func splitHostPort(s string) (string, uint16, error) {
	i := strings.LastIndex(s, ":")
	if i < 0 || strings.Count(s, ":") > 1 && !strings.HasPrefix(s, "[") {
		return "", 0, fmt.Errorf("无端口")
	}
	p, err := strconv.ParseUint(s[i+1:], 10, 16)
	if err != nil {
		return "", 0, err
	}
	return s[:i], uint16(p), nil
}

// Simulate 在不建立真实连接、不污染规则命中统计的前提下复现内核的规则匹配过程。
func Simulate(req SimulateRequest) (*SimulateResult, error) {
	start := time.Now()
	host, ip, port, err := ParseTarget(req.Target)
	if err != nil {
		return nil, err
	}
	network := C.TCP
	if strings.EqualFold(req.Network, "udp") {
		network = C.UDP
	}

	metadata := &C.Metadata{NetWork: network, Type: C.INNER, Host: host, DstIP: ip, DstPort: port, Process: req.Process}
	res := &SimulateResult{Host: host, Port: port, Network: network.String(), Mode: tunnel.Mode().String()}
	add := func(kind, title, detail string) {
		res.Steps = append(res.Steps, SimulateStep{Kind: kind, Title: title, Detail: detail})
	}

	add("input", "解析目标", fmt.Sprintf("%s · 端口 %d · %s", nonEmpty(host, ip.String()), port, strings.ToUpper(network.String())))

	// DNS 阶段：Fake-IP / hosts
	if host != "" {
		switch {
		case resolver.FakeIPEnabled():
			add("dns", "DNS 模式", "Fake-IP：应用拿到 198.18.0.0/16 段的映射地址，真实解析延迟到出口节点完成")
		case resolver.MappingEnabled():
			add("dns", "DNS 模式", "Redir-Host：本地解析后按真实 IP 建立映射")
		default:
			add("dns", "DNS 模式", "普通模式：直接使用系统获取的 IP")
		}
		if node, ok := resolver.DefaultHosts.Search(host, false); ok {
			if a, rerr := node.RandIP(); rerr == nil && a.IsValid() {
				metadata.DstIP = a
				add("hosts", "命中 hosts", fmt.Sprintf("%s → %s", host, a))
			}
		}
	}

	proxies := tunnel.Proxies()
	switch tunnel.Mode() {
	case tunnel.Global:
		add("mode", "全局模式", "不经过规则，全部流量走 GLOBAL 策略组")
		res.Chain = unwrapChain(proxies["GLOBAL"], metadata)
	case tunnel.Direct:
		add("mode", "直连模式", "不经过规则，全部流量直连")
		res.Chain = []string{"DIRECT"}
	default:
		resolved := false
		helper := C.RuleMatchHelper{
			ResolveIP: func() {
				if resolved || metadata.Host == "" || metadata.Resolved() {
					return
				}
				resolved = true
				if !req.Resolve {
					add("resolve", "跳过解析", "遇到 IP 类规则；未开启真实解析，按无 IP 继续匹配")
					return
				}
				ctx, cancel := context.WithTimeout(context.Background(), resolver.DefaultDNSTimeout)
				defer cancel()
				a, rerr := resolver.ResolveIP(ctx, metadata.Host)
				if rerr != nil {
					add("resolve", "解析失败", rerr.Error())
					return
				}
				metadata.DstIP = a
				add("resolve", "按需解析", fmt.Sprintf("遇到 IP 类规则，解析 %s → %s", metadata.Host, a))
			},
			CheckPassRule: func(name string) bool { return false },
		}
		rule, index, checked := matchRules(tunnel.Rules(), metadata, helper, proxies)
		res.Checked = checked
		if rule == nil {
			add("rule", "未命中任何规则", fmt.Sprintf("已检查 %d 条规则，回落到 DIRECT", checked))
			res.Chain = []string{"DIRECT"}
		} else {
			res.Rule = &MatchedRule{Index: index, Type: rule.RuleType().String(), Payload: rule.Payload(), Proxy: rule.Adapter()}
			add("rule", "命中规则", fmt.Sprintf("第 %d 条：%s,%s,%s（共检查 %d 条）", index+1, rule.RuleType(), rule.Payload(), rule.Adapter(), checked))
			res.Chain = unwrapChain(proxies[rule.Adapter()], metadata)
		}
	}

	if len(res.Chain) > 0 {
		last := proxies[res.Chain[len(res.Chain)-1]]
		res.Dialer = dialerChain(last, proxies)
		path := strings.Join(res.Chain, " → ")
		if len(res.Dialer) > 0 {
			path += "（前置：" + strings.Join(res.Dialer, " → ") + "）"
		}
		add("outbound", "最终出口", path)
	}
	if metadata.DstIP.IsValid() {
		res.IP = metadata.DstIP.String()
	}
	res.Duration = float64(time.Since(start).Microseconds()) / 1000
	return res, nil
}

// matchRules 复刻 tunnel.match 的主流程，但对 RuleWrapper 解包后匹配，避免增加命中计数。
func matchRules(rules []C.Rule, metadata *C.Metadata, helper C.RuleMatchHelper, proxies map[string]C.Proxy) (C.Rule, int, int) {
	checked := 0
	for i, rule := range rules {
		if w, ok := rule.(C.RuleWrapper); ok {
			if w.IsDisabled() {
				continue
			}
			rule = w.Unwrap()
		}
		checked++
		matched, adapterName := rule.Match(metadata, helper)
		if !matched {
			continue
		}
		adapter, ok := proxies[adapterName]
		if !ok {
			continue
		}
		if adapter.Type() == C.Pass {
			continue
		}
		if metadata.NetWork == C.UDP && !adapter.SupportUDP() {
			continue
		}
		return rule, i, checked
	}
	return nil, -1, checked
}

func unwrapChain(p C.Proxy, metadata *C.Metadata) []string {
	var chain []string
	for depth := 0; p != nil && depth < 16; depth++ {
		chain = append(chain, p.Name())
		p = p.Unwrap(metadata, false)
	}
	return chain
}

func dialerChain(p C.Proxy, proxies map[string]C.Proxy) []string {
	var chain []string
	seen := map[string]bool{}
	for p != nil && len(chain) < 8 {
		name := p.ProxyInfo().DialerProxy
		if name == "" || seen[name] {
			break
		}
		seen[name] = true
		chain = append([]string{name}, chain...)
		p = proxies[name]
	}
	return chain
}

func nonEmpty(a, b string) string {
	if a != "" {
		return a
	}
	return b
}

func handleSimulate(w http.ResponseWriter, r *http.Request) {
	var req SimulateRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeError(w, http.StatusBadRequest, "请求格式错误")
		return
	}
	res, err := Simulate(req)
	if err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	writeJSON(w, http.StatusOK, res)
}
