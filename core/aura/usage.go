package aura

// 流量统计：每秒扫描一次连接表，按「小时 × 订阅 × 节点 × 分类 × 应用 × 主域名」汇总上下行。
// 只保存聚合值，不保存具体 URL、IP 或单条连接；数据按 UTC 日写入 <home>/usage/YYYY-MM-DD.json。

import (
	"encoding/json"
	"net"
	"net/http"
	"net/netip"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/log"
	"github.com/metacubex/mihomo/tunnel"
	"github.com/metacubex/mihomo/tunnel/statistic"
	"golang.org/x/net/publicsuffix"
)

const (
	usageRetentionDays = 180
	usageMemoryDays    = 2 // 内存中保留最近几天，更早的按需从磁盘读取
	usageFlushInterval = 30 * time.Second
	// 采样间隔：越短，漏采的短连接越少（漏采部分记为 unknown）
	usageSampleInterval = 250 * time.Millisecond

	KindProxy   = "proxy"
	KindDirect  = "direct"
	KindReject  = "reject"
	KindUnknown = "unknown" // 未能归属到连接的零散流量（存活不足一秒的短连接）
	// KindMetered 是清空统计后为账号订阅留下的每小时合计，没有节点、应用、域名。
	// 只用于上报流量合计，界面上查不到
	KindMetered = "metered"
	// 清空统计时合计保留多久（和上报的最长补报时间一致）
	meteredKeepHours = 8 * 24
)

// UsageKey 是一条聚合记录的维度。
type UsageKey struct {
	Hour     int64  `json:"h"`   // 小时起点（Unix 秒，UTC 对齐）
	Tag      string `json:"tag"` // 订阅标识，由界面在加载配置后设置
	Kind     string `json:"kind"`
	Node     string `json:"node,omitempty"`
	Group    string `json:"group,omitempty"`
	Rule     string `json:"rule,omitempty"` // 规则类型,载荷
	Category string `json:"cat,omitempty"`  // 可公开的分类（不含域名类规则载荷）
	Process  string `json:"process,omitempty"`
	Domain   string `json:"domain,omitempty"` // 主域名（eTLD+1），IP 直连时为空
}

type UsageValue struct {
	Up    int64 `json:"up"`
	Down  int64 `json:"down"`
	Conns int64 `json:"conns"`
}

type usageRecord struct {
	UsageKey
	UsageValue
}

type liveConn struct {
	info     *statistic.TrackerInfo
	key      UsageKey // 不含 Hour
	up, down int64
}

type usageDay map[UsageKey]*UsageValue

type UsageStore struct {
	mu        sync.Mutex
	dir       string
	tag       string
	days      map[string]usageDay
	dirty     map[string]bool
	live      map[string]*liveConn
	lastUp    int64
	lastDown  int64
	now       func() time.Time
	rangeConn func(func(statistic.Tracker) bool)
	totals    func() (int64, int64)
	adapter   func(string) (C.AdapterType, bool)
}

var Usage = newUsageStore("")

func newUsageStore(dir string) *UsageStore {
	return &UsageStore{
		dir:   dir,
		days:  map[string]usageDay{},
		dirty: map[string]bool{},
		live:  map[string]*liveConn{},
		now:   time.Now,
		rangeConn: func(f func(statistic.Tracker) bool) {
			statistic.DefaultManager.Range(f)
		},
		totals: statistic.DefaultManager.Total,
		adapter: func(name string) (C.AdapterType, bool) {
			if p, ok := tunnel.Proxies()[name]; ok {
				return p.Type(), true
			}
			return 0, false
		},
	}
}

// StartUsage 启动统计循环；dir 为空时只在内存中统计。
func StartUsage(dir string) {
	Usage.mu.Lock()
	Usage.dir = dir
	Usage.mu.Unlock()
	if dir != "" {
		_ = os.MkdirAll(dir, 0o755)
		Usage.prune()
	}
	go watchRejects()
	go func() {
		tick := time.NewTicker(usageSampleInterval)
		flush := time.NewTicker(usageFlushInterval)
		for {
			select {
			case <-tick.C:
				Usage.Tick()
			case <-flush.C:
				if err := Usage.Flush(); err != nil {
					log.Warnln("[Aura] 写入流量统计失败: %s", err.Error())
				}
			}
		}
	}()
}

func hourOf(t time.Time) int64 { return t.Unix() / 3600 * 3600 }

func dayOf(hour int64) string { return time.Unix(hour, 0).UTC().Format("2006-01-02") }

// SetTag 设置之后新流量归属的订阅标识。已建立的连接沿用建立时的标识。
func (s *UsageStore) SetTag(tag string) {
	s.mu.Lock()
	s.tag = tag
	s.mu.Unlock()
}

func (s *UsageStore) Tag() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.tag
}

// Tick 采样一次连接表，把自上次采样以来的增量计入当前小时。
func (s *UsageStore) Tick() {
	s.mu.Lock()
	defer s.mu.Unlock()
	hour := hourOf(s.now())
	day := s.day(dayOf(hour))
	s.dirty[dayOf(hour)] = true

	var attrUp, attrDown int64
	add := func(key UsageKey, up, down, conns int64) {
		if up == 0 && down == 0 && conns == 0 {
			return
		}
		key.Hour = hour
		v := day[key]
		if v == nil {
			v = &UsageValue{}
			day[key] = v
		}
		v.Up += up
		v.Down += down
		v.Conns += conns
	}

	seen := make(map[string]bool, len(s.live))
	s.rangeConn(func(c statistic.Tracker) bool {
		info := c.Info()
		id := c.ID()
		seen[id] = true
		lc := s.live[id]
		if lc == nil {
			lc = &liveConn{info: info, key: s.keyOf(info)}
			s.live[id] = lc
			// 拦截的连接数由 watchRejects 从日志统计，这里再加会重复
			if lc.key.Kind != KindReject {
				add(lc.key, 0, 0, 1)
			}
		}
		up, down := info.UploadTotal.Load(), info.DownloadTotal.Load()
		add(lc.key, up-lc.up, down-lc.down, 0)
		attrUp += up - lc.up
		attrDown += down - lc.down
		lc.up, lc.down = up, down
		return true
	})
	// 已关闭的连接：保留的 TrackerInfo 指针里有最终字节数
	for id, lc := range s.live {
		if seen[id] {
			continue
		}
		up, down := lc.info.UploadTotal.Load(), lc.info.DownloadTotal.Load()
		add(lc.key, up-lc.up, down-lc.down, 0)
		attrUp += up - lc.up
		attrDown += down - lc.down
		delete(s.live, id)
	}

	// 与内核总计对账，补上两次采样之间开始又结束的连接。
	// 内核进程启动时总计为 0，所以起点就是 0；总计变小说明被重置过，此时只重新取基线。
	totalUp, totalDown := s.totals()
	if totalUp >= s.lastUp && totalDown >= s.lastDown {
		restUp := totalUp - s.lastUp - attrUp
		restDown := totalDown - s.lastDown - attrDown
		if restUp > 0 || restDown > 0 {
			add(UsageKey{Tag: s.tag, Kind: KindUnknown}, max(restUp, 0), max(restDown, 0), 0)
		}
	}
	s.lastUp, s.lastDown = totalUp, totalDown
}

// watchRejects 统计被规则拦截的连接。这类连接建立后立刻关闭，定时采样连接表看不到，
// 内核也没有连接事件接口；日志事件不受日志级别影响，所以从这里取。
func watchRejects() {
	for ev := range log.Subscribe() {
		if host, rule, payload, ok := parseRejectLog(ev.Payload); ok {
			Usage.addReject(host, rule, payload)
		}
	}
}

// parseRejectLog 解析 mihomo tunnel 的连接日志，只认出站是拦截的那些：
// [TCP] 源 --> host:port match 规则(载荷) using REJECT，策略组里的拦截写作 组[REJECT]
func parseRejectLog(line string) (host, rule, payload string, ok bool) {
	if !strings.HasPrefix(line, "[TCP] ") && !strings.HasPrefix(line, "[UDP] ") {
		return "", "", "", false
	}
	head, chain, found := cutLast(line, " using ")
	if !found || !isRejectChain(chain) {
		return "", "", "", false
	}
	_, rest, found := strings.Cut(head, " --> ")
	if !found {
		return "", "", "", false
	}
	// 未命中规则的写法是 doesn't match any rule，不能当成规则段解析
	addr, _, noRule := strings.Cut(rest, " doesn't match")
	if !noRule {
		var matched string
		addr, matched, _ = strings.Cut(rest, " match ")
		rule, payload, _ = strings.Cut(matched, "(")
		payload = strings.TrimSuffix(payload, ")")
	}
	if h, _, err := net.SplitHostPort(addr); err == nil {
		host = h
	}
	return host, rule, payload, true
}

func cutLast(s, sep string) (before, after string, found bool) {
	i := strings.LastIndex(s, sep)
	if i < 0 {
		return s, "", false
	}
	return s[:i], s[i+len(sep):], true
}

func isRejectChain(chain string) bool {
	chain = strings.TrimSpace(chain)
	if i := strings.LastIndex(chain, "["); i >= 0 && strings.HasSuffix(chain, "]") {
		chain = chain[i+1 : len(chain)-1]
	}
	return chain == "REJECT" || chain == "REJECT-DROP"
}

func (s *UsageStore) addReject(host, rule, payload string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	hour := hourOf(s.now())
	day := s.day(dayOf(hour))
	s.dirty[dayOf(hour)] = true
	key := UsageKey{Hour: hour, Tag: s.tag, Kind: KindReject, Node: "REJECT", Rule: rule, Category: categoryOf(rule, payload), Domain: mainDomain(host)}
	if payload != "" {
		key.Rule += "," + payload
	}
	v := day[key]
	if v == nil {
		v = &UsageValue{}
		day[key] = v
	}
	v.Conns++
}

func (s *UsageStore) keyOf(info *statistic.TrackerInfo) UsageKey {
	key := UsageKey{Tag: s.tag, Kind: KindProxy}
	if n := len(info.Chain); n > 0 {
		key.Node = info.Chain[0]
		if n > 1 {
			key.Group = info.Chain[n-1]
		}
		if t, ok := s.adapter(key.Node); ok {
			switch t {
			case C.Direct, C.Compatible, C.Pass, C.PassRule:
				key.Kind = KindDirect
			case C.Reject, C.RejectDrop:
				key.Kind = KindReject
			}
		}
	}
	key.Rule = info.Rule
	if info.RulePayload != "" {
		key.Rule += "," + info.RulePayload
	}
	key.Category = categoryOf(info.Rule, info.RulePayload)
	if m := info.Metadata; m != nil {
		key.Process = m.Process
		key.Domain = mainDomain(m.Host)
		if key.Domain == "" {
			key.Domain = mainDomain(m.SniffHost)
		}
	}
	return key
}

// categoryOf 只保留不会暴露具体网站的规则信息：GeoSite/RuleSet/GeoIP 等集合名可公开，
// DOMAIN、IP-CIDR 之类规则的载荷就是网站本身，只保留规则类型。
func categoryOf(rule, payload string) string {
	switch strings.ToUpper(rule) {
	case "":
		return ""
	case "GEOSITE", "RULESET", "GEOIP", "SRC-GEOIP", "IP-ASN", "PROCESS-NAME", "PROCESS-NAME-REGEX", "NETWORK", "IN-NAME", "IN-TYPE":
		if payload != "" {
			return rule + ":" + payload
		}
	}
	return rule
}

func mainDomain(host string) string {
	host = strings.TrimSuffix(strings.ToLower(strings.TrimSpace(host)), ".")
	if host == "" {
		return ""
	}
	if _, err := netip.ParseAddr(host); err == nil {
		return ""
	}
	if d, err := publicsuffix.EffectiveTLDPlusOne(host); err == nil {
		return d
	}
	return host
}

// day 返回某天的聚合表，必要时从磁盘载入；调用方需持有锁。
func (s *UsageStore) day(name string) usageDay {
	if d, ok := s.days[name]; ok {
		return d
	}
	d := s.load(name)
	s.days[name] = d
	return d
}

func (s *UsageStore) load(name string) usageDay {
	d := usageDay{}
	if s.dir == "" {
		return d
	}
	raw, err := os.ReadFile(filepath.Join(s.dir, name+".json"))
	if err != nil {
		return d
	}
	var records []usageRecord
	if json.Unmarshal(raw, &records) != nil {
		return d
	}
	for _, r := range records {
		v := r.UsageValue
		d[r.UsageKey] = &v
	}
	return d
}

// Flush 把有改动的日期写盘，并从内存中移出较早的日期。
func (s *UsageStore) Flush() error {
	s.mu.Lock()
	defer s.mu.Unlock()
	var firstErr error
	for name := range s.dirty {
		if err := s.write(name, s.days[name]); err != nil && firstErr == nil {
			firstErr = err
		}
		delete(s.dirty, name)
	}
	cutoff := dayOf(hourOf(s.now()) - (usageMemoryDays-1)*86400)
	for name := range s.days {
		if name < cutoff {
			delete(s.days, name)
		}
	}
	return firstErr
}

func (s *UsageStore) write(name string, d usageDay) error {
	if s.dir == "" || d == nil {
		return nil
	}
	records := make([]usageRecord, 0, len(d))
	for k, v := range d {
		records = append(records, usageRecord{k, *v})
	}
	sort.Slice(records, func(i, j int) bool { return records[i].Hour < records[j].Hour })
	raw, err := json.Marshal(records)
	if err != nil {
		return err
	}
	tmp := filepath.Join(s.dir, name+".json.tmp")
	if err := os.WriteFile(tmp, raw, 0o600); err != nil {
		return err
	}
	return os.Rename(tmp, filepath.Join(s.dir, name+".json"))
}

func (s *UsageStore) prune() {
	entries, err := os.ReadDir(s.dir)
	if err != nil {
		return
	}
	cutoff := s.now().UTC().AddDate(0, 0, -usageRetentionDays).Format("2006-01-02")
	for _, e := range entries {
		name := strings.TrimSuffix(e.Name(), ".json")
		if name != e.Name() && name < cutoff {
			_ = os.Remove(filepath.Join(s.dir, e.Name()))
		}
	}
}

// Clear 删除全部统计数据。keep 里的订阅（账号订阅）最近 8 天经代理的每小时合计留着，
// 否则清空一次，服务商统计的流量合计就会变小。留下的只有小时和上下行字节数。
func (s *UsageStore) Clear(keep ...string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	metered := s.metered(keep)
	s.days = map[string]usageDay{}
	s.dirty = map[string]bool{}
	if s.dir != "" {
		entries, _ := os.ReadDir(s.dir)
		for _, e := range entries {
			if strings.HasSuffix(e.Name(), ".json") {
				if err := os.Remove(filepath.Join(s.dir, e.Name())); err != nil {
					return err
				}
			}
		}
	}
	for k, v := range metered {
		name := dayOf(k.Hour)
		s.day(name)[k] = v
		s.dirty[name] = true
	}
	for name := range s.dirty {
		if err := s.write(name, s.days[name]); err != nil {
			return err
		}
	}
	return nil
}

// metered 汇总要保留的每小时合计；调用方需持有锁。
func (s *UsageStore) metered(keep []string) map[UsageKey]*UsageValue {
	out := map[UsageKey]*UsageValue{}
	if len(keep) == 0 {
		return out
	}
	tags := map[string]bool{}
	for _, t := range keep {
		if t != "" {
			tags[t] = true
		}
	}
	now := hourOf(s.now())
	from := now - meteredKeepHours*3600
	for h := from / 86400 * 86400; h <= now; h += 86400 {
		for k, v := range s.day(dayOf(h)) {
			if k.Hour < from || !tags[k.Tag] || (k.Kind != KindProxy && k.Kind != KindMetered) {
				continue
			}
			key := UsageKey{Hour: k.Hour, Tag: k.Tag, Kind: KindMetered}
			if out[key] == nil {
				out[key] = &UsageValue{}
			}
			out[key].Up += v.Up
			out[key].Down += v.Down
			out[key].Conns += v.Conns
		}
	}
	return out
}

// each 遍历 [from, to) 之间的记录。
func (s *UsageStore) each(from, to int64, f func(UsageKey, UsageValue)) {
	s.mu.Lock()
	defer s.mu.Unlock()
	for h := from / 86400 * 86400; h < to; h += 86400 {
		name := dayOf(h)
		d, ok := s.days[name]
		if !ok {
			d = s.load(name) // 较早的日期不常驻内存
		}
		for k, v := range d {
			if k.Hour >= from && k.Hour < to {
				f(k, *v)
			}
		}
	}
}

type UsageGroup struct {
	Key string `json:"key"`
	UsageValue
}

type UsageQuery struct {
	From  int64  `json:"from"`
	To    int64  `json:"to"`
	Tag   string `json:"tag"`   // 为空表示全部订阅
	Kind  string `json:"kind"`  // 为空表示全部
	By    string `json:"by"`    // hour/day/node/group/rule/category/process/domain/tag/kind
	TZ    int64  `json:"tz"`    // 按天分组时的时区偏移（秒）
	Limit int    `json:"limit"` // 0 表示不限
}

type UsageResult struct {
	Total  UsageValue            `json:"total"`
	ByKind map[string]UsageValue `json:"byKind"`
	Groups []UsageGroup          `json:"groups"`
}

func dimension(k UsageKey, by string, tz int64) string {
	switch by {
	case "hour":
		return strconv.FormatInt(k.Hour, 10)
	case "day":
		return strconv.FormatInt((k.Hour+tz)/86400*86400-tz, 10)
	case "node":
		return k.Node
	case "group":
		return k.Group
	case "rule":
		return k.Rule
	case "category":
		return k.Category
	case "process":
		return k.Process
	case "domain":
		return k.Domain
	case "tag":
		return k.Tag
	case "kind":
		return k.Kind
	}
	return ""
}

func (s *UsageStore) Query(q UsageQuery) UsageResult {
	res := UsageResult{ByKind: map[string]UsageValue{}}
	groups := map[string]*UsageValue{}
	s.each(q.From, q.To, func(k UsageKey, v UsageValue) {
		// 清空后留下的合计不在界面上显示，只有明确查它的时候才返回
		if (q.Tag != "" && k.Tag != q.Tag) || (k.Kind == KindMetered && q.Kind != KindMetered) {
			return
		}
		kv := res.ByKind[k.Kind]
		kv.Up, kv.Down, kv.Conns = kv.Up+v.Up, kv.Down+v.Down, kv.Conns+v.Conns
		res.ByKind[k.Kind] = kv
		if q.Kind != "" && k.Kind != q.Kind {
			return
		}
		res.Total.Up += v.Up
		res.Total.Down += v.Down
		res.Total.Conns += v.Conns
		if q.By == "" {
			return
		}
		name := dimension(k, q.By, q.TZ)
		g := groups[name]
		if g == nil {
			g = &UsageValue{}
			groups[name] = g
		}
		g.Up += v.Up
		g.Down += v.Down
		g.Conns += v.Conns
	})
	for name, v := range groups {
		res.Groups = append(res.Groups, UsageGroup{name, *v})
	}
	if q.By == "hour" || q.By == "day" {
		sort.Slice(res.Groups, func(i, j int) bool { return res.Groups[i].Key < res.Groups[j].Key })
	} else {
		sort.Slice(res.Groups, func(i, j int) bool {
			a, b := res.Groups[i], res.Groups[j]
			if a.Up+a.Down != b.Up+b.Down {
				return a.Up+a.Down > b.Up+b.Down
			}
			return a.Key < b.Key
		})
		if q.Limit > 0 && len(res.Groups) > q.Limit {
			res.Groups = res.Groups[:q.Limit]
		}
	}
	if res.Groups == nil {
		res.Groups = []UsageGroup{}
	}
	return res
}

// UsageHour 是上报用的单小时汇总，只含经代理节点的流量（含清空统计后留下的合计）。
type UsageHour struct {
	Hour     int64                 `json:"h"`
	Total    UsageValue            `json:"total"`
	Node     map[string]UsageValue `json:"node"`
	Category map[string]UsageValue `json:"cat"`
	Process  map[string]UsageValue `json:"app"`
	Domain   map[string]UsageValue `json:"domain"`
}

func addTo(m map[string]UsageValue, key string, v UsageValue) {
	if key == "" {
		return
	}
	cur := m[key]
	m[key] = UsageValue{cur.Up + v.Up, cur.Down + v.Down, cur.Conns + v.Conns}
}

// Export 按小时导出某订阅经代理的流量，供面板上报。
func (s *UsageStore) Export(from, to int64, tag string) []UsageHour {
	hours := map[int64]*UsageHour{}
	s.each(from, to, func(k UsageKey, v UsageValue) {
		if (k.Kind != KindProxy && k.Kind != KindMetered) || (tag != "" && k.Tag != tag) {
			return
		}
		h := hours[k.Hour]
		if h == nil {
			h = &UsageHour{Hour: k.Hour, Node: map[string]UsageValue{}, Category: map[string]UsageValue{},
				Process: map[string]UsageValue{}, Domain: map[string]UsageValue{}}
			hours[k.Hour] = h
		}
		h.Total = UsageValue{h.Total.Up + v.Up, h.Total.Down + v.Down, h.Total.Conns + v.Conns}
		if k.Kind == KindMetered {
			return
		}
		addTo(h.Node, k.Node, v)
		addTo(h.Category, k.Category, v)
		addTo(h.Process, k.Process, v)
		addTo(h.Domain, k.Domain, v)
	})
	out := make([]UsageHour, 0, len(hours))
	for _, h := range hours {
		out = append(out, *h)
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Hour < out[j].Hour })
	return out
}

func queryInt(r *http.Request, name string, def int64) int64 {
	if v, err := strconv.ParseInt(r.URL.Query().Get(name), 10, 64); err == nil {
		return v
	}
	return def
}

func handleUsageQuery(w http.ResponseWriter, r *http.Request) {
	now := time.Now().Unix()
	q := UsageQuery{
		From:  queryInt(r, "from", now-86400),
		To:    queryInt(r, "to", now+3600),
		Tag:   r.URL.Query().Get("tag"),
		Kind:  r.URL.Query().Get("kind"),
		By:    r.URL.Query().Get("by"),
		TZ:    queryInt(r, "tz", 0),
		Limit: int(queryInt(r, "limit", 0)),
	}
	writeJSON(w, http.StatusOK, Usage.Query(q))
}

func handleUsageExport(w http.ResponseWriter, r *http.Request) {
	now := time.Now().Unix()
	from := queryInt(r, "from", now-86400)
	to := queryInt(r, "to", now+3600)
	writeJSON(w, http.StatusOK, Usage.Export(from, to, r.URL.Query().Get("tag")))
}

func handleUsageContext(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Tag string `json:"tag"`
	}
	if r.Method == http.MethodPost {
		if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&body); err != nil {
			writeError(w, http.StatusBadRequest, "请求格式错误")
			return
		}
		Usage.SetTag(body.Tag)
	}
	writeJSON(w, http.StatusOK, map[string]string{"tag": Usage.Tag()})
}

func handleUsageClear(w http.ResponseWriter, r *http.Request) {
	if err := Usage.Clear(r.URL.Query()["keep"]...); err != nil {
		writeError(w, http.StatusInternalServerError, err.Error())
		return
	}
	w.WriteHeader(http.StatusNoContent)
}
