package main

import (
 "bytes"
 "encoding/json"
 "fmt"
 "net/http/httptest"
 "os"
 "github.com/auraclash/aura-core/aura"
 C "github.com/metacubex/mihomo/constant"
 "github.com/metacubex/mihomo/hub"
 "github.com/metacubex/mihomo/hub/executor"
)

func main() {
 dir,err:=os.MkdirTemp("/private/tmp/auraclash-audit-20261114","probe-race-")
 if err!=nil {panic(err)}
 defer os.RemoveAll(dir)
 C.SetHomeDir(dir)
 if err:=hub.Parse([]byte("mixed-port: 0\nmode: direct\nrules:\n  - MATCH,DIRECT\n"));err!=nil {panic(err)}
 defer executor.Shutdown()
 names:=[]string{}
 for i:=0;i<2000;i++ {names=append(names,"DIRECT",fmt.Sprintf("missing-%d",i))}
 body,_:=json.Marshal(map[string]any{"proxies":names,"services":[]string{"synthetic-unknown-service"},"timeoutMs":1})
 w:=httptest.NewRecorder()
 req:=httptest.NewRequest("POST","/aura/probe",bytes.NewReader(body))
 req.Header.Set("Authorization","Bearer synthetic")
 aura.NewHandler("synthetic").ServeHTTP(w,req)
 fmt.Println("probe status",w.Code)
}
