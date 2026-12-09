#!/usr/bin/env bash
set -euo pipefail
script=$1
root=$(mktemp -d "$PWD/.installer-fixture.XXXXXX")
trap 'rm -rf -- "$root"' EXIT
export FIXTURE_ROOT=$root
mkdir -p "$root"/{etc/systemd/system,run,flags,bin}
printf 'unrelated unit\n' > "$root/etc/systemd/system/keep.service"
printf '# synthetic gate\n' > "$root/gate.py"
sha=$(sha256sum "$root/gate.py")
sha=$(cut -d' ' -f1 <<< "$sha")
cat > "$root/bin/fake" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
case ${0##*/} in
  id) echo 0 ;;
  getent)
    [[ ! -f $FIXTURE_ROOT/identity ]] && exit 2
    case $1 in
      passwd) printf '%s:x:991:992::/nonexistent:/usr/sbin/nologin\n' "$2" ;;
      group) printf '%s:x:992:\n' "$2" ;;
    esac ;;
  useradd) : > "$FIXTURE_ROOT/identity" ;;
  userdel) rm -- "$FIXTURE_ROOT/identity" ;;
  groupdel) exit 1 ;;
  systemctl)
    case $1 in
      show) echo not-found ;;
      enable)
        mkdir "$FIXTURE_ROOT/run/local-builder-gate"
        python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' \
          "$FIXTURE_ROOT/run/local-builder-gate/model"
        ;;
      disable)
        rm -- "$FIXTURE_ROOT/run/local-builder-gate/model"
        rmdir -- "$FIXTURE_ROOT/run/local-builder-gate"
        ;;
      is-active) [[ ${FAIL_START:-0} == 0 ]] ;;
    esac ;;
  openssl) printf '%064d\n' 123 ;;
esac
printf '%s %s\n' "${0##*/}" "$*" >> "$FIXTURE_ROOT/commands"
FAKE
chmod +x "$root/bin/fake"
for cmd in id getent useradd userdel groupdel systemctl openssl; do
  ln -s fake "$root/bin/$cmd"
done
export ID=$root/bin/id GETENT=$root/bin/getent USERADD=$root/bin/useradd USERDEL=$root/bin/userdel
export GROUPDEL=$root/bin/groupdel SYSTEMCTL=$root/bin/systemctl OPENSSL=$root/bin/openssl
args=(--root "$root" --gate-src "$root/gate.py" --gate-sha256 "$sha" --socket /run/local-builder-gate/model
      --upstream "http://fixture.invalid:9" --heartbeat-file /flags/heartbeat --daily-cap 7 --pause-file /flags/pause --pause-file /flags/window)
state=$root/etc/local-builder-gate
unit=$root/etc/systemd/system/local-builder-gate.service

bash "$script" "${args[@]}" > "$root/check"
grep -Fq "$unit" "$root/check"
grep -Fq 'would run:' "$root/check"
[[ ! -e $state && ! -e $unit && ! -e $root/identity && ! -e $root/run/local-builder-gate ]]
if grep -Eq '^(useradd|systemctl (daemon-reload|enable))' "$root/commands"; then exit 1; fi

bash "$script" apply "${args[@]}" > "$root/apply"
[[ -f $unit && -f $root/identity && $(stat -c %a "$state/client.key") == 600 ]]
grep -Fq 'GATE_DAILY_REQUESTS=7' "$state/gate.env"
grep -Fq "GATE_HEARTBEAT_FILE=$root/flags/heartbeat" "$state/gate.env"
grep -Fq "GATE_PAUSE_FILES=$root/flags/pause:$root/flags/window" "$state/gate.env"
grep -Fq 'User=local-builder-gate' "$unit"
grep -Fq 'RuntimeDirectory=local-builder-gate' "$unit"
if grep -Fq "$(cat "$state/client.key")" "$root/apply"; then exit 1; fi
grep -Fq 'systemctl enable --now local-builder-gate.service' "$root/commands"
if bash "$script" apply "${args[@]}" > /dev/null 2>&1; then
  echo "duplicate apply was accepted" >&2
  exit 1
fi
bash "$script" rollback --root "$root"
bash "$script" rollback --root "$root"
[[ ! -e $state && ! -e $unit && ! -e $root/identity && ! -e $root/run/local-builder-gate ]]
[[ $(cat "$root/etc/systemd/system/keep.service") == 'unrelated unit' ]]
grep -Fq 'systemctl disable --now local-builder-gate.service' "$root/commands"

if FAIL_START=1 bash "$script" apply "${args[@]}" > "$root/failed" 2>&1; then
  echo "failed start reported success" >&2
  exit 1
fi
[[ ! -e $state && ! -e $unit && ! -e $root/identity && ! -e $root/run/local-builder-gate ]]
grep -Fq 'rolled back' "$root/failed"

printf 'pre-existing unit\n' > "$unit"
if bash "$script" apply "${args[@]}" > /dev/null 2>&1; then
  echo "pre-existing unit was accepted" >&2
  exit 1
fi
[[ $(cat "$unit") == 'pre-existing unit' && ! -e $state && ! -e $root/identity ]]
