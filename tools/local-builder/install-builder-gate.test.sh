#!/usr/bin/env bash
set -euo pipefail
script=$1 scenario=$2
root=$(mktemp -d /tmp/lb.XXXXXX)
trap 'rm -rf -- "$root"' EXIT
export FIXTURE_ROOT=$root
mkdir -p "$root"/{etc/systemd/system,run,flags,bin}
printf 'unrelated unit\n' > "$root/etc/systemd/system/keep.service"
printf '# synthetic gate\n' > "$root/gate.py"
sha=$(sha256sum "$root/gate.py"); sha=${sha%% *}
cat > "$root/bin/fake" <<'FAKE'
#!/usr/bin/env bash
set -euo pipefail
cmd=${0##*/}
printf '%s %s\n' "$cmd" "$*" >> "$FIXTURE_ROOT/commands"
case $cmd in
  id) echo 0 ;;
  stat)
    mode=$(/usr/bin/stat -c %a -- "$4")
    uid=0
    [[ $4 != */gate.env || ! -e $FIXTURE_ROOT/changed-owner ]] || uid=33
    if [[ $2 == '%u:%g:%a' ]]; then echo "$uid:0:$mode"; else echo "$mode:local-builder-gate:local-builder-gate"; fi
    ;;
  flock) [[ ${BUSY_LOCK:-0} == 0 ]] ;;
  getent)
    if (( $# == 1 )); then
      [[ ! -e $FIXTURE_ROOT/passwd ]] || cat "$FIXTURE_ROOT/passwd"
      echo 'builder-fixture:x:2121:2121::/nonexistent:/usr/sbin/nologin'
      exit
    fi
    [[ $2 != builder-fixture ]] || { echo 'builder-fixture:x:2121:2121::/nonexistent:/usr/sbin/nologin'; exit; }
    file=$FIXTURE_ROOT/$1
    [[ -f $file ]] || exit 2
    IFS=: read -r entry _ entry_id _ < "$file"
    [[ $2 == "$entry" || $2 == "$entry_id" ]] || exit 2
    cat "$file"
    ;;
  groupadd) printf '%s:x:%s:\n' "$4" "$3" > "$FIXTURE_ROOT/group" ;;
  useradd)
    uid=991 gid=992 marker=
    while (( $# > 1 )); do
      case $1 in
        --uid) uid=$2; shift ;; --gid) gid=$2; shift ;; --comment) marker=$2; shift ;;
      esac
      shift
    done
    printf '%s:x:%s:%s:%s:/nonexistent:/usr/sbin/nologin\n' "$1" "$uid" "$gid" "$marker" > "$FIXTURE_ROOT/passwd"
    [[ ${FAIL_ACCOUNT:-0} == 0 ]]
    ;;
  userdel) rm -- "$FIXTURE_ROOT/passwd" ;;
  groupdel) rm -- "$FIXTURE_ROOT/group" ;;
  systemctl)
    socket=$FIXTURE_ROOT/run/local-builder-gate/model
    case $1 in
      show) echo not-found ;;
      enable)
        mkdir "${socket%/*}"
        umask 0117
        python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$socket"
        ;;
      disable) rm -f -- "$socket"; [[ ! -d ${socket%/*} ]] || rmdir -- "${socket%/*}" ;;
      is-active) [[ ${FAIL_START:-0} == 0 ]] ;;
    esac ;;
esac
FAKE
chmod +x "$root/bin/fake"
for cmd in id getent groupadd useradd userdel groupdel systemctl stat flock; do ln -s fake "$root/bin/$cmd"; done
export ID=$root/bin/id GETENT=$root/bin/getent GROUPADD=$root/bin/groupadd USERADD=$root/bin/useradd
export FLOCK=$root/bin/flock USERDEL=$root/bin/userdel GROUPDEL=$root/bin/groupdel SYSTEMCTL=$root/bin/systemctl STAT=$root/bin/stat
args=(--root "$root" --gate-src "$root/gate.py" --gate-sha256 "$sha" --socket /run/local-builder-gate/model
      --upstream "http://fixture.invalid:9" --daily-cap 7)
flags=(--pause-file /flags/pause --window-pause-file /flags/window --heartbeat-file /flags/heartbeat
  --builder-user builder-fixture)
state=$root/etc/local-builder-gate
unit=$root/etc/systemd/system/local-builder-gate.service
clean() { [[ ! -e $state/gate.env && ! -e $state/model-gate.py && ! -e $unit && ! -e $root/passwd && ! -e $root/group && ! -e $root/run/local-builder-gate && ! -e $root/etc/local-builder-gate.service.receipt ]]; }

case $scenario in
  inputs)
    if bash "$script" "${args[@]}" --pause-file /flags/pause > "$root/check" 2>&1; then
      echo 'incomplete pause configuration accepted' >&2; exit 1
    fi
    grep -Fq -- '--window-pause-file' "$root/check"
    grep -Fq -- '--heartbeat-file' "$root/check"
    clean
    ;;
  preview)
    bash "$script" "${args[@]}" "${flags[@]}" > "$root/check"
    clean
    grep -Fq 'usermod -aG local-builder-gate builder-fixture' "$root/check"
    bash "$script" apply "${args[@]}" "${flags[@]}"
    [[ $(grep -c '^ExecStartPre=' "$unit") == 3 ]]
    grep -Fq 'ExecStart=' "$unit"
    while IFS= read -r exec; do
      grep -Fxq -- "$exec" "$root/check"
      read -ra parts <<< "${exec#*=}"
      for path in "${parts[@]}"; do
        if [[ $path == /* ]]; then
          [[ -e $path ]]
          grep -Fxq -- "$path" "$root/check"
        fi
      done
    done < <(grep -E '^ExecStart(Pre)?=' "$unit")
    grep -Fq "GATE_PAUSE_FILES=$root/flags/pause:$root/flags/window" "$state/gate.env"
    grep -Fq "GATE_HEARTBEAT_FILE=$root/flags/heartbeat" "$state/gate.env"
    grep -Fq 'GATE_DAILY_REQUESTS=7' "$state/gate.env"
    grep -Fq 'User=local-builder-gate' "$unit"
    grep -Fq 'Group=local-builder-gate' "$unit"
    ! grep -Fq 'usermod' "$root/commands" || exit 1
    if bash "$script" apply "${args[@]}" "${flags[@]}" > /dev/null 2>&1; then exit 1; fi
    bash "$script" rollback --root "$root"
    bash "$script" rollback --root "$root"
    clean
    [[ $(cat "$root/etc/systemd/system/keep.service") == 'unrelated unit' ]]
    printf 'pre-existing unit\n' > "$unit"
    if bash "$script" apply "${args[@]}" "${flags[@]}" > /dev/null 2>&1; then exit 1; fi
    [[ $(cat "$unit") == 'pre-existing unit' ]]
    ;;
  partial)
    if FAIL_ACCOUNT=1 bash "$script" apply "${args[@]}" "${flags[@]}" > "$root/failed" 2>&1; then exit 1; fi
    clean || { echo 'partially created account survived' >&2; exit 1; }
    grep -Fq 'rolled back' "$root/failed"
    if FAIL_START=1 bash "$script" apply "${args[@]}" "${flags[@]}" > "$root/failed" 2>&1; then exit 1; fi
    clean
    grep -Fq 'rolled back' "$root/failed"
    ;;
  replaced|mode|owner)
    bash "$script" apply "${args[@]}" "${flags[@]}" > "$root/apply"
    case $scenario in
      replaced) printf 'replacement\n' > "$state/gate.env" ;;
      mode) chmod 644 "$state/gate.env" ;;
      owner) : > "$root/changed-owner" ;;
    esac
    if bash "$script" rollback --root "$root" > "$root/rollback" 2>&1; then
      echo 'rollback removed a replaced file' >&2; exit 1
    fi
    [[ -f $state/gate.env ]]
    [[ $scenario != replaced ]] || grep -Fxq replacement "$state/gate.env"
    grep -Fq 'changed' "$root/rollback"
    [[ ! -e $unit && ! -e $root/passwd && ! -e $root/group && ! -e $state/model-gate.py ]]
    ;;

  membership)
    bash "$script" apply "${args[@]}" "${flags[@]}"
    entry=$(cat "$root/group")
    printf '%sbuilder-fixture\n' "$entry" > "$root/group"
    bash "$script" rollback --root "$root" > "$root/rollback"
    grep -Fq 'gpasswd -d builder-fixture local-builder-gate' "$root/rollback"
    clean
    ;;
  lock)
    for mode in apply rollback; do
      if BUSY_LOCK=1 bash "$script" "$mode" "${args[@]}" "${flags[@]}" > "$root/locked" 2>&1; then exit 1; fi
      grep -Fq 'another gate install or rollback' "$root/locked"
      [[ ! -e $unit && ! -e $root/passwd && ! -e $root/group ]]
    done
    ;;
  socket)
    prefix=/run/local-builder-gate/
    printf -v suffix '%0*d' "$((100 - ${#prefix}))" 0
    if bash "$script" "${args[@]}" "${flags[@]}" --socket "$prefix$suffix" > "$root/socket" 2>&1; then exit 1; fi
    grep -Fq 'shorter than 100 characters' "$root/socket"
    ;;
esac
