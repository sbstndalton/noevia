# crypt-fixture.sh: sourced by the #3586 tests. crypt_fixture <dir> [DELETE 0|1] makes a synthetic encryption setup in
# <dir> (never a server path): bin/age (a copy of the age under test), recipients.txt with two THROWAWAY post-quantum
# recipients, crypt.conf pinning both, state/, backups/ (0700), a notify stub (notify.log) and a borg stub (borg.args).
# The two throwaway identities go to FIX_ID_DIR: /dev/shm when it is writable (never on a disk), else <dir>/../ids.
# The caller removes FIX_ID_DIR in its EXIT trap (crypt_fixture_cleanup). Exports CRYPT_CONF.
# age comes from AGE_BIN_DIR (age, age-keygen) or PATH. Test data only; nothing here is a real key.
crypt_fixture_tools() {
  FIX_AGE=${AGE_BIN_DIR:+$AGE_BIN_DIR/age}; FIX_AGE=${FIX_AGE:-$(command -v age || true)}
  FIX_KEYGEN=${AGE_BIN_DIR:+$AGE_BIN_DIR/age-keygen}; FIX_KEYGEN=${FIX_KEYGEN:-$(command -v age-keygen || true)}
  [ -x "${FIX_AGE:-}" ] && [ -x "${FIX_KEYGEN:-}" ] || { echo "crypt-fixture: age and age-keygen are needed (AGE_BIN_DIR or PATH)" >&2; return 1; }
}
crypt_fixture_ids() {
  [ -n "${FIX_ID_DIR:-}" ] && [ -d "$FIX_ID_DIR" ] && return 0
  if [ -d /dev/shm ] && [ -w /dev/shm ]; then FIX_ID_DIR=$(mktemp -d /dev/shm/crypt-test-ids.XXXXXX); else FIX_ID_DIR=$(mktemp -d "${TMPDIR:-/tmp}/crypt-test-ids.XXXXXX"); fi
  chmod 700 "$FIX_ID_DIR"
  local i; for i in 1 2 3; do "$FIX_KEYGEN" -pq -o "$FIX_ID_DIR/id$i.txt" 2>/dev/null || return 1; done
  FIX_ID1=$FIX_ID_DIR/id1.txt; FIX_ID2=$FIX_ID_DIR/id2.txt; FIX_ID3=$FIX_ID_DIR/id3.txt   # id3: never a recipient
}
crypt_fixture_cleanup() { [ -n "${FIX_ID_DIR:-}" ] && rm -rf -- "${FIX_ID_DIR:?}"; FIX_ID_DIR=; }
# crypt_fixture_pin <dir>: rewrite the two pins of <dir>/crypt.conf for the files as they are now.
crypt_fixture_pin() {
  local d=$1 a r
  a=$(sha256sum <"$d/bin/age" | cut -c1-64); r=$(sha256sum <"$d/recipients.txt" | cut -c1-64)
  sed -i -e "s/^AGE_SHA256=.*/AGE_SHA256=$a/" -e "s/^RECIPIENTS_SHA256=.*/RECIPIENTS_SHA256=$r/" "$d/crypt.conf"
}
crypt_fixture() {
  local d=$1 del=${2:-1}
  crypt_fixture_tools && crypt_fixture_ids || return 1
  mkdir -p "$d/bin" "$d/state" "$d/backups" && chmod 700 "$d/backups" "$d/state"
  cp "$FIX_AGE" "$d/bin/age"; chmod 755 "$d/bin/age"
  { echo '# QA throwaway recipients (test only)'; "$FIX_KEYGEN" -y "$FIX_ID1"; "$FIX_KEYGEN" -y "$FIX_ID2"; } >"$d/recipients.txt"
  printf '#!/bin/bash\nprintf "%%s\\n" "$*" >>"%s/notify.log"\n' "$d" >"$d/notify"; chmod 755 "$d/notify"
  printf '#!/bin/bash\nprintf "%%s\\n" "$*" >>"%s/borg.args"\n' "$d" >"$d/borg.sh"; chmod 755 "$d/borg.sh"
  cat >"$d/crypt.conf" <<CONF
# QA crypt.conf (synthetic)
AGE=$d/bin/age
AGE_SHA256=x
RECIPIENTS=$d/recipients.txt
RECIPIENTS_SHA256=x
DELETE=$del
STATE=$d/state
BACKUP_ROOT=$d/backups
BORG=$d/borg.sh
NOTIFY=$d/notify
CONF
  crypt_fixture_pin "$d"
  export CRYPT_CONF=$d/crypt.conf
}
