# Noevia self-knowledge pack

The local model has to understand its own harness (the chat loop, tools and their schemas, roles and routing,
brain and memory, agents, the gateway, release switches, safety rules) and Noevia's architecture. This tool
**generates** that knowledge from the repo so it never goes stale.

```
python3 tools/self-knowledge/gen.py            # (re)write docs/self-knowledge/   (make self-knowledge)
python3 tools/self-knowledge/gen.py --check    # exit 1 when the committed pack is stale (make self-knowledge-check)
python3 tools/self-knowledge/eval.py --retrieval        # 20 synthetic questions, no model needed
python3 -m unittest discover -s tools/self-knowledge -p 'test_*.py'
```

**Run it on every PB** (regenerate, commit the diff, or let the check fail the release). It is deterministic: same
repo, same bytes. Needs python3 and node (it reads the tool catalogue from `core/server`, so the pack lists the
tools the code really offers).

## What it reads

- the tool catalogue (`dump-tools.cjs`: core tools, in-app MCP tools with schemas and read/write, storage tools, the curated toolbox manifest, the Drive list);
- `rs/contracts/features/catalog.json`, `deploy/release-kit/{web-switches,held-switches}.txt` and the `kit_switch_requires` table in `lib.sh`;
- every crate's and binary's leading doc comment, `services/*/README.md`, the compose files' service names;
- selected module docs (service tokens, the gateway and gate, Hermes gateway, role engine, chat prepare, graph writer, memory settings ...);
- selected docs (`PRODUCT.md`, `AGENTS.md`, `SECURITY.md`, the `docs/spec-*` files);
- hand-written notes in `notes/` for what no file states in one place (the loop, tool use, safety). `notes/always-on.md` is the always-on rule list.

## What it writes (`docs/self-knowledge/`)

| file | use |
|---|---|
| `INDEX.md` | the short always-on index for the system prompt (topics + the rules that always hold; max 3000 chars) |
| `skills/noevia-self-<topic>[-n].md` | one instruction skill per topic (frontmatter name/description/version, each under 32 KiB): the model loads one with `read_project_file`, or a project enables them as skills |
| `chunks.jsonl` | the same text in retrievable chunks (`id, topic, title, source, text`) for a brain / retrieval source |
| `MANIFEST.json` | the sha256 of every source, counts, dropped-line count |

## What must never be in it

- **No secrets.** Every line is scanned; a secret-shaped string stops the run (exit 1, `source:line`, never the value). Hashes are shortened.
- **Public pack = public-safe.** Lines that name private addresses, e-mail addresses, personal paths or the operator's plan paths are dropped, and so is any line with an operator-private word: the owner of this checkout's remote, `SELF_KNOWLEDGE_PRIVATE_TERMS` (comma list) and `deploy/private/self-knowledge-private-terms.txt` (one word per line; `deploy/private/` is git-ignored: put host names and personal names there, never in a public file). Dropped lines are counted in `MANIFEST.json`. Unit tests re-scan the output. The committed pack is generated on the operator host (where that file exists); the staleness check there is `SELF_KNOWLEDGE_CHECK=1 make self-knowledge-check`.
- **Home-network layout and operator plans are local-only.** They go into a separate pack that must live outside the repo:

```
python3 tools/self-knowledge/gen.py --local-out ~/self-knowledge-local --plans <plans dir> --network-note <file>
```

`--local-out` inside the repo is refused; the output carries a `.local-only` marker. Load the local pack beside the public one on the machine only; it is never committed or published.

## Wiring (L6)

1. Put `INDEX.md` in the system prompt of the main role (mind-loop and Hermes).
2. Register `chunks.jsonl` (or `skills/`) as a retrievable brain/skill source; retrieval top-5 is enough (`eval.py --retrieval` measures it).
3. Re-run the generator in every PB and reload.

## Eval

`eval/questions.json` holds 20 synthetic "how does Noevia ..." questions with must-contain groups. `eval.py --retrieval`
needs no model. `--model-url` asks any OpenAI-compatible endpoint (use the Noevia gateway) with `--mode before` (no pack)
and `--mode after` (index + top-5 chunks); the token is read from a 0600 `--token-file`, never from argv.
