#!/bin/sh
set -e
if [ "$1" = configure ]; then
    getent passwd aura-isolation >/dev/null || useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin aura-isolation
    if [ -d /run/systemd/system ]; then
        systemctl daemon-reload || true
        systemctl enable aura-isolation.service >/dev/null 2>&1 || true
        # 升级时隔离可能开着：重启只换程序，阻断规则一直在
        systemctl restart aura-isolation.service || true
    fi
fi
exit 0
