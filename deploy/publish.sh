#!/usr/bin/env bash
# Before first run, check the server host key, prepare 0600 relay.env and the pinned Caddy tarball.
set -euo pipefail
cd "$(dirname "$0")/.."
host=${GS_IPV4:?Set GS_IPV4}
[[ $host =~ ^[0-9.]+$ ]]
key=${GS_SSH_KEY:-$HOME/.ssh/gs_flexus_gz}
auth=${GS_ENV_FILE:-$HOME/Library/Application Support/GameServer/relay.env}
opts=(-o BatchMode=yes -o StrictHostKeyChecking=yes -i "$key" -o IdentitiesOnly=yes)
machine=root@"$host"
tag="$(date -u +%Y%m%dT%H%M%SZ)"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
binary=${GS_BINARY:-target/x86_64-unknown-linux-musl/release/game-relay}
cp "$binary" config/games.toml deploy/{Caddyfile,activate.sh,install.sh,backup.py,*.service,*.timer} "$stage/"
(cd "$stage" && shasum -a 256 * >SHA256SUMS)
remote=/root/gs-upload
ssh "${opts[@]}" "$machine" "install -d -m 700 $remote; mkdir -m 700 $remote/$tag"
if [[ -n ${GS_CADDY_ARCHIVE:-} ]]; then
    scp "${opts[@]}" "$GS_CADDY_ARCHIVE" "$machine:$remote/caddy.tgz"
fi
scp "${opts[@]}" "$stage"/* "$machine:$remote/$tag/"
scp "${opts[@]}" "$auth" "$machine:$remote/$tag/relay.env"
echo "Activating $tag"
ssh "${opts[@]}" "$machine" "cd $remote/$tag && ln -s ../caddy.tgz . && bash install.sh $tag $host && cd .. && rm -rf $tag"
