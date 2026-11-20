# Authenticated reads of the private sbstndalton/noevia* repos (codeload tarballs, git over https, BuildKit builds).
# Sourced, not run. The token is read-only (Contents: read on the five repos) and comes from $NOEVIA_READ_TOKEN (the
# Actions secret of that name) or the host file ${NOEVIA_READ_TOKEN_FILE:-$HOME/.config/noevia/github-read-token}
# (mode 600). It reaches curl on stdin, git through the environment and docker build as a BuildKit secret: never on a
# command line, in a URL, a layer, an ARG/ENV or a log. A missing token is a clear refusal, not an anonymous fetch.

gh_read_token_file() { printf '%s' "${NOEVIA_READ_TOKEN_FILE:-$HOME/.config/noevia/github-read-token}"; }

# gh_read_load: sets gh_read_tok (declare it local in the caller) or prints why not and returns 1.
gh_read_load() {
  local f; f="$(gh_read_token_file)"
  gh_read_tok="${NOEVIA_READ_TOKEN:-}"
  if [ -z "$gh_read_tok" ] && [ -r "$f" ]; then IFS= read -r gh_read_tok < "$f" || true; fi
  gh_read_tok="${gh_read_tok%$'\r'}"
  [ -n "$gh_read_tok" ] && return 0
  echo "error: no GitHub read token for the private noevia repos: set NOEVIA_READ_TOKEN or create $f (mode 600)" >&2
  return 1
}

# gh_read_curl <curl args...>: curl with the Authorization header read from stdin (-H @-).
gh_read_curl() {
  local gh_read_tok; gh_read_load || return 1
  curl -H @- "$@" <<<"Authorization: Bearer $gh_read_tok"
}

# gh_read_git <git args...>: git with an https://github.com/ extra header passed through GIT_CONFIG_* (not argv).
gh_read_git() {
  local gh_read_tok basic; gh_read_load || return 1
  basic="$(printf 'x-access-token:%s' "$gh_read_tok" | base64 | tr -d '\n')"
  GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.https://github.com/.extraheader \
    GIT_CONFIG_VALUE_0="AUTHORIZATION: basic $basic" git "$@"
}

# gh_read_secret_arg: prints the docker build --secret argument for id=gh_read (env= in Actions, src= on a host).
gh_read_secret_arg() {
  local f; f="$(gh_read_token_file)"
  if [ -n "${NOEVIA_READ_TOKEN:-}" ]; then printf '%s' "id=gh_read,env=NOEVIA_READ_TOKEN"; return 0; fi
  [ -r "$f" ] && [ -s "$f" ] && { printf '%s' "id=gh_read,src=$f"; return 0; }
  echo "error: no GitHub read token for the private noevia repos: set NOEVIA_READ_TOKEN or create $f (mode 600)" >&2
  return 1
}
