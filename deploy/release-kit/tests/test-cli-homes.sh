#!/usr/bin/env bash
# Tests deploy/release-kit/check-cli-homes.sh, its hook in lib.sh kit_conf, and deploy/cli-runner/cli-homes.sh
# (contract §13 of the CLI runner: a release never deletes, recreates or chowns the encrypted CLI homes or their key).
# Temporary directories and fake tools only: no host, no container, no cryptsetup.
set -u
here="$(cd -- "$(dirname -- "$0")" && pwd)"; kit="$(dirname "$here")"; repo="$(cd "$kit/../.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/release-kit-cli-homes.XXXXXX")"; trap 'rm -rf "$work"' EXIT
fails=0; passes=0
check() { if eval "$2"; then passes=$((passes+1)); echo "ok - $1"; else fails=$((fails+1)); echo "FAIL - $1"; printf '%s\n' "${out:-}" | sed 's/^/    | /' | tail -25; fi; }
run() { out=$("$@" 2>&1); rc=$?; }
export PATH="$here/fake:$PATH"
CH="$kit/check-cli-homes.sh"

# ---------------- scan ----------------
kitfiles=(); for f in "$kit"/*.sh; do [ "${f##*/}" = check-cli-homes.sh ] || kitfiles+=("$f"); done
run bash "$CH" scan "${kitfiles[@]}" "$repo/deploy/cli-runner/release-hooks.sh"
check "this kit's scripts and the release hooks pass the scan" '[ $rc = 0 ] && grep -q "^cli_homes_scan=ok" <<<"$out"'
# allow marker: only with a reason, never on a line that names the homes
am=$(mktemp -d); printf '%s\n' '#!/bin/bash' 'docker compose -p qa-sandbox down -v   # cli-homes: allow -- QA sandbox project teardown' > "$am/ok.sh"
run bash "$CH" scan "$am/ok.sh"; check "a down -v line with an allow marker and a reason passes" '[ $rc = 0 ]'
printf '%s\n' '#!/bin/bash' 'docker compose -p qa-sandbox down -v   # cli-homes: allow --' > "$am/noreason.sh"
run bash "$CH" scan "$am/noreason.sh"; check "the marker without a reason does not" '[ $rc = 1 ]'
printf '%s\n' '#!/bin/bash' 'rm -rf /mnt/docker/appdata/cowork/cli-homes   # cli-homes: allow -- nope' > "$am/homes.sh"
run bash "$CH" scan "$am/homes.sh"; check "and it never lets a line that names the homes through" '[ $rc = 1 ]'
rm -rf "$am"
bad=(
  'rm -rf /mnt/docker/appdata/cowork/cli-homes'
  'rm -f "$A/cli-homes.img"'
  'chown -R 1000:1000 "$A/cli-homes"'
  'chmod 0755 /mnt/docker/appdata/cowork/cli-homes'
  'mv /mnt/docker/appdata/cowork/cli-homes /mnt/docker/appdata/cowork/cli-homes.old'
  'bash deploy/cli-runner/cli-homes.sh create'
  'cryptsetup luksFormat --batch-mode /mnt/docker/appdata/cowork/cli-homes.img'
  'mkdir -p "$CLI_HOMES_MNT"'
  'rm -f /boot/config/noevia/cli-homes.key'
  'tar -cf /tmp/x.tar -C /mnt/docker/appdata/cowork cli-homes'
  'rsync -a --delete src/ /mnt/docker/appdata/cowork/cli-homes/'
  'echo x > /mnt/docker/appdata/cowork/cli-homes/.noevia-cli-homes'
  'docker compose -p cowork down -v'
  'docker compose -f compose.yaml down --volumes --remove-orphans'
  'docker volume rm cowork_cli-run'
  'docker system prune -af'
)
for line in "${bad[@]}"; do
  printf '#!/usr/bin/env bash\necho start\n%s\n' "$line" >"$work/bad.sh"
  run bash "$CH" scan "$work/bad.sh"
  check "refused: $line" '[ $rc = 1 ] && grep -q "^cli_homes_unsafe=$work/bad.sh:3 " <<<"$out"'
done
good=(
  '# rm -rf /mnt/docker/appdata/cowork/cli-homes (a comment)'
  'docker compose --profile cli-runner up -d --force-recreate --no-deps cli-runner'
  'bash deploy/cli-runner/cli-homes.sh open'
  'bash deploy/cli-runner/cli-homes.sh status'
  'docker compose up -d --no-deps web'
  'rm -rf "$WORK"'
)
for line in "${good[@]}"; do
  printf '#!/usr/bin/env bash\n%s\n' "$line" >"$work/good.sh"
  run bash "$CH" scan "$work/good.sh"
  check "allowed: $line" '[ $rc = 0 ]'
done

# ---------------- the kit refuses a run (lib.sh kit_conf) ----------------
K=$work/kit; mkdir -p "$K"; cp "$kit"/*.sh "$kit"/*.txt "$K/"; cp "$kit/kit.conf.example" "$K/kit.conf"
run bash -c ". '$K/lib.sh'; kit_conf '$K/kit.conf' && echo conf_ok"
check "a clean kit reads its kit.conf" '[ $rc = 0 ] && grep -qx conf_ok <<<"$out"'
printf '#!/usr/bin/env bash\n# a step someone added\nrm -rf /mnt/docker/appdata/cowork/cli-homes\n' >"$K/cleanup-extra.sh"
run bash -c ". '$K/lib.sh'; kit_conf '$K/kit.conf' && echo conf_ok"
check "a kit with a script that deletes the homes refuses at kit_conf" '[ $rc = 1 ] && grep -qx kit_error=cli_homes_unsafe <<<"$out" && grep -q "cleanup-extra.sh:3" <<<"$out" && ! grep -q conf_ok <<<"$out"'
run env KIT_CONF="$K/kit.conf" bash "$K/switch.sh" NOEVIA_CODE_EXECUTOR rust -
check "so does a real kit step (switch.sh), before anything else" '[ $rc != 0 ] && grep -qx kit_error=cli_homes_unsafe <<<"$out"'
run env KIT_CONF="$K/kit.conf" bash "$K/rollback-web.sh" "$work/no-backup"
check "and a rollback (rollback-web.sh)" '[ $rc != 0 ] && grep -qx kit_error=cli_homes_unsafe <<<"$out"'
rm -f "$K/cleanup-extra.sh"
printf '#!/usr/bin/env bash\ndocker compose -p cowork down -v\n' >"$K/teardown.sh"
run bash -c ". '$K/lib.sh'; kit_conf '$K/kit.conf'"
check "a kit script that removes Compose volumes refuses too" '[ $rc = 1 ] && grep -q "teardown.sh:2 (removes volumes)" <<<"$out"'
rm -f "$K/teardown.sh" "$K/check-cli-homes.sh"
run bash -c ". '$K/lib.sh'; kit_conf '$K/kit.conf'"
check "a kit without the checker refuses" '[ $rc = 1 ] && grep -qx kit_error=cli_homes_check_missing <<<"$out"'

# ---------------- snapshot / verify (the cutover's before and after) ----------------
H=$work/host; mkdir -p "$H/boot" "$H/cli-homes"; printf x >"$H/cli-homes.img"; printf k >"$H/boot/cli-homes.key"; chmod 0400 "$H/boot/cli-homes.key"
export CLI_HOMES_IMG=$H/cli-homes.img CLI_HOMES_MNT=$H/cli-homes CLI_HOMES_KEY=$H/boot/cli-homes.key
run bash "$CH" snapshot "$work/snap"; run bash "$CH" verify "$work/snap"
check "verify after an untouched run passes" '[ $rc = 0 ] && grep -qx cli_homes_verify=ok <<<"$out"'
chmod 0600 "$CLI_HOMES_KEY"; run bash "$CH" verify "$work/snap"
check "a re-moded key is refused" '[ $rc = 1 ] && grep -q cli_homes_changed=REFUSED <<<"$out"'
chmod 0400 "$CLI_HOMES_KEY"; cp "$CLI_HOMES_IMG" "$H/copy"; rm -f "$CLI_HOMES_IMG"; mv "$H/copy" "$CLI_HOMES_IMG"
run bash "$CH" verify "$work/snap"
check "a recreated image (same bytes, new inode) is refused" '[ $rc = 1 ] && grep -q "image" <<<"$out"'
run bash "$CH" snapshot "$work/snap"; rmdir "$CLI_HOMES_MNT"; run bash "$CH" verify "$work/snap"
check "a deleted mount point is refused" '[ $rc = 1 ]'
rm -rf "$H"; run bash "$CH" snapshot "$work/snap0"; run bash "$CH" verify "$work/snap0"
check "with the profile off (nothing there) and nothing made, verify passes" '[ $rc = 0 ]'
mkdir -p "$H"; printf x >"$CLI_HOMES_IMG"; run bash "$CH" verify "$work/snap0"
check "but an image that appears during a release is refused too" '[ $rc = 1 ]'
unset CLI_HOMES_IMG CLI_HOMES_MNT CLI_HOMES_KEY

# ---------------- cli-homes.sh never re-formats, and stays locked without its key ----------------
L=$work/luks; mkdir -p "$L/bin" "$L/mnt"; log=$L/calls
for t in cryptsetup mount umount mkfs mountpoint; do
  # Nothing is open or mounted yet: `cryptsetup status` and `mountpoint` say no.
  printf '#!/usr/bin/env bash\necho "%s $*" >>"%s"\n[ "%s" != mountpoint ] || exit 1\n[ "%s $1" != "cryptsetup status" ] || exit 4\nexit 0\n' "$t" "$log" "$t" "$t" >"$L/bin/$t"; chmod +x "$L/bin/$t"
done
printf '#!/usr/bin/env bash\n[ -f "%s/running" ] && echo cowork-cli-runner-1\nexit 0\n' "$L" >"$L/bin/docker"; chmod +x "$L/bin/docker"
lenv=(env CLI_HOMES_IMG="$L/cli-homes.img" CLI_HOMES_MNT="$L/mnt" CLI_HOMES_KEY="$L/key" CLI_HOMES_CRYPTSETUP="$L/bin/cryptsetup"
  CLI_HOMES_MOUNT="$L/bin/mount" CLI_HOMES_UMOUNT="$L/bin/umount" CLI_HOMES_MKFS="$L/bin/mkfs" CLI_HOMES_MOUNTPOINT="$L/bin/mountpoint"
  CLI_HOMES_DOCKER="$L/bin/docker")
CHS="$repo/deploy/cli-runner/cli-homes.sh"
printf existing >"$L/cli-homes.img"; : >"$log"
run "${lenv[@]}" bash "$CHS" create
check "create refuses when the image exists, and touches nothing" '[ $rc = 1 ] && grep -q "refused" <<<"$out" && [ ! -s "$log" ] && [ "$(cat "$L/cli-homes.img")" = existing ] && [ ! -e "$L/key" ]'
rm -f "$L/cli-homes.img"; printf k >"$L/key"
run "${lenv[@]}" bash "$CHS" create
check "create refuses when a key exists without an image" '[ $rc = 1 ] && [ ! -e "$L/cli-homes.img" ] && [ "$(cat "$L/key")" = k ]'
printf existing >"$L/cli-homes.img"; rm -f "$L/key"
run "${lenv[@]}" bash "$CHS" open
check "open without its key stays locked and says so" '[ $rc = 1 ] && grep -q "stay locked" <<<"$out" && ! grep -q "cryptsetup open" "$log"'
printf k >"$L/key"; : >"$L/mnt/.noevia-cli-homes"
run "${lenv[@]}" bash "$CHS" open
check "open unlocks and mounts" '[ $rc = 0 ] && grep -q "^cryptsetup open --type luks2 --key-file $L/key $L/cli-homes.img noevia-cli-homes" "$log" && grep -q "^mount -o nodev,nosuid" "$log"'
: >"$L/running"; run "${lenv[@]}" bash "$CHS" close
check "close refuses while cli-runner runs" '[ $rc = 1 ] && grep -q "refused" <<<"$out"'
rm -f "$L/running"; run "${lenv[@]}" bash "$CHS" close
check "close works once it stopped" '[ $rc = 0 ]'
check "no step re-formatted anything" '! grep -qE "luksFormat|^mkfs" "$log"'

echo "test-cli-homes: $passes passed, $fails failed"
[ "$fails" = 0 ]
