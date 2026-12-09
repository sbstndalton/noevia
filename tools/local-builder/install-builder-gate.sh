#!/usr/bin/env bash
# Owner-run installer for a second, Unix-socket model gate.
set -euo pipefail

name=local-builder-gate unit=local-builder-gate.service mode=check
root= socket= src= digest= upstream= upstream_key= daily= pause= window= heartbeat= builder=
refuse() { printf 'refused: %s\n' "$*" >&2; exit 1; }
usage() {
  printf '%s\n' \
    'install-builder-gate.sh [check|apply] --gate-src FILE --gate-sha256 SHA256 --socket PATH' \
    '    --upstream HTTP_ORIGIN --daily-cap REQUESTS --builder-user USER' \
    '    --pause-file PATH --window-pause-file PATH --heartbeat-file PATH [--upstream-key FILE]' \
    'install-builder-gate.sh rollback'
}
case "${1-}" in check|apply|rollback) mode=$1; shift ;; -h|--help) usage; exit ;; esac
while (( $# )); do
  (( $# >= 2 )) || refuse "$1 needs a value"
  case $1 in
    --root) root=$2 ;; --socket) socket=$2 ;; --gate-src) src=$2 ;; --gate-sha256) digest=$2 ;;
    --upstream) upstream=$2 ;; --upstream-key) upstream_key=$2 ;; --daily-cap) daily=$2 ;;
    --pause-file) pause=$2 ;; --window-pause-file) window=$2 ;; --heartbeat-file) heartbeat=$2 ;;
    --builder-user) builder=$2 ;; *) usage >&2; refuse "unknown option $1" ;;
  esac
  shift 2
done

safe_path() { [[ $1 =~ ^(/[[:alnum:]_.-]+)+$ && $1/ != */../* && $1/ != */./* ]]; }
absent() { [[ ! -e $1 && ! -L $1 ]]; }
if [[ -n $root ]]; then
  safe_path "$root" && [[ -d $root && ! -L $root ]] || refuse 'invalid test root'
  : "${ID:?required for test root}" "${GETENT:?required for test root}" "${USERADD:?required for test root}"
  : "${USERDEL:?required for test root}" "${GROUPADD:?required for test root}" "${GROUPDEL:?required for test root}"
  : "${SYSTEMCTL:?required for test root}" "${FLOCK:?required for test root}"
  root=$("${REALPATH:-realpath}" -e -- "$root")
  safe_path "$root" || refuse 'test root must be a dedicated directory'
else
  export PATH=/usr/sbin:/usr/bin:/sbin:/bin
  ID=id GETENT=getent USERADD=useradd USERDEL=userdel GROUPADD=groupadd GROUPDEL=groupdel SYSTEMCTL=systemctl FLOCK=flock
  INSTALL=install MKDIR=mkdir RM=rm SHA256SUM=sha256sum STAT=stat PYTHON=python3 SLEEP=sleep
fi
INSTALL=${INSTALL:-install} MKDIR=${MKDIR:-mkdir} RM=${RM:-rm}
SHA256SUM=${SHA256SUM:-sha256sum} STAT=${STAT:-stat} PYTHON=${PYTHON:-python3} SLEEP=${SLEEP:-sleep}

state=$root/etc/$name receipt=$root/etc/$unit.receipt
unit_file=$root/etc/systemd/system/$unit runtime=$root/run/$name
[[ $mode == check || $("$ID" -u) == 0 ]] || refuse 'run with sudo'
lock_installer() {
  umask 077
  if absent "$state"; then "$MKDIR" -m 0755 -- "$state" 2>/dev/null || [[ -d $state ]]; fi
  if [[ -L $state || ! -d $state || $("$STAT" -c '%u:%g:%a' -- "$state") != 0:*:755 ||
        -L $state/installer.lock || ( -e $state/installer.lock && ! -f $state/installer.lock ) ]]; then
    refuse 'invalid installer state directory or lock'
  fi
  exec 9>> "$state/installer.lock"
  "$FLOCK" -n 9 || refuse 'another gate install or rollback is active'
}
record() { printf '%s %s %s\n' "$1" "$2" "$3" >> "$receipt"; }
sum_of() {
  local line
  line=$("$SHA256SUM" -- "$@") || return
  printf '%s\n' "${line%% *}"
}

proof() { printf '%s:%s:%s:%s\n' "$1" "$("$ID" -u)" "$("$ID" -g)" "$2"; }
matches() {
  [[ ! -L $1 && -f $1 && "$(sum_of "$1"):$("$STAT" -c '%u:%g:%a' -- "$1")" == "$2" ]]
}

remove_identity() {
  local kind=$1 expected=$2 command=$3 row id gid annotation status users primary member
  local -a members
  if row=$("$GETENT" "$kind" "$name"); then
    if [[ $kind == passwd ]]; then
      IFS=: read -r _ _ id gid annotation _ <<< "$row"
      [[ $id:$gid:$annotation != "$expected" ]] || { "$command" "$name"; return; }
    else
      IFS=: read -r _ _ gid annotation <<< "$row"
      if [[ $gid == "$expected" ]]; then
        users=$("$GETENT" passwd) || return
        while IFS=: read -r member _ _ primary _; do
          if [[ $primary == "$gid" ]]; then printf 'preserving primary group for %s\n' "$member" >&2; return 1; fi
        done <<< "$users"
        if [[ -n $annotation ]]; then
          printf 'supplementary members: %s\n' "$annotation"
          IFS=, read -ra members <<< "$annotation"
          for member in "${members[@]}"; do printf 'gpasswd -d %q %q\n' "$member" "$name"; done
        fi
        "$command" "$name"
        return
      fi
    fi
    printf 'preserving changed %s %s\n' "$kind" "$name" >&2
    return 1
  else
    status=$?
    [[ $status == 2 ]]
  fi
}

rollback() {
  if absent "$receipt"; then
    absent "$state/gate.env" && absent "$state/model-gate.py" && absent "$unit_file" || { printf 'refused: installer receipt missing\n' >&2; return 1; }
    printf 'nothing was installed\n'; return 0
  fi
  [[ -f $receipt && ! -L $receipt && ! -L $state ]] || return 1
  local phase item value marker failed=0 path
  local -A intent=()
  {
    read -r marker && [[ $marker == "$unit" ]] || return 1
    while read -r phase item value; do
      case $item in state|group|account|gate.env|model-gate.py|unit|service) ;; *) return 1 ;; esac
      case $phase in
        intent) intent[$item]=$value ;;
        done) [[ ${intent[$item]:-} == "$value" ]] || return 1 ;;
        *) return 1 ;;
      esac
    done
  } < "$receipt"
  if ! absent "$unit_file"; then
    matches "$unit_file" "${intent[unit]:-}" ||
      { printf 'preserving changed unit %s\n' "$unit_file" >&2; return 1; }
    if [[ -n ${intent[service]:-} ]]; then "$SYSTEMCTL" disable --now "$unit" || return; fi
    "$RM" -- "$unit_file" || return
    "$SYSTEMCTL" daemon-reload || return
  fi
  for item in gate.env model-gate.py; do
    path=$state/$item
    absent "$path" && continue
    if matches "$path" "${intent[$item]:-}"; then
      "$RM" -- "$path" || failed=1
    else
      printf 'preserving changed file %s\n' "$path" >&2
      failed=1
    fi
  done
  if [[ -n ${intent[account]:-} ]]; then remove_identity passwd "${intent[account]}" "$USERDEL" || failed=1; fi
  if [[ -n ${intent[group]:-} ]]; then remove_identity group "${intent[group]}" "$GROUPDEL" || failed=1; fi
  (( !failed )) || return 1
  "$RM" -- "$receipt" || return
  printf 'rolled back %s\n' "$unit"
}
if [[ $mode == rollback ]]; then lock_installer; rollback; exit; fi

missing=()
[[ -n $pause ]] || missing+=(--pause-file)
[[ -n $window ]] || missing+=(--window-pause-file)
[[ -n $heartbeat ]] || missing+=(--heartbeat-file)
[[ -n $builder ]] || missing+=(--builder-user)
(( ${#missing[@]} == 0 )) || refuse "missing ${missing[*]}"
[[ $pause != "$window" && $pause != "$heartbeat" && $window != "$heartbeat" ]] || refuse 'three distinct control files required'
for flag in "$pause" "$window" "$heartbeat"; do
  safe_path "$flag" && [[ -d $root${flag%/*}/ ]] || refuse "control file parent must exist: $flag"
done
(( ${#socket} < 100 )) || refuse 'socket path must be shorter than 100 characters'
safe_path "$socket" && [[ ${socket%/*} == "/run/$name" && ${#root}+${#socket} -lt 108 ]] ||
  refuse "socket path must be directly under /run/$name"
safe_path "$src" && [[ -f $src && $digest =~ ^[a-f0-9]{64}$ && $(sum_of "$src") == "$digest" ]] ||
  refuse 'reviewed gate source and matching SHA256 required'
"$PYTHON" -I -B -c 'import sys; compile(open(sys.argv[1], "rb").read(), "model-gate.py", "exec")' "$src"
[[ $upstream =~ ^http://[[:alnum:].-]+(:[0-9]{1,5})?$ ]] || refuse 'upstream must be one HTTP origin'
if [[ ${upstream#http://} == *:* ]]; then
  port=${upstream##*:}; (( 10#$port > 0 && 10#$port <= 65535 )) || refuse 'invalid upstream port'
fi
[[ $daily =~ ^[1-9][0-9]{0,5}$ ]] || refuse 'daily cap must be a positive request count'
if [[ -n $upstream_key ]]; then
  safe_path "$upstream_key" && [[ -f $upstream_key && ! -L $upstream_key ]] || refuse 'invalid upstream credential file'
  key_mode=$("$STAT" -c '%u:%a' -- "$upstream_key")
  [[ $key_mode == 0:600 || $key_mode == 0:400 ]] || refuse 'upstream credential must be root-only'
fi
[[ $builder =~ ^[a-z_][a-z0-9_-]*$ && $builder != "$name" ]] || refuse 'invalid builder account'
builder_entry=$("$GETENT" passwd "$builder") || refuse 'builder account does not exist'
IFS=: read -r _ _ builder_uid _ <<< "$builder_entry"
[[ $builder_uid =~ ^[1-9][0-9]*$ ]] || refuse 'builder account must be unprivileged'
preflight() {
  absent "$receipt" && absent "$state/gate.env" && absent "$state/model-gate.py" &&
    absent "$unit_file" && absent "$runtime" || refuse 'installer paths already exist'
  [[ -d ${unit_file%/*} ]] || refuse 'systemd unit directory is missing'
  if "$GETENT" passwd "$name" >/dev/null || "$GETENT" group "$name" >/dev/null; then refuse 'account or group already exists'; fi
  [[ $("$SYSTEMCTL" show -p LoadState --value "$unit") == not-found ]] || refuse 'unit name already exists'
}
[[ $mode != check ]] || preflight

# Choose IDs before creating either identity so an interrupted creation still has a receipt.
for (( number=999; number>=101; number-- )); do
  if ! "$GETENT" passwd "$number" >/dev/null && ! "$GETENT" group "$number" >/dev/null; then break; fi
done
(( number >= 101 )) || refuse 'no free system account ID'
annotation=builder-install-$$
group_args=(--system --gid "$number" "$name")
user_args=(--system --uid "$number" --gid "$number" --no-user-group --no-create-home
  --shell /usr/sbin/nologin --comment "$annotation" "$name")
controls=("$root$pause" "$root$window" "$root$heartbeat")
parents=()
for path in "${controls[@]}"; do parents+=("${path%/*}"); done
env_text=$(printf '%s\n' "GATE_SOCKET=$root$socket" "GATE_UPSTREAM=$upstream" "GATE_DAILY_REQUESTS=$daily" \
  "GATE_PAUSE_FILES=${controls[0]}:${controls[1]}" "GATE_HEARTBEAT_FILE=${controls[2]}" 'GATE_MAX_TOKENS=2048' \
  'GATE_LISTEN=' 'GATE_CAN_SWAP=false' 'GATE_AUTOLOAD=false' 'GATE_MAX_SWAPS_PER_HOUR=0')
unit_text=$(
  printf '%s\n' '[Unit]' 'Description=Local builder model gate' 'After=network-online.target' \
    '[Service]' 'Type=exec' "User=$name" "Group=$name" "RuntimeDirectory=$name" 'RuntimeDirectoryMode=0750' \
    "EnvironmentFile=$state/gate.env"
  if [[ -n $upstream_key ]]; then
    printf '%s\n' "LoadCredential=upstream.key:$upstream_key" 'Environment=GATE_UPSTREAM_KEY_FILE=%d/upstream.key'
  fi
  printf 'ExecStartPre=/usr/bin/test -x %s\n' "${parents[@]}"
  printf '%s\n' "ExecStart=/usr/bin/python3 -I -B $state/model-gate.py" 'Restart=on-failure' 'RestartSec=5' \
    'NoNewPrivileges=yes' 'ProtectSystem=strict' 'ProtectHome=read-only' 'PrivateDevices=yes' 'PrivateTmp=yes' \
    'RestrictAddressFamilies=AF_UNIX AF_INET' 'MemoryMax=256M' 'TasksMax=64' '[Install]' 'WantedBy=multi-user.target'
)

printf '%s\n' 'existing inputs and executables:' "$src" "${controls[@]}" "${parents[@]}" /usr/bin/test /usr/bin/python3
printf '%s\n' 'would create or reuse:' "$receipt" "$state" "$state/installer.lock" "$state/gate.env" "$state/model-gate.py" "$unit_file" \
  "${unit_file%/*}/multi-user.target.wants/$unit" "$runtime" "$root$socket"
printf '%s\n' 'would run:' "$MKDIR -m 0755 $state (when absent)" "$FLOCK -n on installer.lock" "$GROUPADD ${group_args[*]}" "$USERADD ${user_args[*]}" \
  "$INSTALL -m 0644 $src $state/model-gate.py" "$SHA256SUM (verify source and record generated file hashes)" \
  "$SYSTEMCTL daemon-reload" "$SYSTEMCTL enable --now $unit" \
  "$SYSTEMCTL is-active --quiet $unit" "$STAT -c %a:%U:%G $root$socket" "$SLEEP 1 (while waiting for the socket)"
printf '%s\n' 'unit:' "$unit_text" 'owner command for the builder account:' "sudo usermod -aG $name $builder"
[[ $mode == apply ]] || exit 0

write_generated() {
  local item=$1 path=$2 value=$3 hash
  hash=$(proof "$(printf '%s\n' "$value" | sum_of)" 600)
  record intent "$item" "$hash"
  (set -o noclobber; printf '%s\n' "$value" > "$path")
  record done "$item" "$hash"
}

lock_installer
preflight
(set -o noclobber; printf '%s\n' "$unit" > "$receipt")
trap 'if (( $? )); then printf "apply failed; restoring the previous state\n" >&2; rollback || printf "rollback incomplete; inspect the receipt\n" >&2; fi' EXIT
record intent group "$number"
"$GROUPADD" "${group_args[@]}"
record done group "$number"
identity=$number:$number:$annotation
record intent account "$identity"
"$USERADD" "${user_args[@]}"
record done account "$identity"
source_proof=$(proof "$digest" 644)
record intent model-gate.py "$source_proof"
"$INSTALL" -m 0644 -- "$src" "$state/model-gate.py"
matches "$state/model-gate.py" "$source_proof" || refuse 'source changed during installation'
record done model-gate.py "$source_proof"
write_generated gate.env "$state/gate.env" "$env_text"
write_generated unit "$unit_file" "$unit_text"
"$SYSTEMCTL" daemon-reload
record intent service started
"$SYSTEMCTL" enable --now "$unit"
for (( attempt=0; attempt<10; attempt++ )); do
  "$SYSTEMCTL" is-active --quiet "$unit" || refuse 'builder gate failed to start'
  [[ ! -S $root$socket ]] || break
  "$SLEEP" 1
done
[[ -S $root$socket && $("$STAT" -c '%a:%U:%G' -- "$root$socket") == "660:$name:$name" ]] ||
  refuse 'builder gate socket has missing or incorrect permissions'
record done service started
trap - EXIT
printf 'applied: %s is active\n' "$unit"
