#!/bin/bash
# 在带 systemd 的 Debian 13 容器里测安装包：安装、开机自启、重启服务、授权、升级、隔离开着时卸载。
# 用法：run.sh <安装包.deb>。只动容器自己的网络；跑完核对 binfmt 注册表没被动过
set -euo pipefail
DEB="$(realpath "$1")"
DIR="$(cd "$(dirname "$0")" && pwd)"
# 安装包是什么架构，容器就用什么架构。模拟出来的架构里 systemd 起不来，要在同架构的机器上跑
case "$DEB" in *_arm64.deb) P=linux/arm64 ;; *) P=linux/amd64 ;; esac
docker build -q --platform $P -t aura-deb-test - <<'DOCKER' >/dev/null
FROM debian:13
RUN apt-get update -q >/dev/null && apt-get install -y -q --no-install-recommends systemd systemd-sysv dbus python3 iproute2 procps curl ca-certificates >/dev/null
# binfmt 注册表是整台机器（Docker Desktop 里是整个虚拟机）共用的，容器里的 systemd 启动时会把它清空，
# 之后所有异架构的容器都起不来。把相关单元全部屏蔽，容器里就不会挂上它，跑完再核对一次
RUN systemctl mask systemd-binfmt.service proc-sys-fs-binfmt_misc.automount proc-sys-fs-binfmt_misc.mount
CMD ["/sbin/init"]
DOCKER
binfmt() { docker run --rm --privileged aura-deb-test sh -c 'mount -t binfmt_misc none /proc/sys/fs/binfmt_misc && cd /proc/sys/fs/binfmt_misc && ls -l --time-style=full-iso | grep -v register | sort'; }
docker rm -f aura-deb >/dev/null 2>&1 || true
before="$(binfmt)"
docker run -d --platform $P --name aura-deb --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock -v "$DEB:/app.deb:ro" -v "$DIR/check.py:/check.py:ro" aura-deb-test >/dev/null
trap 'docker rm -f aura-deb >/dev/null 2>&1 || true' EXIT
for _ in $(seq 1 60); do
  state=$(docker exec aura-deb systemctl is-system-running 2>/dev/null || true)
  case "$state" in running|degraded) break ;; esac
  sleep 1
done
docker exec aura-deb bash -c 'apt-get update -q >/dev/null && apt-get install -y -q /app.deb >/tmp/install.log 2>&1 || { tail -20 /tmp/install.log; exit 1; }'
docker exec aura-deb python3 /check.py
docker rm -f aura-deb >/dev/null
[ "$(binfmt)" = "$before" ] || { echo "binfmt 注册表被测试改动了，x64 容器可能起不来，重启 Docker Desktop 可以恢复"; exit 1; }
echo "binfmt 注册表没有变化"
