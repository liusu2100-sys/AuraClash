#!/bin/sh
set -e
if [ "$1" = purge ]; then
    rm -rf /etc/aura-isolation /var/lib/aura-isolation
fi
if [ -d /run/systemd/system ]; then
    systemctl daemon-reload || true
fi
exit 0
