#!/usr/bin/env bash
# Tests for deploy/tools/check-service-binaries.sh (synthetic git repo + fake docker shim).
set -euo pipefail

here="$(cd -- "$(dirname -- "$0")" && pwd)"
chk="$here/check-service-binaries.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/check-service-binaries-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

# Create a synthetic git repo with two commits: C1 (initial) and C2 (adds /gate/v1/agent-status + GATE_AGENT_STATUS_FILE).
repo="$work/repo"
mkdir -p "$repo/services/model-manager" "$repo/rs/bins/noevia-inference-gate/src" "$repo/rs/bins/noevia-model-manager/src"
git -C "$repo" init -q
git -C "$repo" config user.email "test@example.invalid"
git -C "$repo" config user.name "Test"

cat <<'RS' > "$repo/rs/bins/noevia-inference-gate/src/lib.rs"
pub const HEALTH: &str = "/gate/v1/health";
pub const QUEUE: &str = "/internal/queue";
RS
cat <<'RS' > "$repo/rs/bins/noevia-inference-gate/src/env.rs"
pub const UPSTREAM: &str = "GATE_UPSTREAM";
pub const AGENT_TOK: &str = "INFERENCE_GATE_AGENT_TOKEN";
RS
echo "fn main() {}" > "$repo/rs/bins/noevia-model-manager/src/main.rs"
git -C "$repo" add .
git -C "$repo" commit -q -m "c1: initial"
C1="$(git -C "$repo" rev-parse HEAD)"

cat <<'RS' > "$repo/rs/bins/noevia-inference-gate/src/agent_status.rs"
pub const PATH: &str = "/gate/v1/agent-status";
RS
cat <<'RS' >> "$repo/rs/bins/noevia-inference-gate/src/env.rs"
pub const STATUS_FILE: &str = "GATE_AGENT_STATUS_FILE";
RS
cat <<DF > "$repo/services/model-manager/Dockerfile"
FROM rust:1.99-slim-bookworm AS gguf-meta
ARG NOEVIA_RS_REF=$C1
ARG NOEVIA_RS_SHA256=$(printf "a%.0s" $(seq 64))
ARG NOEVIA_RS_SUBTREE=rs
DF
git -C "$repo" add .
git -C "$repo" commit -q -m "c2: add agent-status without bumping pin"
C2="$(git -C "$repo" rev-parse HEAD)"

# Commit C3 bumps NOEVIA_RS_REF to C2 (simulating fresh pin).
cat <<DF > "$repo/services/model-manager/Dockerfile"
FROM rust:1.99-slim-bookworm AS gguf-meta
ARG NOEVIA_RS_REF=$C2
ARG NOEVIA_RS_SHA256=$(printf "b%.0s" $(seq 64))
ARG NOEVIA_RS_SUBTREE=rs
DF
git -C "$repo" add .
git -C "$repo" commit -q -m "c3: bump NOEVIA_RS_REF to C2"
C3="$(git -C "$repo" rev-parse HEAD)"

# Fake docker shim controlled via env vars.
fakebin="$work/bin"
mkdir -p "$fakebin"
cat <<'SH' > "$fakebin/docker"
#!/usr/bin/env bash
set -euo pipefail
case "${1:-}" in
  inspect)
    printf "%s\n" "${FAKE_OCI_REV:-}"
    ;;
  run)
    if printf "%s\n" "$@" | grep -q "model-manager.rs-ref"; then
      [ -n "${FAKE_RS_REF_STAMP:-}" ] || exit 1
      printf "%s\n" "$FAKE_RS_REF_STAMP"
    elif printf "%s\n" "$@" | grep -q -- "--features"; then
      printf "%s\n" "${FAKE_MM_FEATURES:-}"
    else
      exit 1
    fi
    ;;
  create)
    echo "fake-cid-123"
    ;;
  cp)
    dest="${3:?}"
    [ -f "${FAKE_GATE_BIN:-}" ] || exit 1
    cp "$FAKE_GATE_BIN" "$dest"
    ;;
  rm)
    ;;
  *)
    exit 1
    ;;
esac
SH
chmod +x "$fakebin/docker"

# Fake gate binaries: fresh (has all C2/C3 strings) vs stale (missing agent-status & GATE_AGENT_STATUS_FILE).
printf "ELF /gate/v1/health /internal/queue /gate/v1/agent-status GATE_UPSTREAM INFERENCE_GATE_AGENT_TOKEN GATE_AGENT_STATUS_FILE\n" > "$work/gate-fresh"
printf "ELF /gate/v1/health /internal/queue GATE_UPSTREAM INFERENCE_GATE_AGENT_TOKEN\n" > "$work/gate-stale"

passes=0
fails=0
run_case() {
  local name="$1" want="$2" grep_re="$3"; shift 3
  local out rc
  set +e
  out="$(PATH="$fakebin:$PATH" bash "$chk" "$@" 2>&1)"
  rc=$?
  set -e
  if { [ "$want" = "0" ] && [ "$rc" -eq 0 ]; } || { [ "$want" = "1" ] && [ "$rc" -ne 0 ] && grep -Eq "$grep_re" <<<"$out"; }; then
    passes=$((passes + 1))
    echo "ok - $name"
  else
    fails=$((fails + 1))
    echo "FAIL - $name (rc=$rc, want=$want): $out" >&2
  fi
}

# 1. Happy path: C3 has pin=C2 (no rs drift between C2 and C3), OCI rev=C3, stamp=C2, fresh binary.
FAKE_OCI_REV="$C3" FAKE_RS_REF_STAMP="$C2" FAKE_MM_FEATURES="native-routing" FAKE_GATE_BIN="$work/gate-fresh" \
  run_case "fresh pin + matching stamp + full binary passes" 0 - \
  --service model-manager --image fake:fresh --kit-commit "$C3" --repo "$repo"

# 2. Stale Dockerfile pin (C2 changed gate src without bumping NOEVIA_RS_REF from C1).
git -C "$repo" checkout -q "$C2"
FAKE_OCI_REV="$C2" FAKE_RS_REF_STAMP="$C1" FAKE_MM_FEATURES="native-routing" FAKE_GATE_BIN="$work/gate-fresh" \
  run_case "stale NOEVIA_RS_REF pin fails closed" 1 "NOEVIA_RS_REF.*is stale" \
  --service model-manager --image fake:stalepin --kit-commit "$C2" --repo "$repo"
git -C "$repo" checkout -q "$C3"

# 3. Stale gate binary (missing /gate/v1/agent-status and GATE_AGENT_STATUS_FILE).
FAKE_OCI_REV="$C3" FAKE_RS_REF_STAMP="$C2" FAKE_MM_FEATURES="native-routing" FAKE_GATE_BIN="$work/gate-stale" \
  run_case "stale gate binary missing route/env fails closed" 1 "missing routes.*agent-status" \
  --service model-manager --image fake:stalebin --kit-commit "$C3" --repo "$repo"

# 4. Missing rs-ref stamp inside image.
FAKE_OCI_REV="$C3" FAKE_RS_REF_STAMP="" FAKE_MM_FEATURES="native-routing" FAKE_GATE_BIN="$work/gate-fresh" \
  run_case "missing model-manager.rs-ref stamp fails closed" 1 "model-manager.rs-ref" \
  --service model-manager --image fake:nostamp --kit-commit "$C3" --repo "$repo"

# 5. Mismatched OCI revision.
FAKE_OCI_REV="$C1" FAKE_RS_REF_STAMP="$C2" FAKE_MM_FEATURES="native-routing" FAKE_GATE_BIN="$work/gate-fresh" \
  run_case "mismatched OCI revision fails closed" 1 "org.opencontainers.image.revision" \
  --service model-manager --image fake:badoci --kit-commit "$C3" --repo "$repo"

# 6. Missing native-routing feature on model-manager.
FAKE_OCI_REV="$C3" FAKE_RS_REF_STAMP="$C2" FAKE_MM_FEATURES="native-logs" FAKE_GATE_BIN="$work/gate-fresh" \
  run_case "missing native-routing feature fails closed" 1 "missing native-routing" \
  --service model-manager --image fake:nomm --kit-commit "$C3" --repo "$repo"

echo "$passes passed, $fails failed"
[ "$fails" -eq 0 ]
