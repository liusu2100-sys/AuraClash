//go:build !windows

package main

import (
	"os"
	"syscall"
	"time"

	"github.com/metacubex/mihomo/log"
)

// watchParentExit 在父进程退出后关闭内核。Unix 上父进程结束后，子进程会被 init（PID 1）收养。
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
