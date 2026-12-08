#!/usr/bin/env bash
# Set up the ROCK 5B, bare metal. DRY by default: prints what it would do and changes nothing. Safe to run again.
#
#   sudo ./provision.sh --owner NAME --owner-key mac.pub all                      show the plan
#   sudo ./provision.sh --apply --owner NAME --owner-key mac.pub all              board, walls, sudo log, Hermes (OFF)
#   sudo ./provision.sh --apply --with-npu npu                                    NPU runtime libraries
#   sudo ./provision.sh --apply --with-embedder EMBEDDER.gguf embedder   Diary embedder (left OFF)
# steps: check | base | install | npu | embedder | all (npu and embedder only with their --with flags)
# other: --site FILE (default /etc/home-agent/site.conf)  --fetch-cache DIR  --pins FILE (extra, for tests)
# Before this: disk.sh. After it: switch-on, only when the router rules pass and the review is done
#   sudo ../root/install.sh --apply --profile rock5b switch-on
set -euo pipefail
SRC=$(cd "$(dirname "$0")/.." && pwd)
. "$SRC/root/common.sh"
. "$SRC/rock5b/pins.conf"
ETC=/etc/home-agent
EMBED_LIB=/usr/local/lib/home-agent-embed
EMBED_VAR=/var/lib/home-agent-embed
STEP= OWNER= OWNER_KEY= SITE=$ETC/site.conf NPU=0 MODEL= CACHE= EXTRA_PINS=
while [ $# -gt 0 ]; do
  case $1 in
    --apply) APPLY=1 ;;
    --dry-run) APPLY=0 ;;
    --owner) OWNER=${2:?}; shift ;;
    --owner-key) OWNER_KEY=${2:?}; shift ;;
    --site) SITE=${2:?}; shift ;;
    --with-npu) NPU=1 ;;
    --with-embedder) MODEL=${2:?}; shift ;;
    --fetch-cache) CACHE=${2:?}; shift ;;
    --pins) EXTRA_PINS=${2:?}; shift ;;
    check|base|install|npu|embedder|all) STEP=$1 ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
  shift
done
[ -n "$STEP" ] || { sed -n '2,12p' "$0"; exit 2; }
[ -z "$EXTRA_PINS" ] || . "$EXTRA_PINS"
[ "$APPLY" = 0 ] || [ "$(id -u)" = 0 ] || refuse "run with sudo"
. "$SRC/conf/rock5b.conf"
[ ! -f "$SITE" ] || . "$SITE"
export APPLY

step_check() {
  say "is this the board the kit was made for?"
  [ "$(uname -m)" = "$HA_ARCH" ] || need "this is $(uname -m), not $HA_ARCH"
  [ "$(uname -r)" = "$KERNEL_RELEASE" ] || need "kernel $(uname -r) is not the pinned $KERNEL_RELEASE (rock5b/pins.conf)"
  grep -q '^BOARD=rock-5b$' /etc/armbian-release 2>/dev/null || need "this is not the Armbian ROCK 5B image"
  [ -c "$HA_SERIAL_LOG" ] || need "no $HA_SERIAL_LOG: sudo could not be logged to the referee"
}

has_password() { [ "$(passwd -S "$1" 2>/dev/null | awk '{print $2}')" = P ]; }

step_base() {
  say "the owner's own login (ssh key only; sudo asks for the password)"
  [[ $OWNER =~ ^[a-z][a-z0-9_-]{0,30}$ ]] && [ "$OWNER" != root ] && [ "$OWNER" != "$HA_AGENT_USER" ] ||
    refuse "--owner must be your own user name (not root, not $HA_AGENT_USER)"
  [ -f "$OWNER_KEY" ] && grep -qE '^(ssh-ed25519|ssh-rsa|ecdsa-|sk-)' "$OWNER_KEY" ||
    refuse "--owner-key must be your ssh PUBLIC key file"
  id "$OWNER" >/dev/null 2>&1 || run useradd --create-home --user-group --shell /bin/bash "$OWNER"
  run usermod -aG sudo "$OWNER"
  local home; home=$(getent passwd "$OWNER" | cut -d: -f6) || home=
  home=${home:-/home/$OWNER}
  run install -d -m 700 -o "$OWNER" -g "$OWNER" "$home/.ssh"
  run install -m 600 -o "$OWNER" -g "$OWNER" "$OWNER_KEY" "$home/.ssh/authorized_keys"
  # Locking root and password logins before the owner can sudo would lock the owner out.
  has_password "$OWNER" || need "$OWNER has no password yet (sudo needs one): sudo passwd $OWNER, then run this again"
  say "ssh by key only, no root login; the agent cannot be logged into"
  run install -d -m 755 /etc/ssh/sshd_config.d "$ETC"
  put /etc/ssh/sshd_config.d/10-home-agent.conf 644 <<S
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitRootLogin no
AllowUsers $OWNER ha-referee
S
  run sshd -t
  run systemctl reload ssh
  run passwd -l root
  say "security updates by themselves; the kernel and bootloader only when you choose"
  run apt-get update -q
  run apt-get install -y --no-install-recommends unattended-upgrades
  put /etc/apt/apt.conf.d/20auto-upgrades 644 <<S
APT::Periodic::Update-Package-Lists "1";
APT::Periodic::Unattended-Upgrade "1";
S
  local p
  for p in $HOLD_PACKAGES; do
    if dpkg -s "$p" >/dev/null 2>&1; then run apt-mark hold "$p"; fi
  done
  say "no radios"
  run systemctl mask --now wpa_supplicant bluetooth || true
}

step_install() {
  say "walls, proxy, sudo log, referee door and Hermes (root/install-bare.sh)"
  local args=(--profile rock5b --site "$SITE" install)
  [ "$APPLY" = 0 ] || args=(--apply "${args[@]}")
  "$SRC/root/install.sh" "${args[@]}"
}

fetch() { # fetch URL SHA256 DEST : from the cache folder if it holds the file, otherwise the internet
  local url=$1 want=$2 dest=$3 tmp
  tmp=$(mktemp "$dest.XXXXXX")
  if [ -n "$CACHE" ] && [ -f "$CACHE/${url##*/}" ]; then cp "$CACHE/${url##*/}" "$tmp"
  else curl -fsSL --retry 3 -o "$tmp" "$url"; fi
  if [ "$(sha256sum "$tmp" | awk '{print $1}')" != "$want" ]; then
    rm -f -- "$tmp"; refuse "${url##*/} does not match its pinned hash"
  fi
  chmod 644 "$tmp"; mv "$tmp" "$dest"
}

step_npu() {
  [ "$NPU" = 1 ] || { say "NPU runtime skipped (add --with-npu)"; return 0; }
  say "NPU runtime libraries, hash-checked"
  [ "$(uname -m)" = aarch64 ] || need "the NPU libraries are for aarch64"
  run fetch "$RKNN_URL" "$RKNN_SHA256" /usr/lib/librknnrt.so
  run fetch "$RKLLM_URL" "$RKLLM_SHA256" /usr/lib/librkllmrt.so
  run ldconfig
  if [ -r /sys/kernel/debug/rknpu/version ]; then say "NPU driver: $(cat /sys/kernel/debug/rknpu/version)"
  else say "note: no NPU driver visible (/sys/kernel/debug/rknpu/version); it comes with the vendor kernel"; fi
}

build_llama() {
  local src=/var/tmp/home-agent-llama
  rm -rf -- "$src"; install -d -m 700 "$src"
  git init -q "$src"
  if [ -n "$CACHE" ] && [ -d "$CACHE/llama.cpp" ]; then
    git -c safe.directory='*' -C "$src" fetch -q --depth 1 "file://$CACHE/llama.cpp" "$LLAMA_COMMIT"
  else
    git -C "$src" fetch -q --depth 1 "$LLAMA_REPO" "$LLAMA_COMMIT"
  fi
  git -C "$src" checkout -q FETCH_HEAD
  [ "$(git -C "$src" rev-parse HEAD)" = "$LLAMA_COMMIT" ] || refuse "wrong llama.cpp commit"
  cmake -S "$src" -B "$src/build" -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DLLAMA_BUILD_UI=OFF \
    -DLLAMA_USE_PREBUILT_UI=OFF -DLLAMA_OPENSSL=OFF -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF >/dev/null
  # 4 jobs, not 8: the large C++ files need over 1 GB each and the board has 8 GB.
  cmake --build "$src/build" --target llama-server -j "${HA_BUILD_JOBS:-4}" >/dev/null
  install -m 755 "$src/build/bin/llama-server" "$EMBED_LIB/llama-server"
  echo "$LLAMA_COMMIT" > "$EMBED_LIB/commit"
  rm -rf -- "$src"
}

make_embed_key() { (umask 077; openssl rand -hex 32 > "$ETC/embed.key"); }

step_embedder() {
  [ -n "$MODEL" ] || { say "Diary embedder skipped (add --with-embedder FILE.gguf)"; return 0; }
  say "Diary embedder: same weights and same llama.cpp commit as MS-02"
  [ -f "$MODEL" ] && [ "$(sha256sum "$MODEL" | awk '{print $1}')" = "$EMBED_MODEL_SHA256" ] ||
    refuse "$MODEL is not the pinned weights file (copy MS-02's embedder weights: sha256 must equal EMBED_MODEL_SHA256 in pins.conf)"
  is_ipv4 "${HA_WG_ADDR:-}" && [ "${HA_WG_ADDR}" != 0.0.0.0 ] || refuse "HA_WG_ADDR (the board's address in the link) is not set in $SITE"
  is_ipv4 "${HA_GATE_IP:-}" || refuse "HA_GATE_IP is not set in $SITE"
  id ha-embed >/dev/null 2>&1 || need "no user ha-embed: run the install step first"
  run apt-get install -y --no-install-recommends build-essential cmake git
  run install -d -m 755 "$EMBED_LIB" "$ETC"
  run install -d -m 750 -o root -g ha-embed "$EMBED_VAR"
  if [ "$(cat "$EMBED_LIB/commit" 2>/dev/null)" = "$LLAMA_COMMIT" ] && [ -x "$EMBED_LIB/llama-server" ]; then
    say "llama-server already built"
  else run build_llama; fi
  run install -m 640 -o root -g ha-embed "$MODEL" "$EMBED_VAR/model.gguf"
  [ -e "$ETC/embed.key" ] || run make_embed_key
  put /etc/systemd/system/ha-embed.service 644 <<U
$(sed -e "s|@FLAGS@|$EMBED_FLAGS|" -e "s|@LISTEN@|$HA_WG_ADDR|g" -e "s|@PORT@|${HA_EMBED_PORT:-18082}|" \
    -e "s|@CLIENT@|$HA_GATE_IP|" -e "s|@CPUS@|${HA_EMBED_CPUS:-4 5 6 7}|" "$SRC/rock5b/ha-embed.service")
U
  run systemctl daemon-reload
  say "left OFF. Switch on only after rock5b/embed-parity.py says SAME:  sudo systemctl enable --now ha-embed"
}

case $STEP in
  check) step_check ;;
  base) step_base ;;
  install) step_install ;;
  npu) step_npu ;;
  embedder) step_embedder ;;
  all) step_check; step_base; step_install; step_npu; step_embedder ;;
esac
[ "$APPLY" = 1 ] || say "DRY run: nothing was changed. Add --apply."
