// AuraCore：以库方式嵌入 mihomo，并额外提供 AuraClash 扩展 API。
package main

import (
	"context"
	"flag"
	"fmt"
	"net"
	"os"
	"os/signal"
	"path/filepath"
	"runtime"
	"syscall"
	"time"

	"github.com/auraclash/aura-core/aura"

	"github.com/metacubex/mihomo/config"
	C "github.com/metacubex/mihomo/constant"
	"github.com/metacubex/mihomo/hub"
	"github.com/metacubex/mihomo/hub/executor"
	"github.com/metacubex/mihomo/log"
)

var (
	homeDir      string
	configFile   string
	extCtl       string
	extCtlUnix   string
	extCtlPipe   string
	auraCtl      string
	secret       string
	testConfig   bool
	printVersion bool
	watchParent  bool
)

func init() {
	flag.StringVar(&homeDir, "d", "", "配置目录")
	flag.StringVar(&configFile, "f", "", "配置文件路径")
	flag.StringVar(&extCtl, "ext-ctl", "", "覆盖 mihomo 控制器 TCP 地址")
	flag.StringVar(&extCtlUnix, "ext-ctl-unix", "", "覆盖 mihomo 控制器 Unix Socket 地址")
	flag.StringVar(&extCtlPipe, "ext-ctl-pipe", "", "覆盖 mihomo 控制器 Windows 命名管道地址")
	flag.StringVar(&auraCtl, "aura-ctl", "", "AuraCore 扩展 API 监听地址（TCP）")
	flag.StringVar(&secret, "secret", "", "API 鉴权密钥（两个 API 共用）")
	flag.BoolVar(&testConfig, "t", false, "仅校验配置后退出")
	flag.BoolVar(&printVersion, "v", false, "打印版本")
	flag.BoolVar(&watchParent, "watch-parent", false, "父进程退出时自动退出（由图形界面启动时使用）")
}

func main() {
	flag.Parse()

	// 与 mihomo 保持一致：禁止误用系统默认解析器
	net.DefaultResolver.PreferGo = true
	net.DefaultResolver.Dial = func(ctx context.Context, network, address string) (net.Conn, error) {
		return nil, fmt.Errorf("net.DefaultResolver 不应被调用")
	}

	if printVersion {
		fmt.Printf("AuraCore %s (mihomo %s) %s/%s %s\n", aura.Version, C.Version, runtime.GOOS, runtime.GOARCH, runtime.Version())
		return
	}

	if homeDir != "" {
		if !filepath.IsAbs(homeDir) {
			wd, _ := os.Getwd()
			homeDir = filepath.Join(wd, homeDir)
		}
		C.SetHomeDir(homeDir)
	}
	if configFile != "" {
		if !filepath.IsAbs(configFile) {
			wd, _ := os.Getwd()
			configFile = filepath.Join(wd, configFile)
		}
	} else {
		configFile = filepath.Join(C.Path.HomeDir(), C.Path.Config())
	}
	C.SetConfig(configFile)

	if err := config.Init(C.Path.HomeDir()); err != nil {
		fmt.Fprintf(os.Stderr, "初始化配置目录失败: %v\n", err)
		os.Exit(1)
	}

	if testConfig {
		if _, err := executor.Parse(); err != nil {
			fmt.Fprintf(os.Stderr, "配置校验失败: %v\n", err)
			os.Exit(1)
		}
		fmt.Println("配置校验通过")
		return
	}

	var options []hub.Option
	if extCtl != "" {
		options = append(options, hub.WithExternalController(extCtl))
	}
	if extCtlUnix != "" {
		options = append(options, hub.WithExternalControllerUnix(extCtlUnix))
	}
	if extCtlPipe != "" {
		options = append(options, hub.WithExternalControllerPipe(extCtlPipe))
	}
	if secret != "" {
		options = append(options, hub.WithSecret(secret))
	}

	if err := hub.Parse(nil, options...); err != nil {
		fmt.Fprintf(os.Stderr, "解析配置失败: %v\n", err)
		os.Exit(1)
	}

	aura.StartUsage(filepath.Join(C.Path.HomeDir(), "usage"))

	if auraCtl != "" {
		if err := aura.Serve(auraCtl, secret); err != nil {
			log.Errorln("[Aura] 扩展 API 启动失败: %s", err.Error())
			os.Exit(1)
		}
	}

	sig := make(chan os.Signal, 1)
	signal.Notify(sig, syscall.SIGINT, syscall.SIGTERM)
	if watchParent {
		go watchParentExit(sig)
	}
	<-sig
	executor.Shutdown()
	aura.Usage.Tick()
	_ = aura.Usage.Flush()
}

// watchParentExit 在父进程（AuraClash 界面）异常退出后关闭内核，避免遗留孤儿进程占用端口与 TUN。
func watchParentExit(sig chan<- os.Signal) {
	ppid := os.Getppid()
	for range time.Tick(time.Second) {
		if p := os.Getppid(); p != ppid || p == 1 {
			log.Warnln("[Aura] 父进程已退出，内核随之关闭")
			sig <- syscall.SIGTERM
			return
		}
	}
}
