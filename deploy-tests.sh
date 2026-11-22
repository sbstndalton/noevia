#!/usr/bin/env bash
# Local mirror of noevia ci.yml "Deploy tooling shell/wrapper tests" + change guards. Run from repo root.
cd "$1" || exit 2
export TMPDIR=$(mktemp -d)
pass=0; fail=0; failed=()
run() { local log; log=$(mktemp); if timeout 900 bash -c "$1" >"$log" 2>&1; then pass=$((pass+1)); echo "ok   $1"; else echo "FAIL $1 (exit $?)"; tail -15 "$log" | cut -c1-240; fail=$((fail+1)); failed+=("$1"); fi; }
run '[ ! -e clients/macos ]'
run 'for p in apps/web services/diary services/docling services/laya services/model-manager services/ocr services/code-sandbox; do [ ! -e $p ] || exit 1; done'
run 'for n in routes.toml "one owner" "proxy is deleted" "no interposer"; do grep -qi -- "$n" docs/adr-0001-rust-and-repo-split.md || exit 1; done'
run 'python3 deploy/preflight/test_wrapper.py'
command -v php >/dev/null && run 'php deploy/preflight/test_check.php' || echo "n/a  php deploy/preflight/test_check.php (no php on host)"
run 'python3 deploy/nextcloud/test_repair_push.py'
run "python3 -m unittest discover -v -s deploy/tests -p 'test_*.py'"
for s in deploy/tools/test-code-actions-qualification.sh deploy/tools/test-build-web-release.sh deploy/release-kit/tests/test-web-kit.sh deploy/release-kit/tests/test-diary-kit.sh deploy/tools/test-diary-image-guard.sh deploy/tools/test-check-diary-image-native.sh deploy/tools/test-check-services-rs-pins.sh deploy/tools/test-check-egress-ref.sh deploy/tools/test-source-startup-pairing.sh deploy/tools/test-dav-listener-pairing.sh deploy/tools/test-chat-mirror-pairing.sh deploy/tools/test-reranker-pairing.sh deploy/tools/test-assemble-release.sh deploy/tools/test-check-mains-assemble.sh deploy/tools/test-residual-fallback-pairing.sh deploy/tools/test-web-supervisor.sh deploy/tools/test-auto-roles-pairing.sh deploy/tools/test-seed-search-trusted.sh deploy/tools/test-sidecar-restart-alert.sh deploy/tools/test-flags.sh deploy/tools/test-docs-prototypes.sh deploy/tools/test-remote-services-xtrace.sh deploy/tools/test-release-idle-jobs.sh; do run "bash $s"; done
run 'node deploy/tools/test-chat-turn-events.cjs'
for sh in bash dash sh; do command -v $sh >/dev/null && run "$sh deploy/tools/test-rs-capability.sh"; done
command -v docker >/dev/null && run 'make compose-check' || echo "n/a  make compose-check (no docker on host)"
echo "SUMMARY pass=$pass fail=$fail"; for f in "${failed[@]}"; do echo "FAILED: $f"; done
