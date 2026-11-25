#!/bin/bash
# 在 Debian 13 容器里跑系统测试：run.sh <aura-isolation（带 test-hooks）> <aura-core>。容器没有外网，不碰宿主机的网络
set -euo pipefail
SERVICE="$(realpath "$1")"; CORE="$(realpath "$2")"; ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
docker build -q -t aura-netns - <<'DOCKER' >/dev/null
FROM debian:13
RUN apt-get update -q >/dev/null && apt-get install -y -q --no-install-recommends nftables iproute2 python3 openssl curl bind9-dnsutils procps util-linux ca-certificates >/dev/null
DOCKER
docker run --rm --privileged --network none -v "$ROOT:/svc:ro" -v "$SERVICE:/in/aura-isolation:ro" -v "$CORE:/in/aura-core:ro" aura-netns bash -c '
  mkdir -p /run/netns; cp /in/aura-isolation /in/aura-core /usr/local/bin/; chmod 755 /usr/local/bin/aura-*
  python3 /svc/tests/netns/run.py /usr/local/bin/aura-isolation /usr/local/bin/aura-core; r=$?
  [ $r = 0 ] || { echo --- 服务日志; tail -20 /tmp/aura-netns/service.log; echo --- 内核日志; tail -20 /run/aura-isolation/core.log; }
  exit $r'
