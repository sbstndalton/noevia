#!/usr/bin/env bash
# pull-outbox: run on the AGENT host (systemd user timer, every 2 minutes). Moves the build host's watchdog outbox
# into the Overseer inbox. The build host cannot connect out to this host (egress filter), so this host pulls.
#   BUILDHOST_SSH   ssh command to reach the build host (default: ssh -p 2222 -o BatchMode=yes -o ConnectTimeout=10 <target>)
#   BUILDHOST       user@host of the build host (required, kept out of the repo)
#   OUTBOX          path of inbox-outbox.txt on the build host (relative to $HOME there; default buildhost-logs/inbox-outbox.txt)
#   INBOX           inbox file here (default: ~/noevia-work/agents/inbox.md)
# The outbox is renamed on the build host before it is read, so each line is delivered once.
set -uo pipefail
: "${BUILDHOST:?set BUILDHOST=user@host}"
OUTBOX=${OUTBOX:-buildhost-logs/inbox-outbox.txt}
INBOX=${INBOX:-$HOME/noevia-work/agents/inbox.md}
read -r -a SSHC <<<"${BUILDHOST_SSH:-ssh -p 2222 -o BatchMode=yes -o ConnectTimeout=10}"
lines=$(timeout 40 "${SSHC[@]}" "$BUILDHOST" \
  "cd \"\$(dirname $OUTBOX)\" 2>/dev/null && f=\$(basename $OUTBOX) && [ -s \"\$f\" ] && mv \"\$f\" \"\$f.sent\" && cat \"\$f.sent\" && rm -f \"\$f.sent\"" </dev/null) || exit 0
[ -n "$lines" ] || exit 0
printf '%s\n' "$lines" >> "$INBOX"
