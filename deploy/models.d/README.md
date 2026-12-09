# models.d: reviewed models.ini sections

The live router file (`models.ini`, not in git) is changed only by applying a section file from here, so every
setting that reaches production is a reviewed commit on the default branch.

- `Qwen3.8-Flash-Next-GSQ-RCO-IQ3_XXS.524k.ini`: ctx 524288 = YaRN 2x over the native 262144
  (`rope-scaling = yarn`, `rope-scale = 2`, `yarn-orig-ctx = 262144`: the fork's `common/arg.cpp` names, env
  `LLAMA_ARG_ROPE_SCALING_TYPE` / `LLAMA_ARG_ROPE_SCALE` / `LLAMA_ARG_YARN_ORIG_CTX`), KV f16, and
  `moe-cache-mib = 3500` (was 10600) split 3200,300 over the two cards (card 1 runs fuller than card 0 and
  must also hold the draft's 1 GiB KV at 524k; the first 524k run missed it by about 900 MiB). The MTP draft is
  not pinned to a device: pinning it to card 0 (`spec-draft-device = SYCL0`) failed on 2026-12-09 because its
  2305 MiB of weights did not fit there, while with the default split they loaded fine.
  The feasibility note's total is ~21.6 GiB with the 12 GiB KV already in it, but it is a total, not a per-card figure.
- `Qwen3.8-Flash-Next-GSQ-RCO-IQ3_XXS.256k.ini`: the native context (262144, no YaRN keys), KV f16, `moe-cache-mib = 7600` split 4400,3200, draft not pinned; for comparison with the 524k section.
- `Qwen3.8-Flash-Next-GSQ-RCO-IQ3_XXS.131k.ini`: the rollback, the section as it was (ctx 131072).

```
python3 deploy/tools/models-ini-apply.py --ini <live models.ini> --section deploy/models.d/<file> --check   # diff, writes nothing
python3 deploy/tools/models-ini-apply.py --ini <live models.ini> --section deploy/models.d/<file> --apply   # backup, then replace
```

Rollback: the same command with the `.131k.ini` file. `--apply` replaces only the named section and is
idempotent. Loading the model is a separate step (router unload/load, a claimed GPU slot): this tool never
touches the engine.

## Default model

`default-roles.flash-next.json` holds the roles Flash-Next can serve (fast, smart, code, creative). It has no
`vision`: the section has no `mmproj`, so image chats keep whatever vision model is set now.
`PUT /api/admin/default-roles` REPLACES the whole object (a role left out is cleared), so the new body is the
saved current one with those four roles overlaid. As an administrator:

```
curl -s -b <session> .../api/admin/default-roles > default-roles.$(date -u +%Y%m%d).saved.json   # keep it beside the models.ini backup
jq -s '.[0] * .[1]' default-roles.<date>.saved.json deploy/models.d/default-roles.flash-next.json > new.json   # vision etc. stay
curl -s -b <session> -X PUT -H 'content-type: application/json' --data @new.json .../api/admin/default-roles
```

Rollback: `PUT` the saved body back. `DELETE` only if the saved GET was empty or 404 (DELETE wipes whatever
server-wide defaults exist). An account's own roles (`GET /api/auto-roles`) always win over this default, so
check an account before expecting a change; nothing here edits an account. The model name is config, not code:
the test checks it equals the section header.
