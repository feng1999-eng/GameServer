#!/usr/bin/env bash
set -euo pipefail
base=/opt/game-relay
[[ $EUID == 0 && $1 =~ ^[a-zA-Z0-9_-]+$ ]]
dst="$base/releases/$1"
[[ -f $dst/game-relay && -f $dst/Caddyfile ]]
previous=$(readlink -f "$base/current" || true)
if [[ -f /var/lib/game-relay/saves.db ]]; then
    python3 -B "$dst/backup.py"
fi
switch_release(){
    ln -sfn "$1" "$base/new" || return 1
    mv -Tf "$base/new" "$base/current" || return 1
    for unit in game-relay.service game-tls.service game-backup.service game-backup.timer; do
        install -m 644 "$1/$unit" "/etc/systemd/system/$unit" || return 1
    done
    systemctl daemon-reload && systemctl enable game-relay game-tls game-backup.timer &&
    systemctl restart game-relay game-tls game-backup.timer &&
    sleep 0.4 && curl -fsS --retry 4 --retry-connrefused --retry-delay 1 http://127.0.0.1:17890/healthz &&
    systemctl is-active --quiet game-tls
}
if ! switch_release "$dst"; then
    if [[ -d $previous && $previous != "$base/current" && $previous != "$dst" ]]; then
        switch_release "$previous"
    fi
    exit 1
fi
