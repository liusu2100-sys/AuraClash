package aura

import (
	"testing"
	"time"

	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/tunnel/statistic"
)

// fakeTracker 只实现统计用到的 ID/Info，其余方法由嵌入的空接口占位。
type fakeTracker struct {
	statistic.Tracker
	id   string
	info *statistic.TrackerInfo
}

func (f *fakeTracker) ID() string                   { return f.id }
func (f *fakeTracker) Info() *statistic.TrackerInfo { return f.info }

func newInfo(chain []string, rule, payload, host, process string) *statistic.TrackerInfo {
	return &statistic.TrackerInfo{
		Metadata:    &C.Metadata{Host: host, Process: process},
		Chain:       chain,
		Rule:        rule,
		RulePayload: payload,
	}
}

type fakeEnv struct {
	now      time.Time
	conns    []*fakeTracker
	up, down int64
}

func testStore(t *testing.T, env *fakeEnv) *UsageStore {
	s := newUsageStore(t.TempDir())
	s.now = func() time.Time { return env.now }
	s.rangeConn = func(f func(statistic.Tracker) bool) {
		for _, c := range env.conns {
			if !f(c) {
				return
			}
		}
	}
	s.totals = func() (int64, int64) { return env.up, env.down }
	s.adapter = func(name string) (C.AdapterType, bool) {
		switch name {
		case "DIRECT":
			return C.Direct, true
		case "REJECT":
			return C.Reject, true
		}
		return C.Shadowsocks, true
	}
	return s
}

func TestUsageTickAttributesAndReconciles(t *testing.T) {
	env := &fakeEnv{now: time.Date(2026, 10, 28, 9, 15, 0, 0, time.UTC)}
	s := testStore(t, env)
	s.SetTag("p1")
	s.Tick() // 初始对账基线

	ai := newInfo([]string{"香港 01", "🚀 节点选择"}, "GeoSite", "openai", "chat.openai.com", "Safari")
	di := newInfo([]string{"DIRECT"}, "DOMAIN-SUFFIX", "apple.com", "www.apple.com", "")
	env.conns = []*fakeTracker{{id: "a", info: ai}, {id: "d", info: di}}
	ai.UploadTotal.Store(100)
	ai.DownloadTotal.Store(1000)
	di.DownloadTotal.Store(50)
	env.up, env.down = 100, 1050
	s.Tick()

	// 连接 a 关闭前又传了一些数据；另有 7 字节来自未被采样到的短连接
	ai.DownloadTotal.Store(1500)
	env.conns = env.conns[1:]
	env.up, env.down = 107, 1550
	s.Tick()

	res := s.Query(UsageQuery{From: 0, To: env.now.Unix() + 3600, By: "node"})
	if res.ByKind[KindProxy].Down != 1500 || res.ByKind[KindProxy].Up != 100 || res.ByKind[KindProxy].Conns != 1 {
		t.Fatalf("代理流量统计错误: %+v", res.ByKind)
	}
	if res.ByKind[KindDirect].Down != 50 {
		t.Fatalf("直连流量统计错误: %+v", res.ByKind)
	}
	if res.ByKind[KindUnknown].Up != 7 {
		t.Fatalf("对账补差错误: %+v", res.ByKind)
	}

	exp := s.Export(0, env.now.Unix()+3600, "p1")
	if len(exp) != 1 {
		t.Fatalf("应只有 1 个小时: %+v", exp)
	}
	h := exp[0]
	if h.Hour != time.Date(2026, 10, 28, 9, 0, 0, 0, time.UTC).Unix() {
		t.Fatalf("小时对齐错误: %d", h.Hour)
	}
	if h.Total.Down != 1500 || h.Node["香港 01"].Down != 1500 || h.Category["GeoSite:openai"].Up != 100 ||
		h.Process["Safari"].Conns != 1 || h.Domain["openai.com"].Down != 1500 {
		t.Fatalf("导出内容错误: %+v", h)
	}
	if _, ok := h.Domain["apple.com"]; ok {
		t.Fatal("直连流量不应导出")
	}
	if len(s.Export(0, env.now.Unix()+3600, "other")) != 0 {
		t.Fatal("按订阅过滤失效")
	}
}

func TestUsagePersistAcrossRestart(t *testing.T) {
	env := &fakeEnv{now: time.Date(2026, 10, 28, 23, 59, 0, 0, time.UTC)}
	s := testStore(t, env)
	s.Tick()
	info := newInfo([]string{"日本 02"}, "Match", "", "", "")
	env.conns = []*fakeTracker{{id: "x", info: info}}
	info.DownloadTotal.Store(10)
	env.down = 10
	s.Tick()
	// 跨天
	env.now = env.now.Add(2 * time.Minute)
	info.DownloadTotal.Store(30)
	env.down = 30
	s.Tick()
	if err := s.Flush(); err != nil {
		t.Fatal(err)
	}

	s2 := testStore(t, env)
	s2.dir = s.dir
	res := s2.Query(UsageQuery{From: 0, To: env.now.Unix() + 3600, By: "day"})
	if res.Total.Down != 30 || len(res.Groups) != 2 {
		t.Fatalf("重启后读取错误: %+v", res)
	}
	// 东八区：两段流量都落在 10 月 29 日
	res = s2.Query(UsageQuery{From: 0, To: env.now.Unix() + 3600, By: "day", TZ: 8 * 3600})
	if len(res.Groups) != 1 {
		t.Fatalf("时区分组错误: %+v", res.Groups)
	}
	if err := s2.Clear(); err != nil || s2.Query(UsageQuery{From: 0, To: env.now.Unix() + 3600}).Total.Down != 0 {
		t.Fatal("清空失败")
	}
}

func TestCategoryAndDomain(t *testing.T) {
	cases := map[[2]string]string{
		{"GeoSite", "netflix"}:          "GeoSite:netflix",
		{"RuleSet", "AI"}:               "RuleSet:AI",
		{"DOMAIN-SUFFIX", "secret.com"}: "DOMAIN-SUFFIX",
		{"IP-CIDR", "1.2.3.0/24"}:       "IP-CIDR",
		{"Match", ""}:                   "Match",
	}
	for in, want := range cases {
		if got := categoryOf(in[0], in[1]); got != want {
			t.Errorf("categoryOf(%v) = %q, want %q", in, got, want)
		}
	}
	for host, want := range map[string]string{"a.b.example.co.uk": "example.co.uk", "1.2.3.4": "", "": "", "WWW.Google.COM.": "google.com"} {
		if got := mainDomain(host); got != want {
			t.Errorf("mainDomain(%q) = %q, want %q", host, got, want)
		}
	}
}

func TestParseRejectLog(t *testing.T) {
	cases := []struct {
		line, host, rule, payload string
		ok                        bool
	}{
		{"[TCP] 127.0.0.1:5000(curl) --> ads.example.com:443 match DomainSuffix(example.com) using REJECT", "ads.example.com", "DomainSuffix", "example.com", true},
		{"[UDP] 127.0.0.1:5000 --> 1.1.1.1:443 match Network(udp) using Block[REJECT-DROP]", "1.1.1.1", "Network", "udp", true},
		{"[TCP] 127.0.0.1:5000 --> a.com:80 using REJECT", "a.com", "", "", true},
		{"[TCP] 127.0.0.1:5000 --> a.com:80 doesn't match any rule using REJECT", "a.com", "", "", true},
		{"[TCP] 127.0.0.1:5000 --> a.com:80 match Match using Proxy[HK]", "", "", "", false},
		{"[TCP] 127.0.0.1:5000 --> rejected.com:80 match Domain(using REJECT.com) using DIRECT", "", "", "", false},
		{"Start initial provider x using REJECT", "", "", "", false},
	}
	for _, c := range cases {
		host, rule, payload, ok := parseRejectLog(c.line)
		if ok != c.ok || host != c.host || rule != c.rule || payload != c.payload {
			t.Errorf("%q: got %q %q %q %v", c.line, host, rule, payload, ok)
		}
	}
}

func TestRejectCountedOnceAndKeptPrivate(t *testing.T) {
	env := &fakeEnv{now: time.Date(2026, 10, 28, 9, 15, 0, 0, time.UTC)}
	s := testStore(t, env)
	s.SetTag("p")
	s.Tick()
	// REJECT-DROP 会让连接停留一阵，采样和日志都能看到，只能算一次
	env.conns = []*fakeTracker{{id: "r", info: newInfo([]string{"REJECT"}, "DomainSuffix", "ads.example.com", "x.ads.example.com", "curl")}}
	s.Tick()
	s.addReject("x.ads.example.com", "DomainSuffix", "ads.example.com")

	from, to := env.now.Unix()-3600, env.now.Unix()+3600
	got := s.Query(UsageQuery{From: from, To: to})
	if got.ByKind[KindReject].Conns != 1 {
		t.Fatalf("拦截连接应只计一次：%+v", got.ByKind[KindReject])
	}
	for _, h := range s.Export(from, to, "p") {
		if h.Total.Conns != 0 || len(h.Domain) != 0 {
			t.Fatalf("拦截不应进入上报：%+v", h)
		}
	}
}

// 清空统计后，账号订阅的每小时合计还要能上报，但不带任何明细，界面上也查不到
func TestClearKeepsOnlyMeteredTotalsOfManagedSubscription(t *testing.T) {
	env := &fakeEnv{now: time.Date(2026, 10, 28, 9, 15, 0, 0, time.UTC)}
	s := testStore(t, env)
	from, to := env.now.Unix()-3600, env.now.Unix()+3600
	use := func(tag, id string, up, down int64) {
		s.SetTag(tag)
		info := newInfo([]string{"香港 01", "节点选择"}, "GeoSite", "youtube", "www.youtube.com", "Safari")
		env.conns = []*fakeTracker{{id: id, info: info}}
		s.Tick()
		info.UploadTotal.Add(up)
		info.DownloadTotal.Add(down)
		s.Tick()
		env.conns = nil
		s.Tick()
	}
	use("managed", "a", 100, 900)
	use("own", "b", 10, 90)
	if err := s.Clear("managed", ""); err != nil {
		t.Fatal(err)
	}
	if got := s.Query(UsageQuery{From: from, To: to}); got.Total.Down != 0 || len(got.ByKind) != 0 {
		t.Fatalf("清空后界面不该再有数据：%+v", got)
	}
	if out := s.Export(from, to, "own"); len(out) != 0 {
		t.Fatalf("自己导入的订阅要清干净：%+v", out)
	}
	check := func(store *UsageStore, up, down int64) {
		t.Helper()
		out := store.Export(from, to, "managed")
		if len(out) != 1 || out[0].Total.Up != up || out[0].Total.Down != down {
			t.Fatalf("合计不对：%+v", out)
		}
		if len(out[0].Node)+len(out[0].Category)+len(out[0].Process)+len(out[0].Domain) != 0 {
			t.Fatalf("留下了明细：%+v", out[0])
		}
	}
	check(s, 100, 900)
	// 再清一次、重新打开都不丢
	if err := s.Clear("managed"); err != nil {
		t.Fatal(err)
	}
	check(s, 100, 900)
	s2 := testStore(t, env)
	s2.dir = s.dir
	check(s2, 100, 900)
	// 之后的新流量继续累加
	use("managed", "c", 1, 2)
	out := s.Export(from, to, "managed")
	if len(out) != 1 || out[0].Total.Up != 101 || out[0].Total.Down != 902 || len(out[0].Node) != 1 {
		t.Fatalf("清空后的新流量没有累加：%+v", out)
	}
}
