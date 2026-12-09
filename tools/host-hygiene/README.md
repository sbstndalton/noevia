# host-hygiene

Keeps private network details out of this public repository. One dependency-free Python script
(`scan.py`, Python 3 standard library only) runs in three places: the `pre-commit` hook, the
`pre-push` hook and CI. It only looks at lines a change **adds**, so removing a bad line is
always allowed.

## What it blocks

| rule id | blocks |
| --- | --- |
| `private-ipv4` | RFC1918 private IPv4 addresses |
| `cgnat-tailnet` | the carrier-grade NAT / tailnet IPv4 range (the 100.64 block, /10) |
| `link-local-ula` | IPv4 link-local, IPv6 link-local and IPv6 unique-local literals |
| `local-hostname` | names ending in `.local`, `.lan`, `.home`, `.internal`, `.home.arpa`, `.ts.net` |
| `home-path` | home directories of a real user (`/home/<name>/`, `/Users/<name>/`, `C:\Users\<name>\`) |
| `denylist` | any name in the **private denylist** (below) |
| `bad-allow-marker` | an allow marker with no reason, an unknown rule id, or one that tries to allow `denylist` |

Placeholder users (`<user>`, `$USER`, `runner`, `root`, `example` and similar) and documentation
or loopback addresses pass. Findings are **masked** in the output (`file:line: rule: ***.lan`),
because CI logs of a public repository are public. `--reveal` shows full matches but only
locally; it is refused when `CI` or `GITHUB_ACTIONS` is set.

## Install the hooks (once per clone)

    sh tools/host-hygiene/install-hook.sh

It is idempotent and extends an existing hook instead of replacing it. Do not use
`git commit --no-verify`: the pre-push hook and CI scan the same lines again.

## The private denylist

The specific machine names of the owner's own network live in a file **outside every repo**:
`~/.config/noevia/private-hosts.txt` (one name per line, `#` comments, matched case-insensitively
as whole words). Nothing in this repo contains those names, not even tests.
Lookup order: `--denylist-file`, `$HOST_DENYLIST_FILE`, the default path above, then the
`HOST_DENYLIST` environment variable (newline separated; CI fills it from the repository secret
of the same name). A local run without any denylist prints a warning and still applies the
generic rules. CI uses `--require-denylist` and fails closed when the secret is empty; pull
requests from forks cannot read secrets, so they run the generic rules only.
To rotate: edit the file on each machine and update the secret. The `denylist` rule can never be
allow-listed.

## Allowing a documented fixture

Prefer an inline marker on the same line, with a rule id and a reason (both required):

    ip = "192.168.1.10"  # host-hygiene: allow private-ipv4 -- fixture for the parser test

`allow-next-line` marks the line after it. HTML and block comments work too (`-->` or `*/`
closes the marker). A marker for one rule never allows another. For files that cannot carry
comments (json, lock files) add `path-glob rule-id reason` to `tools/host-hygiene/allowlist.txt`;
a line without a reason makes the scanner exit with an error. Every marker and allowlist line is
visible in the diff, so a reviewer decides each exception.

## Modes

    python3 tools/host-hygiene/scan.py --staged            # what the pre-commit hook runs
    python3 tools/host-hygiene/scan.py --push <remote>     # pre-push: reads ref lines on stdin
    python3 tools/host-hygiene/scan.py --diff A..B         # CI on a pull request or push
    python3 tools/host-hygiene/scan.py --tree              # every tracked text file
    python3 tools/host-hygiene/scan.py --history           # every line ever added, with first-seen commit

Exit codes: 0 clean, 1 findings, 2 configuration error. Run the tests with
`python3 tools/host-hygiene/test_scan.py`.
