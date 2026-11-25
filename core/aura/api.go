// Package aura 实现 AuraClash 扩展 API：规则模拟、指定节点探测、出口信息与 NAT 检测。
package aura

import (
	"crypto/subtle"
	"encoding/json"
	"net"
	"net/http"
	"strings"
	"time"

	C "github.com/metacubex/mihomo/constant"
)

var Version = "0.2.0"

// ShutdownRequested 由 POST /aura/shutdown 触发：界面要求内核收尾后退出。
// Windows 没有 SIGTERM，所以优雅退出统一走这个接口。
var ShutdownRequested = make(chan struct{}, 1)

// Serve 在指定地址启动扩展 API，secret 为空时不鉴权。
func Serve(addr, secret string) error {
	ln, err := net.Listen("tcp", addr)
	if err != nil {
		return err
	}
	srv := &http.Server{Handler: NewHandler(secret), ReadHeaderTimeout: 10 * time.Second}
	go func() { _ = srv.Serve(ln) }()
	return nil
}

// NewHandler 返回带鉴权与 CORS 的扩展 API 路由。
func NewHandler(secret string) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /aura/version", handleVersion)
	mux.HandleFunc("POST /aura/simulate", handleSimulate)
	mux.HandleFunc("POST /aura/probe", handleProbe)
	mux.HandleFunc("POST /aura/ipinfo", handleIPInfo)
	mux.HandleFunc("POST /aura/nat", handleNAT)
	mux.HandleFunc("POST /aura/sitetest", handleSiteTest)
	mux.HandleFunc("POST /aura/connection-check", handleConnection)
	mux.HandleFunc("POST /aura/protection/verify", handleProtectionVerify)
	mux.HandleFunc("POST /aura/isolation/pin", handleIsolationPin)
	mux.HandleFunc("GET /aura/usage", handleUsageQuery)
	mux.HandleFunc("GET /aura/usage/export", handleUsageExport)
	mux.HandleFunc("GET /aura/usage/context", handleUsageContext)
	mux.HandleFunc("POST /aura/usage/context", handleUsageContext)
	mux.HandleFunc("DELETE /aura/usage", handleUsageClear)
	mux.HandleFunc("POST /aura/shutdown", handleShutdown)
	return withCORS(withAuth(secret, mux))
}

func withAuth(secret string, next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if secret == "" || r.Method == http.MethodOptions {
			next.ServeHTTP(w, r)
			return
		}
		token := strings.TrimPrefix(r.Header.Get("Authorization"), "Bearer ")
		if subtle.ConstantTimeCompare([]byte(token), []byte(secret)) != 1 {
			writeError(w, http.StatusUnauthorized, "鉴权失败")
			return
		}
		next.ServeHTTP(w, r)
	})
}

func withCORS(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Access-Control-Allow-Origin", "*")
		w.Header().Set("Access-Control-Allow-Headers", "Authorization, Content-Type")
		w.Header().Set("Access-Control-Allow-Methods", "GET, POST, DELETE, OPTIONS")
		w.Header().Set("Access-Control-Allow-Private-Network", "true")
		if r.Method == http.MethodOptions {
			w.WriteHeader(http.StatusNoContent)
			return
		}
		next.ServeHTTP(w, r)
	})
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func writeError(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]string{"message": msg})
}

func handleVersion(w http.ResponseWriter, _ *http.Request) {
	writeJSON(w, http.StatusOK, map[string]string{"aura": Version, "mihomo": C.Version})
}

func handleShutdown(w http.ResponseWriter, _ *http.Request) {
	select {
	case ShutdownRequested <- struct{}{}:
	default:
	}
	w.WriteHeader(http.StatusNoContent)
}
