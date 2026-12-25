# cli-fetch: looks for newer versions of the CLIs

Step 1 of the runner's updater. Once an hour `cli-fetch` reads what Anthropic, OpenAI and Google say about the newest
version of Claude Code, Codex and agy, checks the makers' signatures, and writes one small file. With
`NOEVIA_FEATURE_CLI_UPDATE_LOOK=1` each row of `GET /api/cli-providers` then has a `program`
(`rs/bins/noevia-server/src/cli_program.rs`). It downloads no program, unpacks nothing, runs nothing and installs
nothing: the programs come with the runner's image, as before (`deploy/cli-runner/README.md`).

| Program | What is read | What is believed |
|---|---|---|
| Claude Code | `latest`, then that version's `manifest.json` and its PGP signature | only a manifest signed by Anthropic's release key, with the same version inside. `latest` alone counts for nothing |
| Codex | the redirect of GitHub's latest release, then that release's sigstore file | only a file signed by `rust-release.yml` of `openai/codex` (repository 965415649) for that tag |
| agy | Google's updater file | version and checksum as given. **Google signs nothing**, so it is marked `signed: false` |

- A look that fails keeps the time of the last good one. After six hours without a good look the page says so.
- The first time each version was seen is kept, with its checksum. A known version whose checksum changes is refused.
- The makers' keys are built in: `rs/bins/cli-fetch/keys/README.md`.

## What it can reach

`compose.cli-fetch.yaml` gives it one internal network with nothing on it but its own copy of the egress proxy, and that
proxy lets it reach exactly four hosts: `downloads.claude.ai`, `github.com`, `release-assets.githubusercontent.com` and
Google's updater for agy. It has no homes, no sign-ins, no keys, no socket of the runner, no capabilities, a read-only
system and one folder of its own. web reads that folder and cannot write it.
`deploy/tests/test_cli_fetch_overlay.py` checks the compose file for all of this. `github.com` is a shared host: a
taken-over worker could talk to any page there, but it holds nothing worth sending.

## Switching it on

`CLI_FETCH_EGRESS_TOKEN` is this worker's own token for its own proxy: `openssl rand -hex 32`.

    docker compose -f compose.yaml -f compose.cli-runner.yaml -f compose.cli-fetch.yaml --profile cli-fetch run --rm cli-fetch --once
    docker compose … --profile cli-fetch up -d cli-fetch-egress cli-fetch

then `NOEVIA_FEATURE_CLI_UPDATE_LOOK=1` for web (it needs `NOEVIA_FEATURE_CLI_SIGN_IN=1`). Off again: remove the switch;
stop and remove the two containers. Nothing else knows about them.
