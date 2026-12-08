#!/bin/sh
# Let agents on an SSH host publish to this desktop's companion.
#
# Usage: scripts/remote-setup.sh <ssh-target> [workspace-title]
#
# Run on the desktop. Safe to rerun: it reuses the host's connection file and
# replaces the MCP entry. Needs a release build. See README, "Agents on other
# machines".
set -eu

target=${1:?usage: $0 <ssh-target> [workspace-title]}
title=${2:-$target}
port=17331
repo=$(cd "$(dirname "$0")/.." && pwd)
bin=${ATW_BIN:-$repo/target/release/atw}
name=$(printf '%s' "$target" | tr -c 'A-Za-z0-9._-' '_')
local_conn="$HOME/.config/atw/$name.atw.json"
remote_conn=".config/atw/$name.atw.json"
ssh_opts="-o BatchMode=yes -o ConnectTimeout=10"

[ -x "$bin" ] || { echo "Build first: cargo build --release --locked (or set ATW_BIN)" >&2; exit 1; }

# 1. One workspace per host, created once.
if [ ! -f "$local_conn" ]; then
  mkdir -p "$(dirname "$local_conn")"
  "$bin" workspace create --title "$title" --out "$local_conn"
fi

# 2. The binary and the workspace credential (never the owner credential).
ssh $ssh_opts "$target" 'mkdir -p ~/.local/bin && install -d -m 700 ~/.config/atw'
# Upload beside the old binary and rename: a running `atw mcp` keeps the file busy.
scp -q $ssh_opts "$bin" "$target:.local/bin/atw.new"
ssh $ssh_opts "$target" 'mv -f ~/.local/bin/atw.new ~/.local/bin/atw'
scp -q $ssh_opts "$local_conn" "$target:$remote_conn"
ssh $ssh_opts "$target" "chmod 600 ~/$remote_conn"

# 3. A persistent reverse forward, independent of any terminal or herdr attach.
# Install the template only if none exists (dotfiles may already provide it).
if ! systemctl --user cat atw-forward@.service >/dev/null 2>&1; then
  mkdir -p "$HOME/.config/systemd/user"
  cp "$repo/scripts/atw-forward@.service" "$HOME/.config/systemd/user/"
  systemctl --user daemon-reload
fi
systemctl --user enable --now "atw-forward@$target.service"
for _ in 1 2 3 4 5 6 7 8 9 10; do
  ssh $ssh_opts "$target" "curl -fs http://127.0.0.1:$port/health >/dev/null" && break
  sleep 1
done || true
ssh $ssh_opts "$target" "curl -fs http://127.0.0.1:$port/health >/dev/null" \
  || { echo "Forward not reachable on $target:$port; see: journalctl --user -u atw-forward@$target" >&2; exit 1; }

# 4. Register the MCP server for Claude Code and Antigravity (agy) on the host, if present.
mcp="\$HOME/.local/bin/atw --connection \$HOME/$remote_conn --url http://127.0.0.1:$port mcp"
ssh $ssh_opts "$target" "
  claude=\$(command -v claude || echo \$HOME/.local/bin/claude)
  agy=\$(command -v agy || echo \$HOME/.local/bin/agy)
  if [ -x \"\$claude\" ]; then \"\$claude\" mcp remove -s user visuals >/dev/null 2>&1 || true
    \"\$claude\" mcp add -s user visuals -- $mcp; fi
  # agy mcp add replaces an existing entry of the same name.
  if [ -x \"\$agy\" ]; then \"\$agy\" mcp add visuals -- $mcp; fi
  if [ ! -x \"\$claude\" ] && [ ! -x \"\$agy\" ]; then
    echo 'Neither claude nor agy found on host; MCP command:'; echo \"  $mcp\"; fi"

echo "Ready: agents on $target can publish with the 'visuals' MCP tools."
