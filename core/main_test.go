package main

import (
	"bufio"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"testing"
	"time"
)

const parentEnv = "AURA_TEST_PARENT_ARGS"

// 测试程序自身再启动一次，扮演图形界面：拉起内核，然后等着被杀。这样 Unix 和 Windows 都能跑
func TestMain(m *testing.M) {
	if args := os.Getenv(parentEnv); args != "" {
		parts := strings.Split(args, "\n")
		cmd := exec.Command(parts[0], parts[1:]...)
		cmd.Stdout, cmd.Stderr = os.Stdout, os.Stdout
		if err := cmd.Start(); err != nil {
			fmt.Println("启动内核失败:", err)
			os.Exit(1)
		}
		fmt.Printf("CHILD_PID=%d\n", cmd.Process.Pid)
		time.Sleep(time.Hour)
		return
	}
	os.Exit(m.Run())
}

// 启动「界面 → 内核」两级进程，等内核就绪后杀掉界面。
// 返回的通道在内核退出时关闭：内核继承了管道写端，它退出后读端才会读到 EOF。
func startThenKillParent(t *testing.T, bin string, extra ...string) (coreExited <-chan struct{}, corePid int) {
	t.Helper()
	dir := t.TempDir()
	cfg := filepath.Join(dir, "config.yaml")
	if err := os.WriteFile(cfg, []byte("mixed-port: 0\nmode: direct\nrules:\n  - MATCH,DIRECT\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	l, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	addr := l.Addr().String()
	l.Close()

	args := append([]string{bin, "-d", dir, "-f", cfg, "-aura-ctl", addr, "-secret", "s"}, extra...)
	parent := exec.Command(os.Args[0])
	parent.Env = append(os.Environ(), parentEnv+"="+strings.Join(args, "\n"))
	r, w, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	parent.Stdout, parent.Stderr = w, w
	if err := parent.Start(); err != nil {
		t.Fatal(err)
	}
	w.Close()
	t.Cleanup(func() { parent.Process.Kill(); parent.Wait() })

	pidCh := make(chan int, 1)
	done := make(chan struct{})
	go func() {
		defer close(done)
		s := bufio.NewScanner(r)
		s.Buffer(make([]byte, 64*1024), 1024*1024)
		for s.Scan() {
			if v, ok := strings.CutPrefix(s.Text(), "CHILD_PID="); ok {
				pid, _ := strconv.Atoi(v)
				pidCh <- pid
			}
		}
		io.Copy(io.Discard, r)
	}()

	select {
	case corePid = <-pidCh:
	case <-time.After(15 * time.Second):
		t.Fatal("没有拿到内核进程号")
	}
	t.Cleanup(func() {
		if p, err := os.FindProcess(corePid); err == nil {
			p.Kill()
		}
	})

	deadline := time.Now().Add(30 * time.Second)
	for {
		c, err := net.DialTimeout("tcp", addr, 200*time.Millisecond)
		if err == nil {
			c.Close()
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("内核没有在 30 秒内就绪")
		}
		select {
		case <-done:
			t.Fatal("内核提前退出")
		case <-time.After(100 * time.Millisecond):
		}
	}

	if err := parent.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	parent.Wait()
	return done, corePid
}

func buildCore(t *testing.T) string {
	t.Helper()
	if testing.Short() {
		t.Skip("要编译内核，-short 时跳过")
	}
	name := "core-under-test"
	if runtime.GOOS == "windows" {
		name += ".exe"
	}
	bin := filepath.Join(t.TempDir(), name)
	if out, err := exec.Command("go", "build", "-o", bin, ".").CombinedOutput(); err != nil {
		t.Fatalf("编译内核失败: %v\n%s", err, out)
	}
	return bin
}

// README 承诺：界面被强杀后内核自动退出，不留孤儿进程。
func TestWatchParent(t *testing.T) {
	bin := buildCore(t)

	t.Run("带 -watch-parent 时内核随父进程退出", func(t *testing.T) {
		exited, _ := startThenKillParent(t, bin, "-watch-parent")
		select {
		case <-exited:
		case <-time.After(10 * time.Second):
			t.Fatal("父进程死后 10 秒内核仍在运行")
		}
	})

	// 对照组：确认上一项确实是 -watch-parent 的作用，不是内核因为别的原因退出
	t.Run("不带 -watch-parent 时内核继续运行", func(t *testing.T) {
		exited, pid := startThenKillParent(t, bin)
		select {
		case <-exited:
			t.Fatal("内核不该退出")
		case <-time.After(3 * time.Second):
		}
		p, err := os.FindProcess(pid)
		if err != nil {
			t.Fatal(err)
		}
		p.Kill()
	})
}
