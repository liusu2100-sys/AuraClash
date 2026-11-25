#!/bin/sh
set -e
case "$1" in
    remove|deconfigure)
        # 卸载前先恢复普通网络，不能把用户留在断网里
        if [ -e /var/lib/aura-isolation/journal.json ] || nft list table inet aura_isolation >/dev/null 2>&1; then
            /usr/libexec/aura-isolation/aura-isolation recover || nft delete table inet aura_isolation || true
        fi
        if [ -d /run/systemd/system ]; then
            systemctl disable --now aura-isolation.service >/dev/null 2>&1 || true
        fi
        ;;
esac
exit 0
