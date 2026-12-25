The makers' public keys, built into `cli-fetch`. A new one comes only by a reviewed pull request, never from a
download site alone.

| File | What | Checked against |
|---|---|---|
| `claude-code.asc` | Anthropic's release key, fingerprint `31DDDE24DDFAB679F42D7BD2BAA929FF1A7ECACE` | the fingerprint in Anthropic's install documentation |
| `fulcio-root.pem`, `fulcio-intermediate.pem` | sigstore's certificate authority | sigstore's published `trusted_root.json` (byte for byte) |
| `rekor.pem` | sigstore's public log, id `c0d23d6a…1801d` | the same file (byte for byte) |

Google signs nothing for agy, so there is no key for it.
