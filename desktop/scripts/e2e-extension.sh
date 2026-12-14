#!/bin/bash
# Fake extension (bitwarden-ipc as BrowserBackground) -> real unseal-nm-host (NM framing) -> agent (DesktopRenderer).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q --workspace --features unseal-agent/insecure-dev
T=target/debug
export UNSEAL_DATA_DIR="$(mktemp -d)"
KEY="AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0+Pw=="
$T/unseal-agent --headless --insecure-file-store --insecure-dev-unlock --insecure-any-browser --dev-key "$KEY" --dev-delay-ms 1500 2>"$UNSEAL_DATA_DIR/agent.log" &
AGENT=$!
trap 'kill $AGENT 2>/dev/null || true' EXIT
for i in $(seq 50); do [ -S "$UNSEAL_DATA_DIR/ipc.sock" ] && break; sleep 0.1; done
echo "== Chrome-style args"; $T/fake-extension --nm-host $T/unseal-nm-host --expect-key "$KEY" --expect-status Available -- chrome-extension://nngceckbapebfimnlniiiahkandclblb/
echo "== Firefox-style args"; $T/fake-extension --nm-host $T/unseal-nm-host --expect-key "$KEY" -- /x/com.8bit.bitwarden.json '{446900e4-71c2-419f-a6a7-df9c091e268b}'
echo "== agent log"; grep -v "^$" "$UNSEAL_DATA_DIR/agent.log" | sed 's/^/  /'
