#!/usr/bin/env bash
# Probe the public routes without credentials. Keep all error responses out of logs.
set -euo pipefail
host=${GS_IPV4:?Set GS_IPV4}
[[ $host =~ ^[0-9.]+$ ]]
base=https://$host
opts=(--silent --show-error --noproxy '*' --max-time 8)
[[ "$(curl "${opts[@]}" -f "$base/healthz")" == ok ]]
for resource in / /healthz /ws /v1/saves/ninjareel/0; do
    [[ $(curl "${opts[@]}" -o /dev/null -w '%{http_code}' "http://$host$resource") == 404 ]]
done
[[ $(curl "${opts[@]}" -o /dev/null -w '%{http_code}' "$base/") == 404 ]]
[[ $(curl "${opts[@]}" -o /dev/null -w '%{http_code}' "$base/v1/saves/ninjareel/0") == 401 ]]
echo "HTTPS health verified. Ordinary HTTP and unauthenticated save access denied."
if [[ ${1:-} == --admin ]]; then
    ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o IdentitiesOnly=yes -i "${GS_SSH_KEY:-$HOME/.ssh/gs_flexus_gz}" "root@$host" 'bash -se' <<'PROBE'
    readlink -f /opt/game-relay/current
    for unit in game-relay game-tls game-backup.timer; do
        systemctl is-enabled --quiet "$unit"
        systemctl is-active --quiet "$unit"
        systemctl show "$unit" -p Id,ActiveState,NRestarts,MemoryCurrent
    done
    systemctl list-timers game-backup.timer --no-pager
    python3 - <<'PY'
from pathlib import Path
import sqlite3
results=sorted(Path("/var/backups/game-relay").glob("*.db"))
if not results:
    raise SystemExit("No completed backup yet")
if sqlite3.connect(results[-1].as_uri()+"?mode=ro",uri=True).execute("PRAGMA integrity_check").fetchall()!=[("ok",)]:
    raise SystemExit("Backup integrity error")
print("Last backup OK", results[-1].name)
PY
PROBE
fi
