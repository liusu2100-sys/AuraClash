//go:build android && cmfa

package aura

import (
	"github.com/metacubex/mihomo/dns"
	"github.com/metacubex/mihomo/hub/route"
)

func init() {
	// cmfa 标签会打开嵌入模式，禁用热重载（PUT /configs）和切换模式（PATCH /configs），这两个都要用
	route.SetEmbedMode(false)
}

func setSystemDNS(addrs []string) { dns.UpdateSystemDNS(addrs) }
