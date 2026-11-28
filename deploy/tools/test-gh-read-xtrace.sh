#!/usr/bin/env bash
# #3155: `bash -x` must never print the private-repo read token, nor the base64 header derived from it, whether
# the token comes from NOEVIA_READ_TOKEN or from the token file. curl and git are PATH shims that record what they
# were given (nothing leaves the machine); the token is a random synthetic marker made here.
# Also pins: the missing-token refusal, xtrace restored only when it was on, and a caller's set -e still in force.
# GH_READ_LIB points the test at another copy of the library.
set -u
here="$(cd -- "$(dirname -- "$0")" && pwd)"
lib="${GH_READ_LIB:-$here/lib/gh-read.sh}"
work="$(mktemp -d "${TMPDIR:-/tmp}/gh-read-xtrace-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/failbin"
chmod 700 "$work"

# curl shim: reads the header from stdin (-H @-) and records it; git shim: records the extra header from the env.
cat > "$work/bin/curl" <<'SHIM'
#!/usr/bin/env bash
cat > "$SHIM_LOG.curl"
printf 'curl-ok\n'
SHIM
cat > "$work/bin/git" <<'SHIM'
#!/usr/bin/env bash
printf '%s\n' "${GIT_CONFIG_VALUE_0:-}" > "$SHIM_LOG.git"
printf 'git-ok\n'
SHIM
cat > "$work/failbin/curl" <<'SHIM'
#!/usr/bin/env bash
cat >/dev/null
exit 22
SHIM
chmod +x "$work/bin/curl" "$work/bin/git" "$work/failbin/curl"
export PATH="$work/bin:$PATH" SHIM_LOG="$work/shim"

tok="ghsynth$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
b64="$(printf 'x-access-token:%s' "$tok" | base64 | tr -d '\n')"
printf '%s\r\n' "$tok" > "$work/token"   # CRLF on purpose: the loader strips the \r
chmod 600 "$work/token"

fails=0; passes=0
check() { if eval "$2"; then passes=$((passes+1)); echo "ok - $1"; else fails=$((fails+1)); echo "FAIL - $1"; fi; }
leaks() { grep -qF -e "$tok" -e "$b64" "$work/out" "$work/err"; }

# run SOURCE CALL [bash flags]: SOURCE env|file|none picks where the token comes from; CALL runs after sourcing.
run() {
  local src="$1" call="$2"; shift 2
  rm -f "$SHIM_LOG".*
  case "$src" in
    env)  env NOEVIA_READ_TOKEN="$tok" NOEVIA_READ_TOKEN_FILE=/nonexistent LIB="$lib" CALL="$call" bash "$@" -c "$script" ;;
    file) env -u NOEVIA_READ_TOKEN NOEVIA_READ_TOKEN_FILE="$work/token" LIB="$lib" CALL="$call" bash "$@" -c "$script" ;;
    none) env -u NOEVIA_READ_TOKEN NOEVIA_READ_TOKEN_FILE=/nonexistent LIB="$lib" CALL="$call" bash "$@" -c "$script" ;;
  esac > "$work/out" 2> "$work/err"
}
# shellcheck disable=SC2016
script='set -eu; . "$LIB"
  eval "$CALL" && rc=0 || rc=$?
  echo "rc=$rc"
  case $- in *x*) echo XTRACE_ON ;; *) echo XTRACE_OFF ;; esac'

for src in env file; do
  run "$src" 'gh_read_curl -fsSL https://codeload.github.com/x/y' -x
  check "$src: gh_read_curl under bash -x: succeeded" 'grep -qx "rc=0" "$work/out" && grep -qx curl-ok "$work/out"'
  check "$src: gh_read_curl under bash -x: tracing really on (not vacuous)" 'grep -q "gh_read_curl" "$work/err"'
  check "$src: gh_read_curl under bash -x: token absent from stdout and stderr" '! leaks'
  check "$src: gh_read_curl: header still reached curl on stdin" 'grep -qxF "Authorization: Bearer $tok" "$SHIM_LOG.curl"'
  check "$src: gh_read_curl: xtrace restored" 'grep -qx XTRACE_ON "$work/out"'

  run "$src" 'gh_read_git ls-remote https://github.com/x/y' -x
  check "$src: gh_read_git under bash -x: succeeded" 'grep -qx "rc=0" "$work/out" && grep -qx git-ok "$work/out"'
  check "$src: gh_read_git under bash -x: tracing really on" 'grep -q "gh_read_git" "$work/err"'
  check "$src: gh_read_git under bash -x: raw and base64 token absent" '! leaks'
  check "$src: gh_read_git: header still reached git" 'grep -qxF "AUTHORIZATION: basic $b64" "$SHIM_LOG.git"'
  check "$src: gh_read_git: xtrace restored" 'grep -qx XTRACE_ON "$work/out"'

  run "$src" 'gh_read_secret_arg' -x
  check "$src: gh_read_secret_arg under bash -x: token absent" '! leaks && grep -q gh_read_secret_arg "$work/err" && grep -q "rc=0$" "$work/out"'
  check "$src: gh_read_secret_arg: xtrace restored" 'grep -qx XTRACE_ON "$work/out"'

  run "$src" 'gh_read_curl -fsSL https://codeload.github.com/x/y'
  check "$src: untraced gh_read_curl: works, xtrace stays off, no leak" 'grep -qx "rc=0" "$work/out" && grep -qx XTRACE_OFF "$work/out" && ! leaks'
done
check "env: gh_read_secret_arg names the env secret" 'run env "gh_read_secret_arg; echo" -x; grep -qx "id=gh_read,env=NOEVIA_READ_TOKEN" "$work/out"'
check "file: gh_read_secret_arg names the file secret" 'run file "gh_read_secret_arg; echo" -x; grep -qx "id=gh_read,src=$work/token" "$work/out"'

# Missing token: a clear refusal, no curl/git run, xtrace restored, and a set -e caller sees the failure.
for call in 'gh_read_curl -fsSL https://x' 'gh_read_git ls-remote https://x' 'gh_read_secret_arg'; do
  run none "$call" -x
  check "no token: '$call' refused with the reason" 'grep -qx "rc=1" "$work/out" && grep -q "no GitHub read token" "$work/err"'
  check "no token: '$call' ran neither curl nor git, xtrace restored" '! ls "$SHIM_LOG".* >/dev/null 2>&1 && grep -qx XTRACE_ON "$work/out"'
done
env -u NOEVIA_READ_TOKEN NOEVIA_READ_TOKEN_FILE=/nonexistent LIB="$lib" \
  bash -x -c 'set -eu; . "$LIB"; gh_read_curl https://x; echo REACHED' > "$work/out" 2> "$work/err"
check "no token under set -e: the caller stops" '! grep -q REACHED "$work/out"'

# A failing curl: its status comes back to the caller (and set -e callers stop), xtrace restored, no leak.
PATH="$work/failbin:$PATH" run env 'gh_read_curl -fsSL https://x' -x
check "failing curl: status 22 returned, xtrace restored, no leak" 'grep -qx "rc=22" "$work/out" && grep -qx XTRACE_ON "$work/out" && ! leaks'

# gh_read_load on its own sets the caller's variable without tracing it.
run file 'gh_read_load; set +x; [ "$gh_read_tok" = "$(cat "$NOEVIA_READ_TOKEN_FILE" | tr -d "\r")" ] && echo LOADED; set -x' -x
check "gh_read_load under bash -x: loads the token (CR stripped) without tracing it" 'grep -qx LOADED "$work/out" && ! grep -qF "$tok" "$work/err"'

echo "$passes passed, $fails failed"
[ "$fails" -eq 0 ]
