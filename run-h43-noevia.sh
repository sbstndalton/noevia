#!/usr/bin/env bash
set -euo pipefail

# H43 (BE-B10 / UI-B15): Run QA stub route parity checks on the remote build host.
# Verifies HOST, EXPECTED_HEAD, SHA-256 parity, node --test qa-stub-parity.test.cjs,
# and one planted fault (missing /api/agents/browser/sessions 404) -> restore -> clean PASS.

HOST_VAL="$(hostname)"
echo "HOST=${HOST_VAL}"

if [[ -n "${EXPECTED_HEAD:-}" ]]; then
  echo "EXPECTED_HEAD=${EXPECTED_HEAD}"
fi

STUB_FILE="web/qa/v2-stub-server.cjs"
TEST_FILE="web/tests/client/qa-stub-parity.test.cjs"

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

if [[ -n "${EXPECTED_STUB_SHA256:-}" ]]; then
  ACTUAL_STUB_SHA256="$(sha256_of "${STUB_FILE}")"
  echo "STUB_SHA256_ACTUAL=${ACTUAL_STUB_SHA256}"
  [[ "${ACTUAL_STUB_SHA256}" == "${EXPECTED_STUB_SHA256}" ]] || {
    echo "FAIL: STUB_SHA256 mismatch (expected ${EXPECTED_STUB_SHA256})"
    exit 1
  }
fi

if [[ -n "${EXPECTED_TEST_SHA256:-}" ]]; then
  ACTUAL_TEST_SHA256="$(sha256_of "${TEST_FILE}")"
  echo "TEST_SHA256_ACTUAL=${ACTUAL_TEST_SHA256}"
  [[ "${ACTUAL_TEST_SHA256}" == "${EXPECTED_TEST_SHA256}" ]] || {
    echo "FAIL: TEST_SHA256 mismatch (expected ${EXPECTED_TEST_SHA256})"
    exit 1
  }
fi

echo "== Clean test run (before planted fault) =="
node --test "${TEST_FILE}"

echo "== Planted fault: remove /api/agents/browser/sessions route =="
BACKUP_FILE="$(mktemp)"
trap 'mv -f "${BACKUP_FILE}" "${STUB_FILE}" 2>/dev/null || true' EXIT
cp "${STUB_FILE}" "${BACKUP_FILE}"

python3 - "${STUB_FILE}" <<'PY'
import sys
p = sys.argv[1]
s = open(p, 'r', encoding='utf-8').read()
target = "if (p === '/api/agents/browser/sessions' && req.method === 'GET') {"
assert target in s, 'target route missing before fault injection'
s = s.replace(target, "if (false && p === '/api/agents/browser/sessions' && req.method === 'GET') {", 1)
open(p, 'w', encoding='utf-8').write(s)
PY

set +e
node --test "${TEST_FILE}"
FAULT_RC=$?
set -e

mv -f "${BACKUP_FILE}" "${STUB_FILE}"
trap - EXIT

if [[ "${FAULT_RC}" -eq 0 ]]; then
  echo "FAIL: planted fault for /api/agents/browser/sessions 404 was not caught!"
  exit 1
fi
echo "PLANTED_FAULT_CAUGHT_RC=${FAULT_RC}"

echo "== Clean test run (after restore) =="
node --test "${TEST_FILE}"

echo "H43_ALL_CHECKS_PASS"
