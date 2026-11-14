package main

import (
  "encoding/json"
  "fmt"
  "os"
  "path/filepath"
  "time"
  "github.com/auraclash/aura-core/aura"
)

func main() {
  dir, err := os.MkdirTemp("/private/tmp/auraclash-audit-20261114", "consent-")
  if err != nil { panic(err) }
  defer os.RemoveAll(dir)
  hour := time.Now().Unix()/3600*3600
  consent := hour + 1800
  record := []map[string]any{{"h":hour, "tag":"synthetic-sub", "kind":"proxy", "node":"synthetic-node", "domain":"before-consent.example", "up":100, "down":900, "conns":1}}
  raw, _ := json.Marshal(record)
  if err := os.WriteFile(filepath.Join(dir, time.Unix(hour,0).UTC().Format("2006-01-02")+".json"), raw, 0600); err != nil {panic(err)}
  aura.StartUsage(dir)
  exported := aura.Usage.Export(consent/3600*3600, hour+3600, "synthetic-sub")
  raw, _ = json.Marshal(exported)
  fmt.Println("consent at minute 30, record collected before consent, exported:", string(raw))
}
