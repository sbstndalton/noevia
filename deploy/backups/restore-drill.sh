#!/usr/bin/env bash
# restore-drill.sh: a reproducible restore drill for the encrypted backups of noevia#3586. SYNTHETIC DATA ONLY.
#
# What it does, end to end, in a throwaway work directory (never a server path, never a real key):
#   1. seeds a synthetic app data set that mirrors the real layout (two "containers": SQLite DBs with queued, in-flight and
#      completed tasks plus completion evidence, an FTS5 search index, a workflow export, files with specific modes);
#   2. backs it up the way the Appdata Backup plugin lays out a set (one .tar.zst per container, checksums.sha256) and runs
#      the REAL post-run hook (backup-crypt-postrun.sh) with encrypt-lib.sh: age to two throwaway post-quantum recipients,
#      DELETE=1 in this sandbox so the plaintext removal path is exercised too;
#   3. "loses" the data, then restores into a fresh empty directory with NO network (unshare -rn): decrypt with each
#      recipient key alone, check the plaintext hashes, extract;
#   4. compares file hashes, modes, ownership, SQLite integrity, search hits, workflow import and task state; applies the
#      restored-app policy and proves a restored in-flight external action is held (needs_reconcile), never executed;
#   5. records recovery time (RTO) and the data-loss window (RPO) and writes a report.
#
# Usage: bash restore-drill.sh [--report <dir>] [--workdir <dir>] [--blob-mb N] [--keep]
#   needs: age + age-keygen (AGE_BIN_DIR or PATH), python3 (sqlite3 with FTS5), tar, sha256sum, and zstd or Python 3.14+.
#   DRILL_FAULT=bitflip|tamper|replay  inject a failure; the drill must then FAIL (used by tests/test-restore-drill.sh).
#   DRILL_ALLOW_NET=1                  allow running when unshare -rn is unavailable (the isolation check is then a FAIL
#                                      only in the report, exit stays 1: use it for debugging, not as evidence).
# Exit 0 only when every check passes. Prints names, counts, sizes and hashes; never contents or keys.
set -uo pipefail; umask 027
HERE="$(cd -- "$(dirname -- "$0")" && pwd)"; LIB="$HERE/restore-drill-lib.py"; PY=python3
REPORT=; WORK=; BLOB=32; KEEP=0
while [ $# -gt 0 ]; do case "$1" in
  --report) REPORT=$2; shift 2;; --workdir) WORK=$2; shift 2;; --blob-mb) BLOB=$2; shift 2;; --keep) KEEP=1; shift;;
  -h|--help) sed -n '2,24p' "$0"; exit 0;; *) echo "restore-drill: unknown option $1" >&2; exit 2;; esac; done
FAULT=${DRILL_FAULT:-none}
. "$HERE/tests/crypt-fixture.sh"
ms() { date +%s%3N; }
own_work=0
if [ -z "$WORK" ]; then WORK=$(mktemp -d "${TMPDIR:-/tmp}/restore-drill.XXXXXX"); own_work=1
else [ ! -e "$WORK" ] || { [ -d "$WORK" ] && [ -z "$(ls -A "$WORK")" ]; } || { echo "restore-drill: --workdir must be new or empty" >&2; exit 2; }; mkdir -p "$WORK"; fi
WORK=$(cd "$WORK" && pwd)
cleanup() { crypt_fixture_cleanup; if [ "$KEEP" = 0 ]; then chmod -R u+rwX "$WORK" 2>/dev/null; rm -rf -- "${WORK:?}"; fi; }
trap cleanup EXIT
RES=$WORK/results.tsv; : >"$RES"; fails=0; passes=0
rec() { # rec <id> <PASS|FAIL> <detail>
  printf '%s\t%s\t%s\n' "$1" "$2" "$3" >>"$RES"; echo "$2 $1: $3"
  if [ "$2" = PASS ]; then passes=$((passes+1)); else fails=$((fails+1)); fi
}
need() { command -v "$1" >/dev/null 2>&1 || { echo "restore-drill: $1 not found" >&2; exit 3; }; }
crypt_fixture_tools || exit 3; need python3; need tar; need sha256sum
if command -v zstd >/dev/null 2>&1; then ZMODE=bin; elif $PY -c 'import tarfile,sys; tarfile.open' 2>/dev/null && $PY -c 'import compression.zstd' 2>/dev/null; then ZMODE=py
else echo "restore-drill: need zstd or Python 3.14+ (compression.zstd)" >&2; exit 3; fi
$PY -c 'import sqlite3;sqlite3.connect(":memory:").execute("create virtual table t using fts5(x)")' 2>/dev/null || { echo "restore-drill: sqlite FTS5 missing" >&2; exit 3; }
zcreate() { if [ "$ZMODE" = bin ]; then tar -I zstd --numeric-owner -cf "$1" -C "$2" "$3"; else $PY "$LIB" zcreate "$1" "$2" "$3"; fi; }
SRC=$WORK/live; SET_ROOT=$WORK/fixture; DEST=$WORK/restored-target; DEC=$WORK/dec; OUT=$WORK/out; mkdir -p "$OUT"

# ---- 1. seed ----
t_start=$(ms)
$PY "$LIB" seed "$SRC" "$BLOB" >"$OUT/seed.txt" || { echo "seed failed"; exit 3; }
printf 't-0003 idem-0003\nt-0004 idem-0004\n' >"$WORK/external-ledger.log"   # the outside world already saw t-0003 and t-0004
$PY "$LIB" manifest "$SRC" "$OUT/src-manifest.json" >/dev/null
$PY "$LIB" dbstate "$SRC" "$OUT/src-db.json" >"$OUT/src-db.txt"
src_bytes=$(du -sb "$SRC" | cut -f1)

# ---- 2. backup through the production encryption path ----
crypt_fixture "$SET_ROOT" 1 || { echo "fixture failed"; exit 3; }
R=$SET_ROOT/backups; SET=$R/ab_$(date +%Y%m%d)_041000; mkdir -m 750 "$SET"
export CRYPT_TEST=1 CRYPT_CONF=$SET_ROOT/crypt.conf
t_cap=$(ms)
for c in noevia-web n8n; do zcreate "$SET/$c.tar.zst" "$SRC" "$c"; done
{ echo "SYNTHETIC flash zip"; head -c 4096 /dev/urandom; } >"$SET/flashhost-flash-backup.zip"
echo "<Container><Name>noevia-web</Name></Container>" >"$SET/my-noevia-web.xml"
echo "[drill] backup done" >"$SET/backup.log"; echo '{"destination":"synthetic"}' >"$SET/config.json"
(cd "$SET" && for f in *; do [ "$f" = checksums.sha256 ] || sha256sum "$f"; done >checksums.sha256)
chmod 640 "$SET"/*
t_bk=$(ms)
bash "$HERE/backup-crypt-postrun.sh" post-run "$SET" true >"$OUT/postrun.out" 2>&1
sweep=$(cat "$SET_ROOT/state/last-sweep" 2>/dev/null || true)
nage=$(ls "$SET"/*.age 2>/dev/null | wc -l)
plainleft=$(cd "$SET" && ls -1A | grep -vE '\.age$|^(backup\.log|checksums\.sha256|checksums\.plain\.sha256|config\.json|encrypt\.log)$' | tr '\n' ' ')
if [ "$nage" -ge 4 ] && [ -z "$plainleft" ] && grep -q 'failed=0 scan_rc=0' <<<"$sweep" && [ -s "$SET/checksums.plain.sha256" ] \
   && ! grep -rlaF "SYNTHETIC-KEY" "$SET" >/dev/null 2>&1; then
  rec backup.encrypt PASS "production post-run hook: $nage .age files, no plaintext left (DELETE=1), scan clean, plain hashes recorded"
else rec backup.encrypt FAIL "age=$nage plainleft=[$plainleft] sweep=[$sweep]"; fi
t_enc=$(ms)
set_bytes=$(du -sb "$SET" | cut -f1)

# ---- 3. disaster ----
$PY "$LIB" write-after "$SRC" >/dev/null   # a write after the backup: the data-loss window, must NOT come back
sleep 1; t_d=$(ms)                         # disaster declared: the live data is gone; the recovery clock starts here
rm -rf -- "$SRC"

# ---- 4. restore into a fresh empty target, no network ----
mkdir -m 750 "$DEST"; mkdir -m 700 "$DEC"
[ -z "$(ls -A "$DEST")" ] || { echo "target not empty"; exit 3; }
if [ "$FAULT" = bitflip ]; then
  f=$SET/noevia-web.tar.zst.age; sz=$(stat -c %s "$f"); $PY - "$f" $((sz - 100)) <<'PYEOF'
import sys
p, off = sys.argv[1], int(sys.argv[2]); b = bytearray(open(p, "rb").read()); b[off] ^= 0x01; open(p, "wb").write(bytes(b))
PYEOF
fi
cat >"$WORK/restore-inner.sh" <<'INNER'
#!/usr/bin/env bash
# restore-inner.sh <age> <identity> <set dir> <dec dir> <dest> <zmode> <lib>   (runs inside the no-network namespace)
set -uo pipefail; umask 027
AGE=$1; ID=$2; SETD=$3; DEC=$4; DEST=$5; ZMODE=$6; LIB=$7
python3 "$LIB" netcheck || exit 20
for f in "$SETD"/*.age; do "$AGE" -d -i "$ID" -o "$DEC/$(basename "${f%.age}")" "$f" || { echo "decrypt failed: $(basename "$f")"; exit 21; }; done
(cd "$DEC" && sha256sum -c --quiet "$SETD/checksums.plain.sha256") || { echo "plaintext hash mismatch"; exit 22; }
for a in "$DEC"/*.tar.zst; do
  if [ "$ZMODE" = bin ]; then tar -I zstd -xpf "$a" --no-same-owner --numeric-owner -C "$DEST"; else python3 "$LIB" zextract "$a" "$DEST"; fi || exit 23
done
echo "restored members=$(find "$DEST" | wc -l)"
INNER
NETMODE=none
if unshare -rn true 2>/dev/null; then NETMODE=ns; fi
runrestore() { # runrestore <identity>
  rm -rf -- "${DEC:?}"/* "${DEST:?}"/* 2>/dev/null
  if [ "$NETMODE" = ns ]; then unshare -rn bash "$WORK/restore-inner.sh" "$FIX_AGE" "$1" "$SET" "$DEC" "$DEST" "$ZMODE" "$LIB"
  elif [ "${DRILL_ALLOW_NET:-0}" = 1 ]; then bash "$WORK/restore-inner.sh" "$FIX_AGE" "$1" "$SET" "$DEC" "$DEST" "$ZMODE" "$LIB"
  else echo "no network namespace available (unshare -rn)"; return 24; fi
}
t_r0=$(ms)
runrestore "$FIX_ID1" >"$OUT/restore1.out" 2>&1; rc1=$?
t_r1=$(ms)
if [ $rc1 = 0 ]; then
  net_line=$(grep '^interfaces=' "$OUT/restore1.out" | head -1)
  rec restore.key1 PASS "decrypt with recipient key 1 alone, plaintext hashes equal checksums.plain.sha256"
  [ "$NETMODE" = ns ] && rec restore.isolated PASS "fresh empty target, own network namespace ($net_line)" || rec restore.isolated FAIL "no network namespace"
else
  rec restore.key1 FAIL "rc=$rc1: $(tail -n 2 "$OUT/restore1.out" | tr '\n' ' ')"; rec restore.isolated FAIL "restore did not complete"
fi
# keep key-1 result for verification; prove key 2 alone restores the same bytes into a second scratch target
if [ $rc1 = 0 ]; then
  find "$DEC" -type f -name '*.tar.zst' -exec sha256sum {} + | sed "s#$DEC/##" | sort -k2 >"$OUT/dec-key1.sha"
  for a in "$DEC"/*.tar.zst; do $PY "$LIB" owners "$a" >"$OUT/owners-$(basename "$a").json"; done
  mv "$DEST" "$WORK/restored-key1"; mkdir -m 750 "$DEST"
  runrestore "$FIX_ID2" >"$OUT/restore2.out" 2>&1; rc2=$?
  find "$DEC" -type f -name '*.tar.zst' -exec sha256sum {} + 2>/dev/null | sed "s#$DEC/##" | sort -k2 >"$OUT/dec-key2.sha"
  if [ $rc2 = 0 ] && cmp -s "$OUT/dec-key1.sha" "$OUT/dec-key2.sha"; then rec key.recovery.both PASS "key 2 alone restores byte-identical archives to key 1 (either key recovers)"
  else rec key.recovery.both FAIL "key 2 rc=$rc2"; fi
  rm -rf -- "${DEST:?}"; mv "$WORK/restored-key1" "$DEST"
else rec key.recovery.both FAIL "not run (restore failed)"; fi
# negative proofs: a key that is not a recipient, and a bit-flipped ciphertext, both fail and write nothing
w=$WORK/neg; mkdir -m 700 "$w"; one=$(ls "$SET"/*.age | head -1)
if [ "$FAULT" != bitflip ] && ! "$FIX_AGE" -d -i "$FIX_ID3" -o "$w/wrongkey.out" "$one" 2>/dev/null && [ ! -s "$w/wrongkey.out" ]; then
  rec key.wrong PASS "a non-recipient key fails to decrypt and writes nothing"
elif [ "$FAULT" = bitflip ]; then rec key.wrong PASS "skipped under bitflip fault (covered by restore failure)"
else rec key.wrong FAIL "non-recipient key decrypted or wrote output"; fi
small=$(ls -S "$SET"/*.age | tail -1); cp "$small" "$w/flip.age"
$PY - "$w/flip.age" <<'PYEOF'
import sys
p = sys.argv[1]; b = bytearray(open(p, "rb").read()); b[len(b) - 20] ^= 0x01; open(p, "wb").write(bytes(b))
PYEOF
if ! "$FIX_AGE" -d -i "$FIX_ID1" -o "$w/flip.out" "$w/flip.age" 2>/dev/null; then rec key.tamper PASS "a bit-flipped ciphertext is refused (authenticated)"
else rec key.tamper FAIL "bit-flipped ciphertext decrypted"; fi

# ---- 5. verify the restored data ----
if [ $rc1 = 0 ]; then
  [ "$FAULT" = tamper ] && printf 'x' >>"$DEST/noevia-web/config/settings.json"
  $PY "$LIB" manifest "$DEST" "$OUT/dst-manifest.json" >/dev/null
  # files, modes, ownership: split the comparison so the report names the failing property
  $PY - "$OUT/src-manifest.json" "$OUT/dst-manifest.json" "$OUT/prop" <<'PYEOF'
import json, sys
A, B = json.load(open(sys.argv[1])), json.load(open(sys.argv[2])); o = sys.argv[3]
def diffs(fields):
    d = []
    for k in sorted(set(A) | set(B)):
        if k not in A or k not in B: d.append(k + ":presence"); continue
        for f in fields:
            if A[k].get(f) != B[k].get(f): d.append("%s:%s(%s>%s)" % (k, f, A[k].get(f), B[k].get(f)))
    return d
res = {"content": diffs(["kind", "size", "sha256", "target"]), "perms": diffs(["mode"]), "owner": diffs(["uid", "gid"])}
for k, v in res.items():
    open("%s.%s" % (o, k), "w").write("\n".join(v))
PYEOF
  n_ent=$($PY -c 'import json,sys;print(len(json.load(open(sys.argv[1]))))' "$OUT/src-manifest.json")
  [ ! -s "$OUT/prop.content" ] && rec verify.files PASS "all $n_ent entries present with identical type, size, sha256, symlink target" || rec verify.files FAIL "$(head -3 "$OUT/prop.content" | tr '\n' ' ')"
  [ ! -s "$OUT/prop.perms" ] && rec verify.perms PASS "modes identical for all $n_ent entries (0600 key, 0700 private dir, 0755 bin, 0640 data)" || rec verify.perms FAIL "$(head -3 "$OUT/prop.perms" | tr '\n' ' ')"
  if [ ! -s "$OUT/prop.owner" ] && $PY "$LIB" ownercheck "$OUT/src-manifest.json" "$OUT"/owners-*.json >"$OUT/own.txt" 2>&1; then
    rec verify.owner PASS "uid:gid identical on disk; numeric owners recorded in the archives equal the source ($(tail -1 "$OUT/own.txt"))"
  else rec verify.owner FAIL "$(head -3 "$OUT/prop.owner" | tr '\n' ' ') $(tail -1 "$OUT/own.txt" 2>/dev/null)"; fi
  $PY "$LIB" dbstate "$DEST" "$OUT/dst-db.json" >"$OUT/dst-db.txt" 2>&1; rcd=$?
  ints=$($PY -c 'import json,sys;print(",".join(json.load(open(sys.argv[1]))["integrity"].values()))' "$OUT/dst-db.json" 2>/dev/null)
  [ $rcd = 0 ] && [ "$ints" = "ok,ok" ] && rec verify.db.integrity PASS "PRAGMA integrity_check ok on tasks.db and search.db" || rec verify.db.integrity FAIL "rc=$rcd integrity=$ints"
  $PY - "$OUT/src-db.json" "$OUT/dst-db.json" "$OUT/dbprop" <<'PYEOF' 2>/dev/null
import json, sys
A, B = json.load(open(sys.argv[1])), json.load(open(sys.argv[2])); o = sys.argv[3]
for part in ["search_hits", "workflow", "tasks", "task_events"]:
    open("%s.%s" % (o, part), "w").write("" if A[part] == B[part] else "differs")
PYEOF
  nh=$($PY -c 'import json,sys;d=json.load(open(sys.argv[1]))["search_hits"];print(sum(len(v) for v in d.values()),"hits over",len(d),"queries")' "$OUT/dst-db.json" 2>/dev/null)
  [ -f "$OUT/dbprop.search_hits" ] && [ ! -s "$OUT/dbprop.search_hits" ] && rec verify.index PASS "FTS5 queries return the same ranked hits as before the backup ($nh)" || rec verify.index FAIL "search hits differ or unreadable"
  wfd=$($PY -c 'import json,sys;w=json.load(open(sys.argv[1]))["workflow"];print(w["nodes"],"nodes",w["edges"],"edges digest",w["digest"][:12])' "$OUT/dst-db.json" 2>/dev/null)
  [ -f "$OUT/dbprop.workflow" ] && [ ! -s "$OUT/dbprop.workflow" ] && rec verify.workflow PASS "restored export imports into a fresh DB, identical to the pre-backup import ($wfd)" || rec verify.workflow FAIL "workflow import differs or failed"
  [ -f "$OUT/dbprop.tasks" ] && [ ! -s "$OUT/dbprop.tasks" ] && [ ! -s "$OUT/dbprop.task_events" ] && rec verify.tasks PASS "task table and event log equal the backup-time snapshot (2 queued, 1 in-flight external, 1 done)" || rec verify.tasks FAIL "task state differs"
  $PY "$LIB" evidence "$DEST" >"$OUT/ev.txt" 2>&1 && rec verify.evidence PASS "completed task's evidence file hash equals the hash stored in its row ($(tail -1 "$OUT/ev.txt" | cut -d' ' -f1-2))" || rec verify.evidence FAIL "$(tail -1 "$OUT/ev.txt")"
  lost=$($PY -c 'import json,sys;print("t-0005" in json.load(open(sys.argv[1]))["tasks"])' "$OUT/dst-db.json" 2>/dev/null)
  [ "$lost" = False ] && rec rpo.loss PASS "the write made after the backup (t-0005) is absent from the restore: that is the data-loss window" || rec rpo.loss FAIL "post-backup write present or unreadable ($lost)"
  t_v=$(ms)
  # ---- 6. restored-app startup policy, then one worker tick with a counting executor ----
  RSINK=$WORK/restored-sink.log; : >"$RSINK"
  if [ "$FAULT" != replay ]; then $PY "$LIB" reconcile "$DEST" >"$OUT/reconcile.txt" 2>&1; else echo "fault: reconcile skipped" >"$OUT/reconcile.txt"; fi
  $PY "$LIB" tick "$DEST" "$RSINK" >"$OUT/tick.txt" 2>&1
  st=$($PY - "$DEST/noevia-web/data/tasks.db" <<'PYEOF'
import sqlite3, sys
d = sqlite3.connect("file:%s?mode=ro" % sys.argv[1], uri=True)
print(" ".join("%s=%s/%s" % r for r in d.execute("SELECT id,state,attempts FROM tasks ORDER BY id")))
PYEOF
)
  held=$(grep -c . <<<"$(grep -o 't-000[24]=needs_reconcile' <<<"$st")")
  if [ "$held" = 2 ] && grep -q 't-0001=done' <<<"$st"; then rec replay.held PASS "in-flight external t-0004 and queued external t-0002 are held as needs_reconcile; internal t-0001 runs ($st)"
  else rec replay.held FAIL "$st"; fi
  if [ ! -s "$RSINK" ] && grep -q 't-0003=done/1' <<<"$st" && ! grep -q 'idem-000[24]' "$RSINK"; then
    rec replay.none PASS "worker tick made 0 external calls in the restored environment; completed t-0003 not re-run (attempts still 1); restored sink empty"
  else rec replay.none FAIL "restored sink: $(cat "$RSINK" | tr '\n' ' ') / $st"; fi
  t_end=$(ms)
else
  for k in verify.files verify.perms verify.owner verify.db.integrity verify.index verify.workflow verify.tasks verify.evidence rpo.loss replay.held replay.none; do rec "$k" FAIL "not run: restore did not complete"; done
  t_v=$(ms); t_end=$t_v
fi

# ---- 7. timings and report ----
rto=$(( (t_end - t_d) )); rpo=$(( (t_d - t_cap) ))
dec_ms=$(( t_r1 - t_r0 )); [ "$dec_ms" -gt 0 ] || dec_ms=1
rate=$(( set_bytes / 1024 * 1000 / dec_ms / 1024 ))   # MiB/s over decrypt+hash+extract (includes interpreter start)
est_46g_s=$(( 46 * 1024 / (rate > 0 ? rate : 1) ))
total=$((passes + fails)); verdict=PASS; [ "$fails" = 0 ] || verdict=FAIL
echo "---"; printf '%s\n' "drill $verdict $passes/$total  RTO=$(( rto / 1000 )).$(printf %03d $(( rto % 1000 )))s RPO=$(( rpo / 1000 )).$(printf %03d $(( rpo % 1000 )))s"
if [ -n "$REPORT" ]; then
  mkdir -p "$REPORT"
  {
    echo "# Restore drill (synthetic data, noevia#3586 encryption path)"; echo
    echo "- Verdict: **$verdict** ($passes of $total checks)"; echo "- Fault injected: $FAULT"
    echo "- Compression: $ZMODE; network isolation: $NETMODE; age: $("$FIX_AGE" --version 2>/dev/null | head -1)"
    echo "- Data set: $src_bytes bytes live, $set_bytes bytes encrypted set ($nage .age files)"; echo
    echo "| Check | Result | Evidence |"; echo "|---|---|---|"
    while IFS=$'\t' read -r i s d; do echo "| $i | $s | ${d//|/\\|} |"; done <"$RES"
    echo; echo "## Timings"; echo
    echo "| Phase | ms |"; echo "|---|---|"
    echo "| seed + baseline manifests | $(( t_cap - t_start )) |"; echo "| archive (tar+zstd) | $(( t_bk - t_cap )) |"
    echo "| production encrypt hook (age + checksums + scan) | $(( t_enc - t_bk )) |"
    echo "| restore: decrypt + hash check + extract (no network) | $dec_ms |"
    echo "| verify (files, DBs, index, workflow, tasks) | $(( t_v - t_r1 )) |"
    echo "| reconcile + worker tick | $(( t_end - t_v )) |"
    echo; echo "- **RTO (drill)**: $(( rto )) ms from disaster declared to verified, reconciled restore."
    echo "- **RPO (drill)**: $(( rpo )) ms between the backup capturing the data and the disaster; the one write made in that window (t-0005) was lost, as expected."
    echo "- Restore throughput here: about ${rate} MiB/s over $set_bytes bytes (includes process start; the data set is small). Extrapolation, NOT measured: one 46 GB set at that rate is about $(( est_46g_s / 60 )) min of decrypt+extract; real disks, the USB target and Jellyfin-sized archives decide the true figure."
    echo "- Production RPO is the schedule, not this drill: the Appdata Backup runs daily, so the worst case is one day (longer while the run is paused)."
    echo; echo "## Scope and limits"
    echo "- Synthetic only: throwaway age identities in memory-backed storage, a sandbox backup root, a stub borg and notify; no real key, backup, disk or Diary data is read or written, and nothing is deleted outside the sandbox."
    echo "- The encryption step is the real post-run hook with the real library. The task-state policy (needs_reconcile, never replay) is implemented by the drill's own stand-in app (restore-drill-lib.py); it proves the restore does not lose or invent state and that the policy holds, not that the production web app implements it. That needs its own check against the real service."
    echo "- Key recovery here covers the procedure (either recipient key alone restores, a non-recipient fails). The owner-held real key still needs the owner leg of the proof (see proof/)."
    echo "- Ownership: a non-root run restores files owned by the invoking user, equal to the source owner; the numeric owners recorded in the archives are compared with the source. A root restore with --same-owner is not exercised."
  } >"$REPORT/report.md"
  cp "$RES" "$REPORT/results.tsv"
  { echo "synthetic drill, no secrets"; cat "$OUT/seed.txt" "$OUT/src-db.txt" "$OUT/postrun.out" "$OUT/restore1.out" "$OUT/reconcile.txt" "$OUT/tick.txt" 2>/dev/null | sed 's#/tmp/[^ ]*#<tmp>#g'; } >"$REPORT/drill.log"
fi
[ "$verdict" = PASS ]
