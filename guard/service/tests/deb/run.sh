#!/bin/bash
# 在带 systemd 的 Debian 13 容器里测安装包：安装、开机自启、重启服务、授权、升级、隔离开着时卸载。
# 用法：run.sh <安装包.deb>。只动容器自己的网络
set -euo pipefail
DEB="$(realpath "$1")"
DIR="$(cd "$(dirname "$0")" && pwd)"
docker build -q -t aura-deb-test - <<'DOCKER' >/dev/null
FROM debian:13
RUN apt-get update -q >/dev/null && apt-get install -y -q --no-install-recommends systemd systemd-sysv dbus python3 iproute2 procps curl ca-certificates >/dev/null
CMD ["/sbin/init"]
DOCKER
docker rm -f aura-deb >/dev/null 2>&1 || true
docker run -d --name aura-deb --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock -v "$DEB:/app.deb:ro" -v "$DIR/check.py:/check.py:ro" aura-deb-test >/dev/null
trap 'docker rm -f aura-deb >/dev/null 2>&1 || true' EXIT
for _ in $(seq 1 60); do
  state=$(docker exec aura-deb systemctl is-system-running 2>/dev/null || true)
  case "$state" in running|degraded) break ;; esac
  sleep 1
done
docker exec aura-deb bash -c 'apt-get update -q >/dev/null && apt-get install -y -q /app.deb >/tmp/install.log 2>&1 || { tail -20 /tmp/install.log; exit 1; }'
docker exec aura-deb python3 /check.py
