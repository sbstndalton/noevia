#!/usr/bin/env bash
# Firewall on the Hermes host (MS02). apply/check/remove need root; print does not.
#   net-rules.sh [print|apply|check|remove]
# Rules: instances accept only the DaServer end of the point-to-point link, on the published ports; instances may
# open connections only to the model endpoint (and NOEVIA_HERMES_ALLOW); instances may not reach this host.
. "$(dirname "$0")/lib.sh"
CHAIN=NOEVIA-HERMES
INCHAIN=NOEVIA-HERMES-IN

endpoints() {
  local url=${NOEVIA_HERMES_MODEL_BASE_URL:?set NOEVIA_HERMES_MODEL_BASE_URL}
  [[ "$url" =~ ^http://([0-9.]+):([0-9]+)/v1$ ]] || die "model base URL must be http://IPv4:port/v1"
  echo "${BASH_REMATCH[1]}:${BASH_REMATCH[2]}"
  local e
  for e in ${NOEVIA_HERMES_ALLOW:-}; do
    [[ "$e" =~ ^[0-9.]+:[0-9]+$ ]] || die "NOEVIA_HERMES_ALLOW entry $e is not ip:port"
    echo "$e"
  done
}

forward_rules() {
  local list e ports="$PORT_BASE:$((PORT_BASE + MAX_SLOTS - 1))"
  list=$(endpoints) || exit 1
  echo "-m conntrack --ctstate RELATED,ESTABLISHED -j RETURN"
  echo "-s $PEER_IP -d $SUPERNET -i $LINK_IF -p tcp -m conntrack --ctorigdst $BIND_IP --ctorigdstport $ports -j RETURN"
  echo "-d $SUPERNET -j DROP"
  for e in $list; do
    echo "-s $SUPERNET -p tcp -m conntrack --ctorigdst ${e%:*} --ctorigdstport ${e#*:} -j RETURN"
  done
  echo "-s $SUPERNET -j DROP"
}
input_rules() {
  echo "-s $SUPERNET -m conntrack ! --ctstate RELATED,ESTABLISHED -j DROP"
}

restore_file() {
  local rules; rules=$(forward_rules) || exit 1
  echo '*filter'
  echo ":$CHAIN - [0:0]"
  echo ":$INCHAIN - [0:0]"
  sed "s/^/-A $CHAIN /" <<<"$rules"
  input_rules | sed "s/^/-A $INCHAIN /"
  echo COMMIT
}

case ${1:-print} in
  print)
    restore_file
    echo "# plus: -I DOCKER-USER 1 -j $CHAIN ; -I INPUT 1 -j $INCHAIN" ;;
  apply)
    file=$(restore_file) || exit 1
    iptables-restore --noflush <<<"$file"     # the two chains are replaced in one step
    iptables -C DOCKER-USER -j $CHAIN 2>/dev/null || iptables -I DOCKER-USER 1 -j $CHAIN
    iptables -C INPUT -j $INCHAIN 2>/dev/null || iptables -I INPUT 1 -j $INCHAIN
    echo applied ;;
  check)
    rules=$(forward_rules) || exit 1
    [ "$(iptables -S DOCKER-USER | sed -n 2p)" = "-A DOCKER-USER -j $CHAIN" ] || die "$CHAIN is not the first DOCKER-USER rule"
    iptables -C INPUT -j $INCHAIN || die "INPUT does not jump to $INCHAIN"
    while read -r r; do
      # shellcheck disable=SC2086
      iptables -C $CHAIN $r || die "missing rule: $r"
    done <<<"$rules"
    [ "$(iptables -S $CHAIN | grep -c '^-A')" = "$(wc -l <<<"$rules")" ] || die "$CHAIN has unexpected rules"
    while read -r r; do
      # shellcheck disable=SC2086
      iptables -C $INCHAIN $r || die "missing input rule"
    done <<<"$(input_rules)"
    echo "firewall ok" ;;
  remove)
    running_any=$(docker ps --format '{{.Label "com.docker.compose.project"}}' | grep -c "^$PROJECT_PREFIX-" || true)
    [ "$running_any" = 0 ] || die "stop the instances first (stage.sh rollback --apply)"
    iptables -D DOCKER-USER -j $CHAIN 2>/dev/null || true
    iptables -D INPUT -j $INCHAIN 2>/dev/null || true
    for c in $CHAIN $INCHAIN; do iptables -F $c 2>/dev/null || true; iptables -X $c 2>/dev/null || true; done
    echo removed ;;
  *) die "usage: net-rules.sh [print|apply|check|remove]" ;;
esac
