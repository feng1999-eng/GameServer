#!/usr/bin/env bash
# Run as root from a private staging directory, with release tag and public IPv4.
set -euo pipefail
[[ $EUID == 0 && $(uname -m) == x86_64 && $1 =~ ^[a-zA-Z0-9_-]+$ ]]
python3 -c 'import ipaddress,sys; ipaddress.IPv4Address(sys.argv[1])' "$2"
sha256sum -c SHA256SUMS
echo '5b8cb7faf8726a2028ad96a66e54e6e81e8f361bc6175e5d22bbd997cc5177fb  caddy.tgz' | sha256sum -c -
base=/opt/game-relay
dst=$base/releases/$1
install -d -m 755 "$base" "$base/releases"
mkdir -m 755 "$dst"
install -d -m 700 /etc/game-relay /var/backups/game-relay
for user in game-relay game-tls; do
    id "$user" >/dev/null 2>&1 || useradd --system --user-group --home-dir "/var/lib/$user" --no-create-home --shell /usr/sbin/nologin "$user"
done
python3 - <<'PYAUTH'
import re,pathlib
if not re.fullmatch(rb"GS_ACCESS=[0-9a-f]{64}\n", pathlib.Path("relay.env").read_bytes()):
    raise SystemExit("Invalid private relay configuration")
PYAUTH
if [[ ! -e /etc/game-relay/relay.env ]]; then
    install -m 600 relay.env /etc/game-relay/
else
    cmp -s relay.env /etc/game-relay/relay.env || { echo 'Private key mismatch'; exit 1; }
fi
(umask 077; printf 'GS_HOST=%s\n' "$2" > /etc/game-relay/tls.env)
tar xzf caddy.tgz caddy
install -m 755 game-relay caddy activate.sh "$dst/"
install -m 644 Caddyfile games.toml *.service *.timer backup.py "$dst/"
cd "$dst"
GS_HOST="$2" ./caddy adapt --config Caddyfile --adapter caddyfile >/dev/null
export GS_ACCESS=$(cut -d= -f2 /etc/game-relay/relay.env)
runuser -u game-relay -- env GS_PORT=17892 GS_PRIVATE=1 GS_CONFIG=games.toml GS_DB=:memory: timeout 3 ./game-relay &
probe=$!
sleep 0.4
curl -fsS http://127.0.0.1:17892/healthz
wait "$probe" || [[ $? == 124 ]]
bash activate.sh "$1"
