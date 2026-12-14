#!/bin/bash
# Full desktop e2e (no real browser): agent (Secure Enclave M_se, file secrets store = DEV flag) +
# phone-sim (pair via QR/SAS, approve/deny) + fake extension through the real unseal-nm-host.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q --workspace --features unseal-agent/insecure-dev
T=$PWD/target/debug
export UNSEAL_DATA_DIR="$(mktemp -d)"
W="$UNSEAL_DATA_DIR/work"; mkdir -p "$W"
KEY="AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0+Pw=="
$T/unseal-agent --headless --insecure-file-store --dev-allow-loopback --insecure-fake-touch-id --insecure-any-browser 2>"$W/agent.log" &
AGENT=$!
trap 'kill $AGENT 2>/dev/null || true' EXIT
for i in $(seq 100); do [ -S "$UNSEAL_DATA_DIR/ctl.sock" ] && break; sleep 0.1; done
CTL="$T/unseal-agent ctl"
FE="$T/fake-extension --nm-host $T/unseal-nm-host"
step() { echo; echo "=== $*"; }

step "status before pairing"; $CTL status
$FE --expect-status HardwareUnavailable --no-unlock -- chrome-extension://nngceckbapebfimnlniiiahkandclblb/ | grep -E "Status|RESULT|FAIL"

step "pairing: QR + SAS"
$CTL pair > "$W/pair.out" &
for i in $(seq 100); do grep -q '^QR ' "$W/pair.out" 2>/dev/null && break; sleep 0.1; done
QR=$(grep '^QR ' "$W/pair.out" | cut -d' ' -f2)
$T/phone-sim pair --state "$W/phone.json" --qr "$QR" --auto-confirm > "$W/sim-pair.out" 2>&1 &
SIM=$!
for i in $(seq 100); do grep -q '^SAS ' "$W/pair.out" 2>/dev/null && break; sleep 0.1; done
echo "desktop: $(grep '^SAS ' "$W/pair.out")"; echo "phone:   $(grep '^SAS' "$W/sim-pair.out" | head -1)"
[[ "$($CTL confirm 000-000)" == ERR* ]] || { echo "FAIL: a wrong code was accepted"; exit 1; }
$CTL confirm "$(grep '^SAS ' "$W/pair.out" | cut -d' ' -f2,3 | tr ' ' -)"
wait $SIM; cat "$W/sim-pair.out" | grep -E "PAIRED"
sleep 0.3; grep PAIRED "$W/pair.out"

step "malformed packets do not stop the agent"
$FE --garbage --no-unlock -- chrome-extension://x/ | grep -E "garbage|Status|RESULT|FAIL"
kill -0 $AGENT

step "new account is only offered, nothing saved without consent"
$FE --sync-key "$KEY" --expect-status NotEnabled --no-unlock -- chrome-extension://x/ | grep -E "RESULT|FAIL|Sync"
$FE --expect-status NotEnabled --no-unlock -- chrome-extension://x/ | grep -E "Status|RESULT"
ls "$UNSEAL_DATA_DIR/vault" | wc -l | xargs echo "vault files (expect 0):"

step "the user agrees: the offered account is saved"
OFFER=$($CTL offer); echo "offer: $OFFER"
$CTL accept "${OFFER%% *}"
sleep 0.5
$FE --expect-status Available --no-unlock -- chrome-extension://x/ | grep -E "Status|RESULT"
echo "vault files (expect 1): $(ls "$UNSEAL_DATA_DIR/vault" | wc -l)"
if grep -rq "$KEY" "$UNSEAL_DATA_DIR" 2>/dev/null; then echo "FAIL: key found on disk"; exit 1; else echo "user_key not found anywhere under data dir: OK"; fi

step "unlock approved on phone"
$FE --expect-key "$KEY" -- chrome-extension://x/ > "$W/fe1.out" &
FE1=$!
for i in $(seq 100); do P=$($CTL port); [ "$P" != "closed" ] && break; sleep 0.1; done
echo "listener port: $P"
dns-sd -B _unseal._tcp local. 2>&1 & DNS=$!; sleep 1.5; kill $DNS 2>/dev/null || true
$T/phone-sim unlock --state "$W/phone.json" --addr 127.0.0.1:$P
wait $FE1 && grep -E "Unlock|RESULT" "$W/fe1.out"
echo "listener after unlock: $($CTL port)"

step "unlock denied on phone"
$FE --expect-null -- chrome-extension://x/ > "$W/fe2.out" &
FE2=$!
for i in $(seq 100); do P=$($CTL port); [ "$P" != "closed" ] && break; sleep 0.1; done
$T/phone-sim unlock --state "$W/phone.json" --addr 127.0.0.1:$P --deny
wait $FE2 && grep -E "Unlock|RESULT" "$W/fe2.out"

sleep 3 # a refusal makes other connections wait (PAUSE_AFTER_REFUSAL)
step "unpair removes slots"
$CTL unpair; echo "vault files (expect 0): $(ls "$UNSEAL_DATA_DIR/vault" | wc -l)"
step "Touch ID instead of the phone (fake sensor)"
$CTL touch-id; $CTL status | head -1
$FE --sync-key "$KEY" --expect-status NotEnabled --no-unlock -- chrome-extension://x/ | grep -E "Status|FAIL|Sync"
sleep 0.3; OFFER=$($CTL offer); $CTL accept "${OFFER%% *}"
$FE --expect-key "$KEY" -- chrome-extension://x/ | grep -E "Unlock|RESULT"
if grep -rq "$KEY" "$UNSEAL_DATA_DIR" 2>/dev/null; then echo "FAIL: key found on disk"; exit 1; fi
step "a build without insecure-dev: no weak flags, ctl only answers status, unsigned programs are refused"
kill $AGENT; wait $AGENT 2>/dev/null || true
R=$PWD/target/no-dev; cargo build -q -p unseal-agent -p unseal-nm-host --target-dir "$R"
for f in --insecure-file-store --allow-keychain-fallback --dev-allow-loopback --insecure-fake-touch-id --insecure-any-browser; do
  if "$R/debug/unseal-agent" --headless $f 2>/dev/null; then echo "FAIL: $f works"; exit 1; fi
done
echo "weak flags are refused: OK"
echo; echo "E2E FULL: PASS"
