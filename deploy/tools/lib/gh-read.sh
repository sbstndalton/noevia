# Authenticated reads of the private sbstndalton/noevia* repos (codeload tarballs, git over https, BuildKit builds).
# Sourced, not run. The token is read-only (Contents: read on the five repos) and comes from $NOEVIA_READ_TOKEN (the
# Actions secret of that name) or the host file ${NOEVIA_READ_TOKEN_FILE:-$HOME/.config/noevia/github-read-token}
# (mode 600). It reaches curl on stdin, git through the environment and docker build as a BuildKit secret: never on a
# command line, in a URL, a layer, an ARG/ENV or a log. A missing token is a clear refusal, not an anonymous fetch.
#
# #3155: `bash -x` prints every expanded assignment, test and env prefix. So each public function that touches the
# token, or a value derived from it, is a thin wrapper: it turns xtrace off, runs its _body, and turns xtrace back on
# only if the caller had it on. The wrapper owns the restore, so every return path of the body is covered, and the
# `&& rc=0 || rc=$?` form keeps a caller's `set -e` from leaving the shell with xtrace still off. In exchange
# `set -e` is not in force inside the bodies: they check their own steps and return the failing status.
# deploy/tools/test-gh-read-xtrace.sh pins this.

gh_read_token_file() { printf '%s' "${NOEVIA_READ_TOKEN_FILE:-$HOME/.config/noevia/github-read-token}"; }

# _gh_read_quiet <function> [args...]: runs the function with xtrace off and returns its status.
_gh_read_quiet() {
  local _gh_read_xt=0 _gh_read_rc
  case $- in *x*) _gh_read_xt=1 ;; esac
  set +x
  "$@" && _gh_read_rc=0 || _gh_read_rc=$?
  if [ "$_gh_read_xt" -eq 1 ]; then set -x; fi
  return "$_gh_read_rc"
}

# gh_read_load: sets gh_read_tok (declare it local in the caller) or prints why not and returns 1.
# A caller that expands $gh_read_tok itself must do so with xtrace off (inside _gh_read_quiet).
gh_read_load() { _gh_read_quiet _gh_read_load_body; }
_gh_read_load_body() {
  local f; f="$(gh_read_token_file)"
  gh_read_tok="${NOEVIA_READ_TOKEN:-}"
  if [ -z "$gh_read_tok" ] && [ -r "$f" ]; then IFS= read -r gh_read_tok < "$f" || true; fi
  gh_read_tok="${gh_read_tok%$'\r'}"
  [ -n "$gh_read_tok" ] && return 0
  echo "error: no GitHub read token for the private noevia repos: set NOEVIA_READ_TOKEN or create $f (mode 600)" >&2
  return 1
}

# gh_read_curl <curl args...>: curl with the Authorization header read from stdin (-H @-).
gh_read_curl() { _gh_read_quiet _gh_read_curl_body "$@"; }
_gh_read_curl_body() {
  local gh_read_tok; _gh_read_load_body || return 1
  curl -H @- "$@" <<<"Authorization: Bearer $gh_read_tok"
}

# gh_read_git <git args...>: git with an https://github.com/ extra header passed through GIT_CONFIG_* (not argv).
# git runs with xtrace off as well: the traced env prefix would show the derived header.
gh_read_git() { _gh_read_quiet _gh_read_git_body "$@"; }
_gh_read_git_body() {
  local gh_read_tok basic; _gh_read_load_body || return 1
  basic="$(printf 'x-access-token:%s' "$gh_read_tok" | base64 | tr -d '\n')" || return 1
  GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.https://github.com/.extraheader \
    GIT_CONFIG_VALUE_0="AUTHORIZATION: basic $basic" git "$@"
}

# gh_read_secret_arg: prints the docker build --secret argument for id=gh_read (env= in Actions, src= on a host).
# Quiet too: the traced `[ -n ... ]` test would print the token taken from the environment.
gh_read_secret_arg() { _gh_read_quiet _gh_read_secret_arg_body; }
_gh_read_secret_arg_body() {
  local f; f="$(gh_read_token_file)"
  if [ -n "${NOEVIA_READ_TOKEN:-}" ]; then printf '%s' "id=gh_read,env=NOEVIA_READ_TOKEN"; return 0; fi
  [ -r "$f" ] && [ -s "$f" ] && { printf '%s' "id=gh_read,src=$f"; return 0; }
  echo "error: no GitHub read token for the private noevia repos: set NOEVIA_READ_TOKEN or create $f (mode 600)" >&2
  return 1
}
