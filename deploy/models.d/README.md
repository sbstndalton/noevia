# models.d: reviewed models.ini sections

The live router file (`models.ini`, not in git) is changed only by applying a section file from here, so every
setting that reaches production is a reviewed commit on the default branch.

- `Qwen3.8-Flash-Next-GSQ-RCO-IQ3_XXS.524k.ini`: ctx 524288 = YaRN 2x over the native 262144
  (`rope-scaling = yarn`, `rope-scale = 2`, `yarn-orig-ctx = 262144`: the fork's `common/arg.cpp` names, env
  `LLAMA_ARG_ROPE_SCALING_TYPE` / `LLAMA_ARG_ROPE_SCALE` / `LLAMA_ARG_YARN_ORIG_CTX`), KV f16, and
  `moe-cache-mib = 5000` (was 10600) so the 12 GiB of KV at 524k fits both cards (feasibility note: ~21.6 GiB
  with the 12 GiB KV already in it, so about 26.6 GiB with the 5 GiB cache, of ~30 GiB usable on two 16 GiB cards; the per-card split 3200,1800 sums to the total).
- `Qwen3.8-Flash-Next-GSQ-RCO-IQ3_XXS.131k.ini`: the rollback, the section as it was (ctx 131072).

```
python3 deploy/tools/models-ini-apply.py --ini <live models.ini> --section deploy/models.d/<file> --check   # diff, writes nothing
python3 deploy/tools/models-ini-apply.py --ini <live models.ini> --section deploy/models.d/<file> --apply   # backup, then replace
```

Rollback: the same command with the `.131k.ini` file. `--apply` replaces only the named section and is
idempotent. Loading the model is a separate step (router unload/load, a claimed GPU slot): this tool never
touches the engine.

## Default model

`default-roles.flash-next.json` is the body for the administrators' server-wide default chat roles
(`PUT /api/admin/default-roles`; every role points at the section above, so a chat with no model of its own
picks Flash-Next). Rollback: `DELETE /api/admin/default-roles` (an account's own roles always win, nothing is
written into an account). The model name is config, not code: the test checks it equals the section header.
