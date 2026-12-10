#!/bin/bash
# install-backup-crypt.sh : installs the #3586 backup encryption on the backup host (Unraid), as root. Read RUNBOOK-3586.md.
#
#   install-backup-crypt.sh install --age-tarball <age-v1.3.2-linux-amd64.tar.gz> --recipients <public lines> [--dry-run]
#   install-backup-crypt.sh verify                     (read-only: installed parts, pins, setup, retention; exit 1 on ANY failure)
#   install-backup-crypt.sh hooks-set|hooks-restore [--dry-run]   (set the three plugin hook fields / put the remembered ones back)
#   install-backup-crypt.sh timing <file on the backup disk> [--dry-run]   (plan step 2: how long age takes there)
#   install-backup-crypt.sh uninstall [--dry-run]      (refuses while a plugin hook still names these scripts)
#
# install: checks the age release tarball against the pinned sha256, then the age binary inside it against its pin;
# checks the recipients file (only age1pq1 public lines and comments, at least 2, never a private key) and keeps only
# its public lines; puts the binary and recipients.txt in /boot/config/age/ (the flash; the go file copies the binary
# to /usr/local/bin/age-3586 at boot (a pre-existing /usr/local/bin/age is never touched): one marked block, added once); puts the scripts and crypt.conf (DELETE=0: plaintext
# is kept until the owner has decrypted a full real set, plan step 7) in /mnt/docker/appdata/media-stack-maintenance/
# backup-crypt/ (0700); writes the dated baseline list of what BACKUP_ROOT holds now (the old plain copies; the
# scanner leaves them to the migration) once; writes pins.sha256; runs a self-test (encrypts synthetic bytes to the
# owner keys and checks header, stanza count, size and read-back: nothing is decrypted, no key is on this server);
# adds the monitor's cron line. It does NOT set any plugin hook: that is hooks-set (cut-over step 6).
# --dry-run prints every step and changes nothing.
# Refuses 07:20-09:30Z (02:20-04:30 ET) and while the Appdata Backup plugin runs (backup, restore or verify).
# Prints names, paths, counts and hashes only.
set -euo pipefail; umask 077
AGE_VERSION=v1.3.2
AGE_TARBALL_SHA256=cbe24006683f8eb669266162894b9a522a1af52f2665fbc63a4bb032ed26ac10
AGE_BIN_SHA256=eb7dd1b518f0a307c99cd97782623c5321da049154b04acd2d98d21aa7bc9b2c
SRC=$(cd -- "$(dirname -- "$0")" && pwd)
BOOT=${CRYPT_INSTALL_BOOT:-/boot/config}
HOMED=${CRYPT_INSTALL_HOME:-/mnt/docker/appdata/media-stack-maintenance/backup-crypt}
BIN=${CRYPT_INSTALL_BIN:-/usr/local/bin}
ROOT=${CRYPT_INSTALL_ROOT:-/mnt/disk3/noevia-backups}
CRON_DIR=${CRYPT_INSTALL_CRON_DIR:-$BOOT/plugins/dynamix}
PLUGIN_CFG=${CRYPT_INSTALL_PLUGIN_CFG:-$BOOT/plugins/appdata.backup/config.json}
PLUGIN_LOCK=${CRYPT_INSTALL_LOCK:-/tmp/appdata.backup/lock}   # the plugin's run lock: a backup, restore or check holds it
UPDATE_CRON=${CRYPT_INSTALL_UPDATE_CRON:-/usr/local/sbin/update_cron}
BORG=${CRYPT_INSTALL_BORG:-/mnt/docker/appdata/media-stack-maintenance/replicate-nextcloud-borg.sh}
SCRIPTS="encrypt-lib.sh backup-crypt-migrate.sh backup-crypt-prerun.sh backup-crypt-container.sh backup-crypt-postrun.sh backup-crypt-scan.sh backup-crypt-monitor.sh"
DRY=0; CMD=${1:-}; shift || true
TARBALL=; RCPT=; TFILE=
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY=1 ;;
    --age-tarball) TARBALL=${2:?}; shift ;;
    --recipients) RCPT=${2:?}; shift ;;
    -*) echo "install_error=unknown_option"; exit 64 ;;
    *) TFILE=$1 ;;
  esac; shift
done
say() { printf '%s %s\n' "$([ $DRY = 1 ] && echo DRY || echo DO)" "$*"; }
die() { echo "install_error=$1" >&2; exit 1; }
do_() { say "$*"; [ $DRY = 1 ] || "$@"; }

# take_lock: hold the plugin's run lock (flock on the file the plugin itself locks) for the rest of this process, so
# no backup can start between the checks and the change. Waits up to 120 s; a running backup keeps it: then refuse.
take_lock() {
  [ "${CRYPT_INSTALL_NO_LOCK:-0}" = 1 ] && return 0
  mkdir -p "$(dirname -- "$PLUGIN_LOCK")" 2>/dev/null || true
  exec 9>>"$PLUGIN_LOCK" || die cannot_open_plugin_lock
  flock -w "${CRYPT_INSTALL_LOCK_WAIT:-120}" 9 || die appdata_backup_holds_the_run_lock
}
guard() {
  local hm
  if [ "${CRYPT_INSTALL_NO_WINDOW:-0}" != 1 ]; then hm=$(date -u +%H%M); if ((10#$hm >= 720 && 10#$hm < 930)); then die "window_0720_0930Z_now_$hm"; fi; fi
  if pgrep -f 'appdata.backup/scripts/(backup|restore|verify)\.php' >/dev/null 2>&1; then die appdata_backup_running; fi
  return 0
}
recipients_check() {  # <file>: prints the clean public lines
  local f=$1 n
  [ -f "$f" ] && [ -s "$f" ] || die recipients_file_missing
  if grep -qi 'AGE-SECRET-KEY' "$f"; then die "recipients_file_holds_a_PRIVATE_key (stop: make new keys, see RUNBOOK)"; fi
  [ -z "$(grep -vE '^(#.*|age1pq1[02-9ac-hj-np-z]+|[[:space:]]*)$' "$f")" ] || die recipients_file_has_a_line_that_is_not_age1pq1
  n=$(grep -cE '^age1pq1[02-9ac-hj-np-z]+$' "$f" || true)
  [ "$n" -ge 2 ] || die "too_few_recipients_$n"
  [ "$(grep -E '^age1pq1' "$f" | sort | uniq -d | wc -l)" = 0 ] || die recipients_repeated
  printf '# noevia#3586 owner age public recipients (post-quantum); installed %s; public lines only\n' "$(date -u +%FT%TZ)"
  grep -E '^age1pq1[02-9ac-hj-np-z]+$' "$f"
}
go_block() { printf '%s\n' '# >>> backup-crypt (noevia#3586): the pinned age binary for the backup encryption hooks' \
  "install -m 0755 $BOOT/age/age $BIN/age-3586" '# <<< backup-crypt'; }
plugin_get() {  # <field>: a top-level value of the plugin config (empty when absent); needs jq (an Unraid base tool)
  [ -f "$PLUGIN_CFG" ] && command -v jq >/dev/null 2>&1 || return 0
  jq -r --arg k "$1" '(.[$k] // "") | if type == "string" or type == "number" then tostring else "" end' "$PLUGIN_CFG" 2>/dev/null
}
hooks_set() { [ -f "$PLUGIN_CFG" ] && grep -q 'backup-crypt-' "$PLUGIN_CFG"; }

case "$CMD" in
install)
  [ -n "$TARBALL" ] && [ -n "$RCPT" ] || { echo "usage: install-backup-crypt.sh install --age-tarball <file> --recipients <file> [--dry-run]"; exit 64; }
  guard; take_lock
  for s in $SCRIPTS; do [ -f "$SRC/$s" ] || die "missing_script_$s"; bash -n "$SRC/$s" || die "syntax_$s"; done
  [ "$(sha256sum <"$TARBALL" | cut -c1-64)" = "$AGE_TARBALL_SHA256" ] || die "age_tarball_not_the_pinned_${AGE_VERSION}"
  W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
  tar -xzf "$TARBALL" -C "$W" age/age
  [ "$(sha256sum <"$W/age/age" | cut -c1-64)" = "$AGE_BIN_SHA256" ] || die age_binary_not_the_pinned_one
  [ "$("$W/age/age" --version)" = "$AGE_VERSION" ] || die age_version
  recipients_check "$RCPT" >"$W/recipients.txt"
  RSHA=$(sha256sum <"$W/recipients.txt" | cut -c1-64)
  echo "checked: age $AGE_VERSION tarball+binary pins ok; recipients: $(grep -c '^age1pq1' "$W/recipients.txt") public post-quantum lines (file sha256 ${RSHA:0:16})"
  [ -d "$ROOT" ] || die backup_root_missing
  [ -x "$BORG" ] || die "borg_script_missing ($BORG)"
  do_ install -d -m 0700 "$BOOT/age"
  do_ install -m 0600 "$W/age/age" "$BOOT/age/age"
  do_ install -m 0600 "$W/recipients.txt" "$BOOT/age/recipients.txt"
  do_ install -m 0755 "$W/age/age" "$BIN/age-3586"
  if [ -f "$BOOT/go" ] && grep -qF '# >>> backup-crypt' "$BOOT/go"; then
    say "go file already has the backup-crypt block (kept)"
  else
    do_ cp -p "$BOOT/go" "$BOOT/go.bak-3586-$(date -u +%Y%m%dT%H%M%SZ)"
    say "append the backup-crypt block to $BOOT/go"; [ $DRY = 1 ] || go_block >>"$BOOT/go"
  fi
  do_ install -d -m 0700 "$HOMED" "$HOMED/state"
  for s in $SCRIPTS; do do_ install -m 0700 "$SRC/$s" "$HOMED/$s"; done
  del=0; if [ -f "$HOMED/crypt.conf" ]; then del=$(sed -n 's/^DELETE=\([01]\)$/\1/p' "$HOMED/crypt.conf" | tail -n 1); fi
  say "write $HOMED/crypt.conf (DELETE=${del:-0} kept; pins: age ${AGE_BIN_SHA256:0:16}, recipients ${RSHA:0:16})"
  if [ $DRY = 0 ]; then
    t=$(mktemp "$HOMED/.conf.XXXXXX")
    { printf '# crypt.conf for noevia#3586 (written by install-backup-crypt.sh %s). KEY=VALUE, read never sourced.\n' "$(date -u +%FT%TZ)"
      printf 'AGE=%s/age-3586\nAGE_SHA256=%s\nRECIPIENTS=%s/age/recipients.txt\nRECIPIENTS_SHA256=%s\n' "$BIN" "$AGE_BIN_SHA256" "$BOOT" "$RSHA"
      printf 'DELETE=%s\nSTATE=%s/state\nBACKUP_ROOT=%s\nBORG=%s\n' "${del:-0}" "$HOMED" "$ROOT" "$BORG"
      [ -z "${CRYPT_INSTALL_EXTRA_CONF:-}" ] || printf '%s\n' "$CRYPT_INSTALL_EXTRA_CONF"
    } >"$t"; chmod 0600 "$t"; mv -T "$t" "$HOMED/crypt.conf"
  fi
  if [ -f "$HOMED/state/baseline.txt" ]; then say "baseline list kept ($(grep -vc '^#' "$HOMED/state/baseline.txt" || true) names)"
  else
    say "write the baseline list: $(ls -1A "$ROOT" | wc -l) entries now in $ROOT (the old plain copies, left to the migration)"
    [ $DRY = 1 ] || { printf '# baseline %s: entries of %s before the cut-over (plain; remove a name once it is migrated)\n' "$(date -u +%FT%TZ)" "$ROOT"; ls -1A "$ROOT"; } >"$HOMED/state/baseline.txt"
  fi
  say "write $HOMED/pins.sha256"
  [ $DRY = 1 ] || (cd / && sha256sum "$BIN/age-3586" "$BOOT/age/age" "$BOOT/age/recipients.txt" $(for s in $SCRIPTS; do echo "$HOMED/$s"; done) "$HOMED/crypt.conf" >"$HOMED/pins.sha256")
  if [ $DRY = 0 ]; then
    ST=$(mktemp -d "$HOMED/state/.selftest.XXXXXX")
    head -c 70000 /dev/urandom >"$ST/selftest.bin"
    if ! ( CRYPT_CONF=$HOMED/crypt.conf; . "$HOMED/encrypt-lib.sh"; crypt_load_conf && crypt_preflight && crypt_file "$ST/selftest.bin" "$ST/encrypt.log" ) >/dev/null; then
      rm -rf "$ST"; die selftest_failed
    fi
    rm -rf "$ST"; echo "selftest: synthetic bytes encrypted to the owner keys; header, stanza count, size and read-back ok"
  else say "selftest (skipped in a dry run)"; fi
  say "monitor cron: $CRON_DIR/backup-crypt-monitor.cron (minutes 9,24,39,54), then update_cron"
  if [ $DRY = 0 ]; then
    install -d "$CRON_DIR"
    printf '# noevia#3586 backup encryption checks\n9,24,39,54 * * * * %s/backup-crypt-monitor.sh >/dev/null 2>&1\n' "$HOMED" >"$CRON_DIR/backup-crypt-monitor.cron"
    if [ -x "$UPDATE_CRON" ]; then "$UPDATE_CRON"; fi
  fi
  cat <<EOF
installed$([ $DRY = 1 ] && echo " (DRY: nothing changed)"). Plugin hooks are NOT set. Cut-over (RUNBOOK step 6), on the Appdata Backup settings page:
  Pre-run script:        $HOMED/backup-crypt-prerun.sh
  Post-container script: $HOMED/backup-crypt-container.sh
  Post-run script:       $HOMED/backup-crypt-postrun.sh   (it runs $BORG at its end)
EOF
  ;;
verify)
  bad=0
  if [ -x "$BIN/age-3586" ]; then av=$("$BIN/age-3586" --version 2>/dev/null) || av=; else av=; fi
  [ "$av" = "$AGE_VERSION" ] || { bad=1; av="${av:-missing}"; }
  # (set the flags here, never inside $( ): a command substitution is a subshell and would lose them)
  fc=yes; [ -f "$BOOT/age/age" ] || { fc=no; bad=1; }
  gb=yes; grep -qF '# >>> backup-crypt' "$BOOT/go" 2>/dev/null || { gb=no; bad=1; }
  echo "age: $av flash_copy=$fc go_block=$gb"
  nr=$(grep -c '^age1pq1' "$BOOT/age/recipients.txt" 2>/dev/null || true); nr=${nr:-0}
  [ "$nr" -ge 2 ] || bad=1
  echo "recipients: $nr public lines"
  if [ -f "$HOMED/pins.sha256" ] && (cd / && sha256sum -c --quiet "$HOMED/pins.sha256" >/dev/null 2>&1); then echo "pins: ok"; else echo "pins: CHANGED or missing"; bad=1; fi
  if [ -f "$HOMED/crypt.conf" ] && [ -f "$HOMED/encrypt-lib.sh" ]; then
    out=$( ( CRYPT_CONF=$HOMED/crypt.conf; . "$HOMED/encrypt-lib.sh"; if crypt_load_conf && crypt_preflight; then echo "setup: ok delete=$CRYPT_DELETE"; else echo "setup: $CRYPT_WHY"; exit 1; fi ) ) || bad=1
  else out="setup: not installed"; bad=1; fi
  echo "$out"
  echo "plugin hooks naming backup-crypt: $(if hooks_set; then grep -o 'backup-crypt-[a-z]*\.sh' "$PLUGIN_CFG" | sort -u | tr '\n' ' '; else echo none; fi)"
  [ -f "$CRON_DIR/backup-crypt-monitor.cron" ] && echo "monitor cron: yes" || { echo "monitor cron: no"; bad=1; }
  # The plugin deletes sets older than its retention BEFORE any hook runs. A legacy plain set that is still on the
  # migration to-do list (baseline.txt) and close to that age would be lost without an encrypted copy: refuse.
  # Every rule that can remove a set counts: the age rule, and any grandfather-father-son style field the plugin
  # config holds (its names and values are printed). Keep-minimum protects sets, but only sets it can SEE as finished
  # (a plaintext backup.log, or the marker that replaces the sealed one): the newest keep_min sets must have one.
  rd=$(plugin_get deleteBackupsOlderThan); rk=$(plugin_get keepMinBackups)
  gfs=; if [ -f "$PLUGIN_CFG" ] && command -v jq >/dev/null 2>&1; then
    gfs=$(jq -r 'to_entries[] | select(.key | test("gfs|grandfather|retain|retention|daily|weekly|monthly|yearly"; "i")) | "\(.key)=\(.value | tostring)"' "$PLUGIN_CFG" 2>/dev/null | tr '\n' ' ')
  fi
  echo "retention: older_than=${rd:-?} days keep_min=${rk:-?} other_rules=[${gfs:-none}]"
  gfs_on=0; for kv in $gfs; do v=${kv#*=}; case "$v" in true | yes | on | [1-9]*) gfs_on=1 ;; esac; done
  legacy=; if [ -f "$HOMED/state/baseline.txt" ]; then legacy=$(grep -E '^ab_[0-9]{8}_[0-9]{6}$' "$HOMED/state/baseline.txt" || true); fi
  if [ -n "$legacy" ]; then
    # With any rule that can delete (age > 0, or another rule on) a legacy set without an encrypted copy is at risk.
    # Age rule alone: only those within 3 days of the limit; any other rule, or an unreadable age: all of them.
    risk=
    if [[ "$rd" =~ ^[0-9]+$ ]] && [ "$gfs_on" = 0 ]; then
      if [ "$rd" -gt 0 ]; then
        lim=$(date -u -d "-$((rd > 3 ? rd - 3 : 0)) days" +%Y%m%d)
        while IFS= read -r nm; do [ "${nm:3:8}" -le "$lim" ] && risk="$risk$nm "; done <<<"$legacy"
      fi
    else
      risk=$(tr '\n' ' ' <<<"$legacy")
      echo "retention: the age rule is unreadable or another deleting rule is on: every legacy set counts as at risk"
    fi
    if [ -n "$risk" ]; then echo "retention RISK: legacy sets that retention may delete, no migrated copy: $risk"; bad=1; fi
  fi
  if [[ "$rk" =~ ^[1-9][0-9]*$ ]] && [ -d "$ROOT" ]; then
    n=0; unseen=
    for d in $(ls -1d "$ROOT"/ab_[0-9]* 2>/dev/null | LC_ALL=C sort -r); do
      nm=$(basename -- "$d"); grep -qxF -- "$nm" "$HOMED/state/baseline.txt" 2>/dev/null && continue
      n=$((n + 1)); [ "$n" -le "$rk" ] || break
      [ -e "$d/backup.log" ] || unseen="$unseen$nm "
    done
    if [ -n "$unseen" ]; then echo "retention RISK: the newest keep_min sets have no backup.log (plaintext or marker), the plugin would not count them: $unseen"; bad=1; fi
  fi
  [ "$bad" = 0 ] && echo "verify: OK" || echo "verify: FAILED"
  exit "$bad"
  ;;
hooks-set | hooks-restore)
  # hooks-set: remember the plugin's three hook fields once (state/hooks-before.json), then point them at the backup-crypt
  # scripts. hooks-restore: put the remembered values back (exactly). Both hold the plugin run lock and refuse in the window.
  guard; take_lock
  command -v jq >/dev/null 2>&1 || die jq_missing
  [ -f "$PLUGIN_CFG" ] || die plugin_config_missing
  jq -e 'type == "object"' "$PLUGIN_CFG" >/dev/null 2>&1 || die plugin_config_unreadable
  HB="$HOMED/state/hooks-before.json"
  swap() { local t; t=$(mktemp "$PLUGIN_CFG.tmp3586.XXXXXX") && jq "$@" "$PLUGIN_CFG" >"$t" && [ -s "$t" ] && chmod --reference="$PLUGIN_CFG" "$t" && mv -T -- "$t" "$PLUGIN_CFG" || { rm -f -- "${t:-}"; return 1; }; }
  if [ "$CMD" = hooks-set ]; then
    [ -f "$HOMED/pins.sha256" ] || die install_first
    do_ cp -p "$PLUGIN_CFG" "$PLUGIN_CFG.bak-3586-$(date -u +%Y%m%dT%H%M%SZ)"
    say "remember the current hook fields in $HB and set pre-run, post-container and post-run to $HOMED/backup-crypt-*.sh"
    if [ $DRY = 0 ]; then
      # The snapshot keeps each field exactly as it was: its value (null and false included) or its absence.
      [ -f "$HB" ] || { jq '. as $c | ["preRunScript", "postContainerBackupScript", "postRunScript"] as $ks | {values: ($c | with_entries(select(.key as $k | $ks | index($k)))), absent: ($ks - ($c | keys))}' "$PLUGIN_CFG" >"$HB" && chmod 0600 "$HB"; } || die cannot_remember_hooks
      swap --arg h "$HOMED" '.preRunScript = $h + "/backup-crypt-prerun.sh" | .postContainerBackupScript = $h + "/backup-crypt-container.sh" | .postRunScript = $h + "/backup-crypt-postrun.sh"' || die hooks_set_failed
    fi
  else
    [ -f "$HB" ] || die no_remembered_hooks
    say "put the remembered hook fields back from $HB"
    [ $DRY = 1 ] || swap --slurpfile b "$HB" 'del(.preRunScript, .postContainerBackupScript, .postRunScript) + $b[0].values' || die hooks_restore_failed
  fi
  echo "$CMD done$([ $DRY = 1 ] && echo " (DRY)")"
  ;;
timing)
  # Plan step 2, for the cut-over runner (never 02:20-04:30 ET, never while a backup runs): encrypts <file> (e.g. the
  # newest radarr.tar.zst, 1.1 GB) to the OWNER recipients into a scratch file beside it on the same disk, times it,
  # reads it back the way the sweep does (O_DIRECT), deletes it. Nothing is decrypted; no key is made or held.
  [ -n "$TFILE" ] && [ -f "$TFILE" ] || { echo "usage: install-backup-crypt.sh timing <file on the backup disk> [--dry-run]"; exit 64; }
  guard
  [ -x "$BIN/age-3586" ] && [ -f "$BOOT/age/recipients.txt" ] || die install_first
  out=$(dirname -- "$TFILE")/.crypt-timing.$$.age
  n=$(stat -c %s "$TFILE")
  say "encrypt $(basename -- "$TFILE") ($n bytes) to $out, time it, read it back, delete it"
  [ $DRY = 1 ] && exit 0
  trap 'rm -f -- "$out"' EXIT
  t0=$(date +%s.%N); "$BIN/age-3586" -e -R "$BOOT/age/recipients.txt" -o "$out" "$TFILE"; sync -- "$out"; t1=$(date +%s.%N)
  dd if="$out" iflag=direct bs=4M status=none | sha256sum >/dev/null; t2=$(date +%s.%N)
  awk -v n="$n" -v a="$t0" -v b="$t1" -v c="$t2" 'BEGIN { e=b-a; r=c-b; printf "timing: %d bytes encrypt+fsync %.1f s (%.1f MB/s), read-back %.1f s (%.1f MB/s); 47 GB at that rate: %.0f min + %.0f min read-back\n", n, e, n/e/1e6, r, n/r/1e6, 47e9/(n/e)/60, 47e9/(n/r)/60 }'
  rm -f -- "$out"
  ;;
uninstall)
  guard; take_lock
  if hooks_set; then die "a plugin hook still names backup-crypt: clear the hooks on the plugin page first (post-run back to $BORG)"; fi
  if [ -f "$BOOT/go" ] && grep -qF '# >>> backup-crypt' "$BOOT/go"; then
    do_ cp -p "$BOOT/go" "$BOOT/go.bak-3586-$(date -u +%Y%m%dT%H%M%SZ)"
    say "remove the backup-crypt block from $BOOT/go"
    if [ $DRY = 0 ]; then t=$(mktemp); awk '/^# >>> backup-crypt/{s=1} !s{print} /^# <<< backup-crypt/{s=0}' "$BOOT/go" >"$t"; cat "$t" >"$BOOT/go"; rm -f "$t"; fi
  fi
  if [ -f "$CRON_DIR/backup-crypt-monitor.cron" ]; then do_ rm -f "$CRON_DIR/backup-crypt-monitor.cron"; if [ $DRY = 0 ] && [ -x "$UPDATE_CRON" ]; then "$UPDATE_CRON"; fi; fi
  if [ -f "$BIN/age-3586" ]; then do_ rm -f "$BIN/age-3586"; fi
  echo "uninstalled$([ $DRY = 1 ] && echo " (DRY)"); kept: $BOOT/age (recipients, binary), $HOMED (scripts, state, logs, baseline); every .age file stays"
  ;;
*) echo "usage: install-backup-crypt.sh install|verify|timing|uninstall ... (see the header)"; exit 64 ;;
esac
