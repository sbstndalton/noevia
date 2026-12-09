#!/usr/bin/env bash
# Owner-run installer for a second, Unix-socket model gate.
set -euo pipefail

name=local-builder-gate
unit=$name.service
mode=check
root= socket= src= digest= upstream= upstream_key= heartbeat= daily=
pauses=()
refuse() { printf 'refused: %s\n' "$*" >&2; exit 1; }
usage() {
  printf '%s\n' \
    'install-builder-gate.sh [check|apply] --gate-src FILE --gate-sha256 SHA256 --socket PATH' \
    '    --upstream HTTP_ORIGIN --daily-cap REQUESTS --pause-file PATH [--pause-file PATH ...]' \
    '    [--upstream-key FILE] [--heartbeat-file FILE]' \
    'install-builder-gate.sh rollback'
}
case "${1-}" in
  check|apply|rollback) mode=$1; shift ;;
  -h|--help) usage; exit 0 ;;
esac
while (( $# )); do
  (( $# >= 2 )) || refuse "$1 needs a value"
  case $1 in
    --root) root=$2 ;;
    --socket) socket=$2 ;;
    --gate-src) src=$2 ;;
    --gate-sha256) digest=$2 ;;
    --upstream) upstream=$2 ;;
    --upstream-key) upstream_key=$2 ;;
    --heartbeat-file) heartbeat=$2 ;;
    --daily-cap) daily=$2 ;;
    --pause-file) pauses+=("$2") ;;
    *) usage >&2; refuse "unknown option $1" ;;
  esac
  shift 2
done

safe_path() {
  [[ $1 =~ ^(/[[:alnum:]_.-]+)+$ && $1/ != */../* && $1/ != */./* ]]
}
if [[ -n $root ]]; then
  safe_path "$root" && [[ -d $root && ! -L $root ]] || refuse "invalid test root"
  : "${ID:?required for test root}" "${GETENT:?required for test root}" "${USERADD:?required for test root}"
  : "${USERDEL:?required for test root}" "${GROUPDEL:?required for test root}" "${SYSTEMCTL:?required for test root}"
  root=$("${REALPATH:-realpath}" -e -- "$root")
  safe_path "$root" || refuse "test root must be a dedicated directory"
else
  export PATH=/usr/sbin:/usr/bin:/sbin:/bin
  ID=id GETENT=getent USERADD=useradd USERDEL=userdel GROUPDEL=groupdel SYSTEMCTL=systemctl
  INSTALL=install MKDIR=mkdir RM=rm RMDIR=rmdir CMP=cmp SHA256SUM=sha256sum
  STAT=stat OPENSSL=openssl PYTHON=python3 SLEEP=sleep
fi
INSTALL=${INSTALL:-install} MKDIR=${MKDIR:-mkdir} RM=${RM:-rm} RMDIR=${RMDIR:-rmdir}
CMP=${CMP:-cmp} SHA256SUM=${SHA256SUM:-sha256sum} STAT=${STAT:-stat}
OPENSSL=${OPENSSL:-openssl} PYTHON=${PYTHON:-python3} SLEEP=${SLEEP:-sleep}

state=$root/etc/$name
unit_file=$root/etc/systemd/system/$unit
runtime=$root/run/$name
key=$state/client.key
if [[ $mode != check ]]; then
  [[ $("$ID" -u) == 0 ]] || refuse 'run with sudo'
fi

absent() { [[ ! -e $1 && ! -L $1 ]]; }
sum_of() {
  local digest_line
  digest_line=$("$SHA256SUM" -- "$1") || return
  printf '%s\n' "${digest_line%% *}"
}

rollback() {
  if absent "$state"; then
    absent "$unit_file" || { printf 'refused: unit has no installer receipt\n' >&2; return 1; }
    printf 'nothing was installed\n'
    return 0
  fi
  if [[ -L $state || ! -f $state/receipt ]] || ! read -r marker < "$state/receipt" || [[ $marker != "$unit" ]]; then
    printf 'refused: installer receipt missing or invalid\n' >&2
    return 1
  fi
  local uid gid passwd_entry group_entry entry_uid entry_gid members
  if [[ -f $state/account ]]; then
    read -r uid gid < "$state/account" || return
    [[ $uid =~ ^[0-9]+$ && $gid =~ ^[0-9]+$ ]] || return 1
    if passwd_entry=$("$GETENT" passwd "$name"); then
      IFS=: read -r _ _ entry_uid entry_gid _ <<< "$passwd_entry"
      [[ $uid == "$entry_uid" && $gid == "$entry_gid" ]] || { printf 'refused: account changed\n' >&2; return 1; }
    fi
    if group_entry=$("$GETENT" group "$name"); then
      IFS=: read -r _ _ entry_gid members <<< "$group_entry"
      [[ $gid == "$entry_gid" && -z $members ]] || { printf 'refused: group changed\n' >&2; return 1; }
    fi
  fi
  if ! absent "$unit_file"; then
    if [[ -L $unit_file ]] || ! "$CMP" -s -- "$state/unit" "$unit_file"; then
      printf 'refused: unit changed since installation\n' >&2
      return 1
    fi
    "$SYSTEMCTL" disable --now "$unit" || return
    "$RM" -- "$unit_file" || return
  fi
  "$SYSTEMCTL" daemon-reload || return
  if [[ -n ${passwd_entry:-} ]]; then "$USERDEL" "$name" || return; fi
  if [[ -n ${group_entry:-} ]] && "$GETENT" group "$name" >/dev/null; then "$GROUPDEL" "$name" || return; fi
  "$RM" -f -- "$state/account" "$state/gate.env" "$state/model-gate.py" "$state/unit" "$key" "$state/receipt" || return
  "$RMDIR" -- "$state" || return
  printf 'rolled back %s\n' "$unit"
}

if [[ $mode == rollback ]]; then rollback; exit; fi

safe_path "$socket" && [[ ${socket%/*} == "/run/$name" && ${#root}+${#socket} -lt 108 ]] ||
  refuse "socket must be a Unix socket path directly under /run/$name"
safe_path "$src" && [[ -f $src && $digest =~ ^[a-f0-9]{64}$ ]] || refuse 'reviewed gate source and SHA256 required'
[[ $(sum_of "$src") == "$digest" ]] || refuse 'gate source hash does not match'
"$PYTHON" -I -B -c 'import sys; compile(open(sys.argv[1], "rb").read(), "model-gate.py", "exec")' "$src" ||
  refuse 'gate source does not compile'
[[ $upstream =~ ^http://[[:alnum:].-]+(:[0-9]{1,5})?$ ]] || refuse 'upstream must be one HTTP origin'
if [[ ${upstream#http://} == *:* ]]; then
  port=${upstream##*:}
  (( 10#$port > 0 && 10#$port <= 65535 )) || refuse 'invalid upstream port'
fi
[[ $daily =~ ^[1-9][0-9]{0,5}$ ]] || refuse 'daily cap must be a positive request count'
(( ${#pauses[@]} )) || refuse 'give the pause files used by the existing gate'
if [[ -n $upstream_key ]]; then
  safe_path "$upstream_key" && [[ -f $upstream_key && ! -L $upstream_key ]] ||
    refuse 'upstream key must be a regular file'
  key_mode=$("$STAT" -c '%u:%a' -- "$upstream_key")
  [[ $key_mode == 0:600 || $key_mode == 0:400 ]] || refuse 'upstream key must be root-only'
fi
pause_paths=()
for flag in "${pauses[@]}"; do
  safe_path "$flag" && [[ -d $root${flag%/*} ]] || refuse "pause file parent must exist: $flag"
  pause_paths+=("$root$flag")
done
pause_csv=$(IFS=:; printf '%s' "${pause_paths[*]}")
if [[ -n $heartbeat ]]; then
  safe_path "$heartbeat" && [[ -d $root${heartbeat%/*} ]] || refuse 'heartbeat parent must exist'
  heartbeat=$root$heartbeat
fi

preflight() {
  absent "$state" && absent "$unit_file" && absent "$runtime" || refuse 'installer paths already exist'
  [[ -d ${unit_file%/*} ]] || refuse 'systemd unit directory is missing'
  if "$GETENT" passwd "$name" >/dev/null || "$GETENT" group "$name" >/dev/null; then
    refuse 'installer account or group already exists'
  fi
  [[ $("$SYSTEMCTL" show -p LoadState --value "$unit") == not-found ]] || refuse 'unit name already exists'
}
preflight

printf '%s\n' 'would create:' "$state" "$state/receipt" "$state/account" "$state/model-gate.py" \
  "$state/gate.env" "$key (root-only)" "$state/unit" "$unit_file" \
  "${unit_file%/*}/multi-user.target.wants/$unit" "$runtime" "$root$socket"
printf '%s\n' 'would run:' \
  "$MKDIR -m 0755 $state" "$USERADD --system --user-group --no-create-home --shell /usr/sbin/nologin $name" \
  "$GETENT passwd $name" "$INSTALL -m 0644 $src $state/model-gate.py" \
  "$SHA256SUM $state/model-gate.py" "$OPENSSL rand -hex 32 > $key" "$INSTALL -m 0644 $state/unit $unit_file" \
  "$SYSTEMCTL daemon-reload" "$SYSTEMCTL enable --now $unit" "$SYSTEMCTL is-active --quiet $unit" \
  "$SLEEP 1 (up to ten times while waiting for the socket)"
[[ $mode == apply ]] || exit 0

umask 077
"$MKDIR" -m 0755 -- "$state"
printf '%s\n' "$unit" > "$state/receipt"
on_exit() {
  local status=$?
  if (( status != 0 )); then
    printf 'apply failed; restoring the previous state\n' >&2
    rollback || printf 'rollback incomplete; inspect the installer receipt and retry rollback\n' >&2
  fi
}
trap on_exit EXIT
"$USERADD" --system --user-group --no-create-home --shell /usr/sbin/nologin "$name"
entry=$("$GETENT" passwd "$name")
IFS=: read -r _ _ uid gid _ <<< "$entry"
[[ $uid =~ ^[0-9]+$ && $gid =~ ^[0-9]+$ ]] || refuse 'could not record the new system account'
printf '%s %s\n' "$uid" "$gid" > "$state/account"
"$INSTALL" -m 0644 -- "$src" "$state/model-gate.py"
[[ $(sum_of "$state/model-gate.py") == "$digest" ]] || refuse 'source changed during installation'
"$OPENSSL" rand -hex 32 > "$key"
printf '%s\n' \
  "GATE_SOCKET=$root$socket" "GATE_UPSTREAM=$upstream" "GATE_DAILY_REQUESTS=$daily" \
  "GATE_PAUSE_FILES=$pause_csv" 'GATE_MAX_TOKENS=2048' 'GATE_CAN_SWAP=false' \
  'GATE_AUTOLOAD=false' 'GATE_MAX_SWAPS_PER_HOUR=0' 'GATE_LISTEN=' \
  "GATE_HEARTBEAT_FILE=$heartbeat" > "$state/gate.env"
{
  printf '%s\n' '[Unit]' 'Description=Local builder model gate' 'After=network-online.target' \
    '[Service]' 'Type=exec' "User=$name" "Group=$name" "RuntimeDirectory=$name" 'RuntimeDirectoryMode=0750' \
    "EnvironmentFile=$state/gate.env"
  if [[ -n $upstream_key ]]; then
    printf '%s\n' "LoadCredential=upstream.key:$upstream_key" 'Environment=GATE_UPSTREAM_KEY_FILE=%d/upstream.key'
  fi
  for flag in "${pause_paths[@]}"; do
    printf 'ExecStartPre=/usr/bin/test -x %s\n' "${flag%/*}"
  done
  printf '%s\n' "ExecStart=/usr/bin/python3 -I -B $state/model-gate.py" 'Restart=on-failure' \
    'RestartSec=5' 'NoNewPrivileges=yes' 'ProtectSystem=strict' 'ProtectHome=read-only' 'PrivateDevices=yes' \
    'PrivateTmp=yes' 'RestrictAddressFamilies=AF_UNIX AF_INET' 'MemoryMax=256M' 'TasksMax=64' \
    '[Install]' 'WantedBy=multi-user.target'
} > "$state/unit"
absent "$unit_file" || refuse 'unit path appeared during installation'
"$INSTALL" -m 0644 -- "$state/unit" "$unit_file"
"$SYSTEMCTL" daemon-reload
"$SYSTEMCTL" enable --now "$unit"
for (( attempt=0; attempt<10; attempt++ )); do
  "$SYSTEMCTL" is-active --quiet "$unit" || refuse 'builder gate failed to start'
  [[ ! -S $root$socket ]] || break
  "$SLEEP" 1
done
[[ -S $root$socket ]] || refuse 'builder gate socket never appeared'
trap - EXIT
printf 'applied: %s is active\n' "$unit"
