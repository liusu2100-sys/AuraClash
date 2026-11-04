//go:build windows

package main

import (
	"os"
	"syscall"

	"github.com/metacubex/mihomo/log"
)

// watchParentExit 在父进程退出后关闭内核。
// Windows 不会把孤儿进程交给 PID 1，轮询 Getppid 发现不了界面已退出。
// 这里直接等待父进程句柄，界面被强杀时内核也会结束。
func watchParentExit(sig chan<- os.Signal) {
	ppid := os.Getppid()
	kernel32 := syscall.NewLazyDLL("kernel32.dll")
	openProcess := kernel32.NewProc("OpenProcess")
	wait := kernel32.NewProc("WaitForSingleObject")
	closeHandle := kernel32.NewProc("CloseHandle")

	const processSynchronize = 0x00100000
	h, _, err := openProcess.Call(processSynchronize, 0, uintptr(ppid))
	if h == 0 {
		log.Warnln("[Aura] 无法监视父进程 %d: %v", ppid, err)
		return
	}
	defer closeHandle.Call(h)

	const infinite = 0xFFFFFFFF
	r, _, waitErr := wait.Call(h, infinite)
	if r == infinite {
		log.Warnln("[Aura] 等待父进程结束失败: %v", waitErr)
		return
	}
	log.Warnln("[Aura] 父进程已退出，内核随之关闭")
	sig <- syscall.SIGTERM
}
