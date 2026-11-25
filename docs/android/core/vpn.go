//go:build android || linux

package aura

import (
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/netip"
	"os"
	"sync"
	"time"

	"github.com/metacubex/mihomo/component/iface"
	"github.com/metacubex/mihomo/component/resolver"
	C "github.com/metacubex/mihomo/constant"
	LC "github.com/metacubex/mihomo/listener/config"
	"github.com/metacubex/mihomo/listener/sing_tun"
	"github.com/metacubex/mihomo/log"
	"github.com/metacubex/mihomo/tunnel"
	"github.com/metacubex/mihomo/tunnel/statistic"
	"golang.org/x/sys/unix"
)

// VPN 通道由安卓的 VpnService 建立，经本机套接字把描述符交过来。
// 不写进内核配置：热重载会按配置重建 TUN，描述符就丢了。这里单独建，和配置无关。

type vpnRequest struct {
	Op    string   `json:"op"` // start、stop、status、network
	MTU   uint32   `json:"mtu"`
	Inet4 []string `json:"inet4"`
	Inet6 []string `json:"inet6"`
	Stack string   `json:"stack"`
	// network 用：系统现在的 DNS，内核配置里写 system 的时候用它
	DNS []string `json:"dns"`
}

type vpnReply struct {
	OK      bool   `json:"ok"`
	Running bool   `json:"running"`
	Error   string `json:"error,omitempty"`
}

var vpn struct {
	sync.Mutex
	listener *sing_tun.Listener
}

// ServeVPN 监听本机套接字。路径要在应用的私有目录里，权限 0600。
func ServeVPN(path string) error {
	_ = os.Remove(path)
	ln, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
	if err != nil {
		return err
	}
	if err := os.Chmod(path, 0o600); err != nil {
		return err
	}
	go func() {
		for {
			conn, err := ln.AcceptUnix()
			if err != nil {
				return
			}
			go serveVPNConn(conn)
		}
	}()
	return nil
}

func serveVPNConn(conn *net.UnixConn) {
	defer conn.Close()
	_ = conn.SetDeadline(time.Now().Add(15 * time.Second))
	// 一次请求一条连接：一行 JSON，start 时附带一个描述符
	buf, oob := make([]byte, 4096), make([]byte, unix.CmsgSpace(4*4))
	n, oobn, _, _, err := conn.ReadMsgUnix(buf, oob)
	if err != nil {
		return
	}
	fds, err := receivedFds(oob[:oobn])
	var req vpnRequest
	if err == nil {
		err = json.Unmarshal(buf[:n], &req)
	}
	if err == nil {
		fds, err = handleVPN(req, fds)
	}
	// 没用上的描述符都关掉，免得通道关不掉
	for _, fd := range fds {
		_ = unix.Close(fd)
	}
	vpn.Lock()
	reply := vpnReply{OK: err == nil, Running: vpn.listener != nil}
	vpn.Unlock()
	if err != nil {
		reply.Error = err.Error()
	}
	_ = json.NewEncoder(conn).Encode(reply)
}

func receivedFds(oob []byte) (fds []int, err error) {
	if len(oob) == 0 {
		return nil, nil
	}
	messages, err := unix.ParseSocketControlMessage(oob)
	if err != nil {
		return nil, err
	}
	for _, m := range messages {
		if got, e := unix.ParseUnixRights(&m); e == nil {
			fds = append(fds, got...)
		}
	}
	for _, fd := range fds {
		unix.CloseOnExec(fd)
	}
	return fds, nil
}

// handleVPN 返回没用上、要由调用方关闭的描述符。
func handleVPN(req vpnRequest, fds []int) ([]int, error) {
	vpn.Lock()
	defer vpn.Unlock()
	switch req.Op {
	case "status":
		return fds, nil
	case "stop":
		return fds, closeVPN()
	case "network":
		networkChanged(req.DNS)
		return fds, nil
	case "start":
	default:
		return fds, fmt.Errorf("不认识的操作 %q", req.Op)
	}
	if len(fds) != 1 {
		return fds, errors.New("start 要附带一个描述符")
	}
	inet4, err := prefixes(req.Inet4)
	if err != nil {
		return fds, err
	}
	inet6, err := prefixes(req.Inet6)
	if err != nil {
		return fds, err
	}
	stack := C.TunGvisor
	if req.Stack != "" {
		if err := stack.UnmarshalText([]byte(req.Stack)); err != nil {
			return fds, err
		}
	}
	// 换网络、重新建立通道时会再来一次：先关旧的
	_ = closeVPN()
	if err := unix.SetNonblock(fds[0], true); err != nil {
		return fds, err
	}
	listener, err := sing_tun.New(LC.Tun{
		Enable: true, Device: "aura", Stack: stack, FileDescriptor: fds[0], MTU: req.MTU,
		Inet4Address: inet4, Inet6Address: inet6, DNSHijack: []string{"any:53"}, DNSMode: "disabled",
		AutoRoute: false, AutoDetectInterface: false,
	}, tunnel.Tunnel)
	if err != nil {
		// 建到一半失败时描述符可能已经被它关了，再关一次会误关别的。服务收到失败会停掉内核，不会一直占着
		return nil, err
	}
	// 描述符归监听器了，关监听器时一起关
	vpn.listener = listener
	log.Infoln("[Aura] VPN 通道已接上：%s", listener.Address())
	return nil, nil
}

// networkChanged 在切换 Wi-Fi、移动网络后调用：旧连接都挂在旧网络上，不关会一直卡到超时。
func networkChanged(dns []string) {
	iface.FlushCache()
	setSystemDNS(dns)
	resolver.ClearCache()
	resolver.ResetConnection()
	statistic.DefaultManager.Range(func(c statistic.Tracker) bool {
		_ = c.Close()
		return true
	})
}

func closeVPN() error {
	if vpn.listener == nil {
		return nil
	}
	err := vpn.listener.Close()
	vpn.listener = nil
	return err
}

func prefixes(list []string) (out []netip.Prefix, err error) {
	for _, s := range list {
		p, err := netip.ParsePrefix(s)
		if err != nil {
			return nil, err
		}
		out = append(out, p)
	}
	return out, nil
}
