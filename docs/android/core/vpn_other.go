//go:build !(android && cmfa)

package aura

func setSystemDNS([]string) {}
