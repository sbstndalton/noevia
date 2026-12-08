#!/usr/bin/env bash
# Provision (or re-provision) one account's Hermes instance on the Hermes host. DRY unless --apply.
#   provision.sh [--apply] --bundle FILE
# FILE comes from `hermes-derive` on DaServer (NV_PROFILE / NV_API_KEY / NV_MCP_SCOPE). It is parsed, never
# sourced. Re-running keeps all user data and rewrites config and keys (use it for key rotation and after a
# restore); restart the instance afterwards. This host never sees the scope or upstream root secrets.
. "$(dirname "$0")/lib.sh"

APPLY=0 BUNDLE=
while [ $# -gt 0 ]; do
  case $1 in
    --apply) APPLY=1; shift ;;
    --bundle) BUNDLE=${2:?}; shift 2 ;;
    *) die "unknown argument $1" ;;
  esac
done
[ -f "$BUNDLE" ] || die "--bundle FILE is required"

field() { sed -n "s/^$1=//p" "$BUNDLE"; }
PROFILE=$(field NV_PROFILE) KEY=$(field NV_API_KEY) SCOPE=$(field NV_MCP_SCOPE)
is_profile "$PROFILE" || die "bundle: bad profile name"
[[ "$KEY" =~ ^[0-9a-f]{64}$ ]] || die "bundle: bad key shape"
[[ "$SCOPE" =~ ^nvs1\.[0-9a-f]{64}$ ]] || die "bundle: bad MCP scope shape"

MODEL=${NOEVIA_HERMES_MODEL:?set NOEVIA_HERMES_MODEL}
MODEL_URL=${NOEVIA_HERMES_MODEL_BASE_URL:?set NOEVIA_HERMES_MODEL_BASE_URL}
CTX=${NOEVIA_HERMES_CONTEXT_LENGTH:?set NOEVIA_HERMES_CONTEXT_LENGTH}
REASONING=${NOEVIA_HERMES_REASONING:-low}
DIARY_URL=${NOEVIA_HERMES_DIARY_MCP_URL:-}
[[ "$MODEL" =~ ^[A-Za-z0-9._:/-]+$ ]] || die "model name has unexpected characters"
[[ "$MODEL_URL" =~ ^http://[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+:[0-9]+/v1$ ]] || die "model base URL must be http://IPv4:port/v1"
[[ "$CTX" =~ ^[0-9]+$ ]] || die "context length must be a number"
[[ "$REASONING" =~ ^(low|high|xhigh)$ ]] || die "reasoning must be low, high or xhigh"
[ -z "$DIARY_URL" ] || [[ "$DIARY_URL" =~ ^http://[0-9.]+:[0-9]+/[A-Za-z0-9/_-]*$ ]] || die "bad Diary MCP URL"

SLOT=$(slot_of "$PROFILE")
if [ -z "$SLOT" ]; then
  for ((n = 0; n < MAX_SLOTS; n++)); do
    awk -v n="$n" '$2==n {f=1} END {exit !f}' "$ROOT/registry.tsv" 2>/dev/null || { SLOT=$n; break; }
  done
fi
[ -n "$SLOT" ] || die "no free slot"
PORT=$((PORT_BASE + SLOT))
DIR=$ROOT/instances/$PROFILE

say "profile  $PROFILE"
say "listen   $BIND_IP:$PORT (peer $PEER_IP only, see net-rules.sh)"
say "subnet   10.251.$SLOT.0/28"
say "data     $DIR"
if [ "$APPLY" != 1 ]; then say "DRY: nothing written. Re-run with --apply."; exit 0; fi

mkdir -p "$ROOT"; chmod 700 "$ROOT"
exec 9>"$ROOT/.lock"; flock -n 9 || die "another provision is running"
running "$PROFILE" && say "note: the instance is running; restart it to pick up the new files"

PHOME=$DIR/home/profiles/$PROFILE
# policy/ holds everything that sets the rules; the container mounts it read-only over the homes.
DPOL=$DIR/policy/default PPOL=$DIR/policy/profile
mkdir -p "$DPOL/plugins" "$DPOL/hooks" "$PPOL/plugins" "$PPOL/hooks" "$DIR/home/skills" "$PHOME/skills" "$DIR/workspace"
# The mount points inside the writable homes. Emptied, so no earlier copy of a key stays in them.
for h in "$DIR/home" "$PHOME"; do
  mkdir -p "$h/plugins" "$h/hooks"
  for f in config.yaml gateway.json .env SOUL.md; do : > "$h/$f"; done
done

render() { # render <template> <destination>
  local text; text=$(cat "$HERE/templates/$1")
  text=${text//@MODEL_BASE_URL@/$MODEL_URL}
  text=${text//@MODEL@/$MODEL}
  text=${text//@CONTEXT_LENGTH@/$CTX}
  text=${text//@REASONING@/$REASONING}
  text=${text//@DIARY_MCP_URL@/$DIARY_URL}
  printf '%s\n' "$text" > "$2.new" && mv "$2.new" "$2"
}
render config.default.yaml "$DPOL/config.yaml"
render config.profile.yaml "$PPOL/config.yaml"
if [ -n "$DIARY_URL" ]; then
  render mcp-diary.yaml "$PPOL/mcp.part"; cat "$PPOL/mcp.part" >> "$PPOL/config.yaml"; rm "$PPOL/mcp.part"
fi
render SOUL.md "$DPOL/SOUL.md"
render SOUL.md "$PPOL/SOUL.md"
# Hermes also reads gateway.json from a home; an empty one that cannot be written leaves no room for another.
echo '{}' > "$DPOL/gateway.json"
echo '{}' > "$PPOL/gateway.json"
for dest in "$DPOL/plugins" "$PPOL/plugins"; do
  rm -rf "$dest/noevia-workspace"; mkdir -p "$dest/noevia-workspace"
  cp "$HERE/plugins/noevia-workspace/"{__init__.py,plugin.yaml} "$dest/noevia-workspace/"
done

# The default profile's key: random, local, never sent anywhere. Kept across re-provisioning.
DEFAULT_KEY=$(sed -n 's/^API_SERVER_KEY=//p' "$DPOL/.env" 2>/dev/null || true)
[ -n "$DEFAULT_KEY" ] || DEFAULT_KEY=$(openssl rand -hex 32)
printf 'API_SERVER_KEY=%s\n' "$DEFAULT_KEY" > "$DPOL/.env"
printf 'API_SERVER_KEY=%s\nNOEVIA_MCP_SCOPE=%s\n' "$KEY" "$SCOPE" > "$PPOL/.env"

cat > "$DIR/instance.vars" <<VARS
NV_PROFILE=$PROFILE
NV_DIR=$DIR
NV_IMAGE=$HERMES_IMAGE
NV_UID=$(id -u)
NV_GID=$(id -g)
NV_BIND_IP=$BIND_IP
NV_PORT=$PORT
NV_SUBNET=10.251.$SLOT.0/28
NV_PYTHON_DIR=$PYTHON_DIR
NV_VENV_VOLUME=$VENV_VOLUME
NV_RG_VOLUME=$RG_VOLUME
VARS

[ -n "$(slot_of "$PROFILE")" ] || echo "$PROFILE $SLOT" >> "$ROOT/registry.tsv"
# What the gateway on DaServer needs: profile -> address. No secrets.
awk -v ip="$BIND_IP" -v base="$PORT_BASE" '{printf "%s %s:%d\n", $1, ip, base+$2}' "$ROOT/registry.tsv" > "$ROOT/upstreams.tsv"
say "provisioned. Delete the bundle now: shred -u '$BUNDLE'"
