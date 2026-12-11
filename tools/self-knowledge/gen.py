#!/usr/bin/env python3
"""Noevia self-knowledge pack generator.

Builds the pack the local model retrieves to understand its own harness and Noevia's architecture,
FROM the repo (and, for the local-only extras, the operator's plans). Deterministic: the same repo
state gives byte-identical output (no clock, no commit id; MANIFEST.json carries each source's
sha256 instead), so `--check` fails exactly when the pack is stale, and a PB regenerates it with
`python3 tools/self-knowledge/gen.py` (or `make self-knowledge`).

Output (default docs/self-knowledge/, public-safe):
  INDEX.md            short always-on index for the system prompt (<= 3000 chars)
  skills/*.md         one instruction-skill file per topic (frontmatter name/description/version,
                      each < 32 KiB, so the project skill loader accepts them)
  chunks.jsonl        the same text cut into retrievable chunks (id, topic, title, source, text)
  MANIFEST.json       sources + sha256, counts, generator version
Local-only pack (--local-out DIR, never inside the repo): the same plus operator plans
(--plans DIR) and home-network notes (--network-note FILE). Those are never written to the repo.

Safety: every chunk is scanned. A secret-shaped string stops the run (exit 1, source:line, never the
value). Lines naming private addresses, personal paths/names, deployment hosts or the operator's plan
paths are dropped from the PUBLIC pack (counted in MANIFEST.json as dropped_lines).
"""
import argparse, hashlib, json, os, re, subprocess, sys
from pathlib import Path

VERSION = 1
SKILL_MAX = 30000  # frontmatter + body stay under the loader's 32 KiB cap
INDEX_MAX = 3000
CHUNK_MAX = 3500

PRIVATE = [
    re.compile(r'\b(?:10\.\d{1,3}|192\.168|172\.(?:1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}\b'),
    re.compile(r'[\w.+-]+@[\w-]+\.[\w.-]+'),
    re.compile(r'/Users/|/home/\w|~/noevia-work|noevia-work/'),
    re.compile(r'\.local\b', re.I),
]


def private_terms(root):
    """Operator-specific words that must not reach the public pack (host names, personal names): the owner
    of this checkout's remote, SELF_KNOWLEDGE_PRIVATE_TERMS (comma list) and deploy/private/self-knowledge-private-terms.txt
    (one word per line; deploy/private/ is git-ignored). None of them is written into this public file."""
    terms = set()
    try:
        url = subprocess.run(['git', '-C', str(root), 'remote', 'get-url', 'origin'], capture_output=True, text=True).stdout
        m = re.search(r'[:/]([^/:]+)/[^/]+?(?:\.git)?\s*$', url.strip())
        if m:
            terms.add(m.group(1))
    except OSError:
        pass
    terms.update(t.strip() for t in os.environ.get('SELF_KNOWLEDGE_PRIVATE_TERMS', '').split(',') if t.strip())
    f = Path(root) / 'deploy/private/self-knowledge-private-terms.txt'
    if f.exists():
        terms.update(l.strip() for l in f.read_text().split('\n') if l.strip() and not l.startswith('#'))
    return sorted(terms)
SECRET = [
    re.compile(r'(?i)(?:api[_-]?key|token|secret|passw(?:or)?d|bearer)["\']?\s*[:=]\s*["\']?[A-Za-z0-9_\-/+=.]{20,}'),
    re.compile(r'\bsk-[A-Za-z0-9_-]{20,}'), re.compile(r'\bgh[pousr]_[A-Za-z0-9]{20,}'),
    re.compile(r'\bxox[abp]-[A-Za-z0-9-]{10,}'), re.compile(r'-----BEGIN [A-Z ]*PRIVATE KEY'),
    re.compile(r'\bAKIA[0-9A-Z]{16}\b'), re.compile(r'\bnvs_[A-Za-z0-9]{16,}'),
    re.compile(r'\beyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}\.'),
]
HEXRUN = re.compile(r'\b[0-9a-f]{40,}\b')

TOPICS = {
    'harness': 'How a chat turn runs: the loop, tool rounds, approvals, skills, limits',
    'tools': 'Every tool the model can call: names, arguments, read or write, when to use each',
    'roles-routing': 'Model roles, routing modes, the system-routing model, decisions',
    'brain-memory': 'Brain and memory: pages, memory settings, Diary rules, what may leave the box',
    'agents': 'Agents, Hermes, Code tasks and the executors',
    'gateway': 'The inference gate, the /v1 gateway, service tokens and their scopes',
    'architecture': 'Services, crates and how data flows between them',
    'release-switches': 'Feature flags, kit switches, dependencies and holds',
    'safety': 'Safety, privacy and release rules the model must always follow',
}
DOCS = [  # (topic, path relative to the repo): markdown, cut by heading
    ('safety', 'AGENTS.md'), ('safety', 'SECURITY.md'), ('architecture', 'PRODUCT.md'),
    ('architecture', 'docs/spec-service-boundaries.md'), ('architecture', 'docs/agent-brief.md'),
    ('architecture', 'docs/spec-backend-portability.md'), ('architecture', 'docs/deployment.md'),
    ('harness', 'docs/spec-instruction-skills.md'), ('harness', 'docs/spec-task-packet.md'),
    ('harness', 'docs/spec-context-projection.md'), ('harness', 'docs/spec-reasoning-effort.md'),
    ('harness', 'docs/spec-tool-routing-research.md'), ('harness', 'docs/spec-deep-research.md'),
    ('roles-routing', 'docs/spec-model-guidance.md'), ('roles-routing', 'docs/spec-direct-llamacpp.md'),
    ('brain-memory', 'docs/spec-chat-brain.md'), ('brain-memory', 'docs/diary.md'),
    ('brain-memory', 'docs/spec-managed-diary.md'), ('brain-memory', 'docs/egress-grant-contract.md'),
    ('agents', 'docs/spec-agent-execution.md'), ('gateway', 'docs/n8n.md'),
]
PLANS = [  # operator plans: local-only pack
    ('gateway', 'noevia-gateway.md'), ('gateway', 'noevia-gateway-canary.md'),
    ('brain-memory', 'noevia-brain-architecture-2026-12-09.md'),
    ('tools', 'noevia-time-tools.md'), ('roles-routing', 'specialised-models-design.md'),
]
KEY_MODULES = [  # (topic, path): the module's own leading //! documentation, cut to MODULE_MAX chars
    ('gateway', 'rs/crates/server-account/src/service_tokens.rs'), ('gateway', 'rs/crates/server-auth/src/service.rs'),
    ('gateway', 'rs/bins/noevia-server/src/gateway.rs'), ('gateway', 'rs/bins/noevia-inference-gate/src/main.rs'),
    ('gateway', 'rs/bins/noevia-inference-gate/src/gate.rs'), ('gateway', 'rs/crates/provider-egress/src/lib.rs'),
    ('gateway', 'rs/crates/egress-issuer/src/lib.rs'), ('gateway', 'rs/crates/chat-egress/src/lib.rs'),
    ('agents', 'rs/crates/hermes-gateway/src/lib.rs'), ('agents', 'rs/crates/code-harness/src/lib.rs'),
    ('agents', 'rs/crates/code-acp/src/lib.rs'), ('agents', 'rs/crates/code-pipeline/src/lib.rs'),
    ('agents', 'rs/bins/noevia-server/src/code_routes.rs'), ('agents', 'rs/bins/noevia-server/src/chat_native.rs'),
    ('roles-routing', 'rs/crates/role-engine/src/lib.rs'), ('roles-routing', 'rs/bins/noevia-model-manager/src/sections/role.rs'),
    ('roles-routing', 'rs/crates/chat-prepare/src/lib.rs'), ('roles-routing', 'rs/crates/chat-prepare/src/system_one.rs'),
    ('roles-routing', 'rs/crates/model-router/src/lib.rs'), ('roles-routing', 'rs/crates/model-decider/src/lib.rs'),
    ('roles-routing', 'rs/crates/autorouter/src/lib.rs'), ('roles-routing', 'rs/bins/noevia-server/src/model_decider.rs'),
    ('brain-memory', 'rs/crates/chat-graph-writer/src/lib.rs'), ('brain-memory', 'rs/crates/chat-graph-writer/src/scope.rs'),
    ('brain-memory', 'rs/crates/server-account/src/memory_settings.rs'), ('brain-memory', 'rs/crates/chat-graph-pages/src/lib.rs'),
    ('harness', 'rs/crates/chat-turn/src/lib.rs'), ('harness', 'rs/crates/chat-upstream/src/lib.rs'),
    ('harness', 'rs/crates/context-fit/src/lib.rs'), ('harness', 'rs/crates/mcp-client/src/lib.rs'),
    ('release-switches', 'rs/bins/web-supervisor/src/main.rs'),
]
MODULE_MAX = 2800
_NOTES = {}


class Pack:
    def __init__(self, public, terms=()):
        self.public = public
        self.terms = [re.compile(r'(?<![A-Za-z0-9])' + re.escape(t) + r'(?![A-Za-z0-9])', re.I) for t in terms]
        self.chunks = []
        self.sources = {}
        self.dropped = 0
        self.failures = []

    def clean(self, text, src):
        out = []
        for i, line in enumerate(text.split('\n'), 1):
            if any(rx.search(line) for rx in SECRET):
                self.failures.append(f'{src}:{i}')
                continue
            if HEXRUN.search(line):
                line = HEXRUN.sub('<hash>', line)
            if self.public and any(rx.search(line) for rx in PRIVATE + self.terms):
                self.dropped += 1
                continue
            out.append(line)
        return '\n'.join(out)

    def add(self, topic, title, src, text):
        text = self.clean(text, src).strip()
        if not text:
            return
        parts, cur, n = [], [], 0
        for p in re.split(r'\n\s*\n', text):
            while len(p) > CHUNK_MAX:
                if cur:
                    parts.append('\n\n'.join(cur)); cur, n = [], 0
                cut = p.rfind('\n', 0, CHUNK_MAX)
                cut = cut if cut > CHUNK_MAX // 2 else CHUNK_MAX
                parts.append(p[:cut]); p = p[cut:].lstrip('\n')
            if n + len(p) > CHUNK_MAX and cur:
                parts.append('\n\n'.join(cur)); cur, n = [], 0
            cur.append(p); n += len(p) + 2
        if cur:
            parts.append('\n\n'.join(cur))
        for k, part in enumerate(parts):
            suffix = f' ({k + 1}/{len(parts)})' if len(parts) > 1 else ''
            self.chunks.append({'topic': topic, 'title': title + suffix, 'source': src, 'text': part.strip()})

    def read(self, root, rel):
        data = (root / rel).read_bytes()
        self.sources[rel] = hashlib.sha256(data).hexdigest()
        return data.decode('utf-8', 'replace')


def md_sections(text, doc_title):
    """Cut markdown by headings of level 1-3; the heading trail is the title."""
    trail = [doc_title]
    body, out = [], []
    cur = doc_title
    fence = False
    for line in text.split('\n'):
        if line.startswith('```'):
            fence = not fence
        m = None if fence else re.match(r'^(#{1,3})\s+(.*\S)\s*$', line)
        if m:
            if ''.join(body).strip():
                out.append((cur, '\n'.join(body)))
            body = []
            lvl = len(m.group(1))
            trail = trail[:lvl - 1] + [m.group(2)] if lvl > 1 else [m.group(2)]
            cur = ' > '.join(dict.fromkeys(trail))
        body.append(line)
    if ''.join(body).strip():
        out.append((cur, '\n'.join(body)))
    return out


def table(rows, head):
    lines = ['| ' + ' | '.join(head) + ' |', '|' + '|'.join(['---'] * len(head)) + '|']
    for r in rows:
        lines.append('| ' + ' | '.join(str(c).replace('|', '\\|').replace('\n', ' ') for c in r) + ' |')
    return '\n'.join(lines)


def schema_args(schema):
    props = (schema or {}).get('properties') or {}
    req = set((schema or {}).get('required') or [])
    if not props:
        return 'no arguments'
    bits = []
    for k, v in props.items():
        t = v.get('type', 'any') if isinstance(v, dict) else 'any'
        d = (v.get('description') or '') if isinstance(v, dict) else ''
        bits.append(f'`{k}` ({t}{", required" if k in req else ""}){": " + d if d else ""}')
    return '; '.join(bits)


def gen_tools(pack, dump):
    lim = dump['limits']
    pack.add('tools', 'Tool limits', 'core/server/toolboxes.cjs',
             f"A chat is offered a bounded set of tools. Default cap {lim['TOOL_CAP_DEFAULT']} tools and "
             f"{lim['TOOL_TOKEN_BUDGET_DEFAULT']} tokens of tool definitions; small models get {lim['TOOL_CAP_SMALL']} tools and "
             f"{lim['TOOL_TOKEN_BUDGET_SMALL']} tokens. A toolbox is all-or-nothing: if it does not fit it is not offered. "
             "Tool definitions are re-sent on every turn, so they are kept terse. A tool result is cut to a fixed size before it "
             "returns to the model as a `tool` message keyed by its tool call id.")
    rows = [(t['name'], schema_args(t['schema']), t['description']) for t in dump['core']]
    pack.add('tools', 'Built-in core tools', 'core/server/toolboxes.cjs',
             'Always available in a chat (the core box).\n\n' + table(rows, ['tool', 'arguments', 'what it does']))
    for label, key in (("In-app tools (Diary and project files, over noevia's own MCP server)", 'internal'),
                       ('In-app storage file tools', 'storage')):
        rows = [(t['name'], 'WRITE (approval card)' if t['write'] else 'read', schema_args(t['schema']), t['description'])
                for t in dump[key]]
        pack.add('tools', label, 'core/server/mcp-internal-tools.cjs',
                 'A tool not listed as a read is a write: default-deny. Every write stops at the approval card.\n\n'
                 + table(rows, ['tool', 'kind', 'arguments', 'what it does']))
    rows = [(b['id'], b['server'], b['description'], ', '.join(f'{t}{"" if t in b["reads"] else " (write)"}' for t in b['tools']))
            for b in dump['boxes']]
    pack.add('tools', 'Curated toolboxes (what each box offers)', 'core/server/mcp-toolbox-manifest.cjs',
             "Toolboxes are hand-picked working sets, opt-in per project. Tools not listed in any box are never offered. "
             "Which box a chat can use is the user's choice in the + menu; a skill never enables one.\n\n"
             + table(rows, ['box', 'server', 'purpose', 'tools']))
    pack.add('tools', 'Google Drive tools', 'core/server/gdrive-tools-list.v1.json',
             table([(t['name'], t['label'], 'WRITE' if t['write'] else 'read') for t in dump['drive']], ['tool', 'label', 'kind']))


def gen_features(pack, root):
    cat = json.loads(pack.read(root, 'rs/contracts/features/catalog.json'))
    items = cat['features'] if isinstance(cat, dict) else cat
    rows = [(f['id'], f['env'], 'on' if f['default'] else 'off', 'restart' if f['restart'] else 'live',
             f.get('availability', 'none'), (f.get('description') or '')[:160]) for f in items]
    pack.add('release-switches', 'Feature flags (catalog)', 'rs/contracts/features/catalog.json',
             'Catalog flags are read at `/api/features`. An administrator flips a live flag with PUT /api/admin/features/<id>; '
             'a restart flag takes effect at the next web restart. The env var only sets the default.\n\n'
             + table(rows, ['flag', 'env', 'default', 'flip', 'needs', 'what it does']))
    rows = []
    for line in pack.read(root, 'deploy/release-kit/web-switches.txt').split('\n'):
        p = line.split()
        if p and not line.startswith('#') and len(p) >= 3:
            rows.append((p[0], p[1], p[2]))
    held = [l.strip() for l in pack.read(root, 'deploy/release-kit/held-switches.txt').split('\n') if l.strip() and not l.startswith('#')]
    lib = pack.read(root, 'deploy/release-kit/lib.sh')
    m = re.search(r'kit_switch_requires\(\) \{(.*?)\n\}', lib, re.S)
    deps = re.findall(r'"([A-Z0-9_]+ [A-Z0-9_]+(?: [^"]+)?)"', m.group(1)) if m else []
    pack.add('release-switches', 'Web switches the release kit may set', 'deploy/release-kit/web-switches.txt',
             'Each row: key, the pattern its value must match, and which side reads it (front, core, both, supervisor). '
             'A key not in this table is refused by switch.sh. A flip is a web recreate. Never print a value.\n\n'
             + table(rows, ['key', 'value pattern', 'read by']))
    pack.add('release-switches', 'Switch dependencies and holds', 'deploy/release-kit/lib.sh',
             'The kit refuses a flip that would leave a dependency unmet (`<dependent> <required> [value]`; `*` means any non-blank value):\n\n'
             + '\n'.join('- ' + d for d in deps)
             + '\n\nHeld (must not be in the live env until approved): ' + (', '.join(held) or 'none')
             + '.\n\nHard holds stay regardless: no chat providers or egress while the brainContext flag is on; memory cloudOk stays off; '
             'the Diary is never read, printed or indexed by agents.')


def first_doc(path):
    try:
        lines = path.read_text(encoding='utf-8', errors='replace').split('\n')
    except OSError:
        return ''
    doc = []
    for l in lines:
        if l.startswith('//!'):
            doc.append(l[3:].strip())
        elif doc:
            break
    text = ' '.join(x for x in doc if x)
    text = re.sub(r'\[`?([^\]`]+)`?\]\([^)]*\)', r'\1', text)
    return text[:260]


def gen_architecture(pack, root):
    rows = []
    for kind, base in (('crate', 'rs/crates'), ('binary', 'rs/bins')):
        for d in sorted((root / base).iterdir()):
            if not d.is_dir():
                continue
            doc = first_doc(d / 'src' / 'lib.rs') or first_doc(d / 'src' / 'main.rs')
            if not doc and (d / 'Cargo.toml').exists():
                m = re.search(r'^description\s*=\s*"([^"]+)"', (d / 'Cargo.toml').read_text(errors='replace'), re.M)
                doc = m.group(1) if m else ''
            rows.append((kind, d.name, doc))
    pack.sources['rs/crates, rs/bins (first doc paragraph)'] = hashlib.sha256(json.dumps(rows).encode()).hexdigest()
    for i in range(0, len(rows), 25):
        pack.add('architecture', f'Rust crates and binaries ({i // 25 + 1})', 'rs/crates, rs/bins',
                 'The server is Rust (workspace `rs/`); the Node tree (`core/`) is the twin that still serves what the Rust front has not taken over.\n\n'
                 + table(rows[i:i + 25], ['kind', 'name', 'what it is']))
    svc = []
    for d in sorted((root / 'services').iterdir()):
        if d.is_dir():
            line = ''
            rd = d / 'README.md'
            if rd.exists():
                body = [l.strip() for l in rd.read_text(errors='replace').split('\n') if l.strip() and not l.startswith('#')]
                line = body[0][:240] if body else ''
            svc.append((d.name, line))
    comp = []
    for f in sorted(root.glob('compose*.yaml')):
        text = pack.read(root, f.name).split('\nvolumes:')[0]
        comp.append((f.name, ', '.join(re.findall(r'^  ([a-z0-9][a-z0-9_-]*):\s*$', text, re.M))))
    pack.add('architecture', 'Sidecar services and compose files', 'services/, compose*.yaml',
             'Python sidecars live in `services/` (each also has a Rust twin in `rs/bins`).\n\n'
             + table(svc, ['service', 'purpose']) + '\n\nCompose files and the services they define:\n\n' + table(comp, ['file', 'services']))


def gen_modules(pack, root):
    for topic, rel in KEY_MODULES:
        p = root / rel
        if not p.exists():
            continue
        text = pack.read(root, rel)
        doc = []
        for l in text.split('\n'):
            if l.startswith('//!'):
                doc.append(l[3:].lstrip(' ') if l[3:4] == ' ' else l[3:])
            elif doc or l.strip():
                if not l.startswith('//') or doc:
                    break
        body = '\n'.join(doc).strip()
        if len(body) > 60:
            pack.add(topic, f'Module {Path(rel).parent.parent.name if "/src/" in rel else Path(rel).parent.name}/{Path(rel).name}', rel, body[:MODULE_MAX])


def gen_docs(pack, root):
    for topic, rel in DOCS:
        if (root / rel).exists():
            for title, body in md_sections(pack.read(root, rel), Path(rel).stem):
                if len(body.strip()) > 60:
                    pack.add(topic, title, rel, body)


def gen_notes(pack, root):
    for f in sorted((root / 'tools/self-knowledge/notes').glob('*.md')):
        if f.name == 'always-on.md':
            continue
        rel = str(f.relative_to(root))
        text = pack.read(root, rel)
        m = re.match(r'^topic:\s*(\S+)\n', text)
        topic = m.group(1) if m else 'harness'
        text = text[m.end():] if m else text
        for title, body in md_sections(text, f.stem):
            pack.add(topic, title, rel, body)
    pack.read(root, 'tools/self-knowledge/notes/always-on.md')


def build(root, public, plans=None, network_note=None):
    pack = Pack(public, private_terms(root) if public else ())
    dump = json.loads(subprocess.run(['node', str(root / 'tools/self-knowledge/dump-tools.cjs'), str(root)],
                                     capture_output=True, text=True, check=True).stdout)
    pack.sources['core/server (toolboxes, mcp-internal-tools, mcp-toolbox-manifest)'] = hashlib.sha256(
        json.dumps(dump, sort_keys=True).encode()).hexdigest()
    gen_notes(pack, root)
    gen_tools(pack, dump)
    gen_features(pack, root)
    gen_architecture(pack, root)
    gen_docs(pack, root)
    gen_modules(pack, root)
    if plans:
        for topic, name in PLANS:
            p = Path(plans) / name
            if p.exists():
                text = p.read_text(encoding='utf-8', errors='replace')
                pack.sources['plans/' + name] = hashlib.sha256(text.encode()).hexdigest()
                for title, body in md_sections(text, p.stem):
                    pack.add(topic, title, 'plans/' + name, body)
    if network_note and Path(network_note).exists():
        text = Path(network_note).read_text(encoding='utf-8', errors='replace')
        pack.sources['network-note'] = hashlib.sha256(text.encode()).hexdigest()
        for title, body in md_sections(text, 'Home network layout (local only)'):
            pack.add('architecture', title, 'network-note', body)
    if pack.failures:
        sys.stderr.write('secret-shaped text at: ' + ', '.join(sorted(set(pack.failures))[:20]) + ' (value not shown)\n')
        sys.exit(1)
    for i, c in enumerate(pack.chunks):
        c['id'] = f"{c['topic']}-{i:03d}"
    return pack


def render(pack):
    files, by, skills = {}, {}, {}
    for c in pack.chunks:
        by.setdefault(c['topic'], []).append(c)
    for topic, desc in TOPICS.items():
        cs = by.get(topic, [])
        if not cs:
            continue
        vols, cur, n = [], [], 0
        for c in cs:
            piece = f"## {c['title']}\n_source: {c['source']}_\n\n{c['text']}\n\n"
            if n + len(piece) > SKILL_MAX - 800 and cur:
                vols.append(cur); cur, n = [], 0
            cur.append(piece); n += len(piece)
        if cur:
            vols.append(cur)
        for v, pieces in enumerate(vols, 1):
            name = f'noevia-self-{topic}' + (f'-{v}' if len(vols) > 1 else '')
            body = ''.join(pieces)
            ver = hashlib.sha256(body.encode()).hexdigest()[:8]
            d = (desc + (f' (part {v} of {len(vols)})' if len(vols) > 1 else ''))[:480]
            files[f'skills/{name}.md'] = f'---\nname: {name}\ndescription: {d}\nversion: {ver}\n---\n\n# {desc}\n\n' + body
            skills[name] = d
    idx = ['# Noevia self-knowledge (always-on index)', '',
           'You run inside Noevia, a local-first AI chat app. This index is the short version; the full pack is retrievable. '
           'Before answering a question about how Noevia, your tools, roles, memory, agents, the gateway or releases work, '
           'search the pack (topics below) instead of guessing, and say when the pack does not cover it.', '', 'Topics:']
    idx += [f'- {k}: {v}' for k, v in TOPICS.items() if k in by]
    idx += ['', 'Rules that always hold:', _NOTES.get('always-on', '').strip()]
    index = '\n'.join(idx).strip() + '\n'
    if len(index) > INDEX_MAX:
        sys.exit(f'INDEX.md is {len(index)} chars, over {INDEX_MAX}')
    files['INDEX.md'] = index
    files['chunks.jsonl'] = ''.join(json.dumps({k: c[k] for k in ('id', 'topic', 'title', 'source', 'text')},
                                                ensure_ascii=False, sort_keys=True) + '\n' for c in pack.chunks)
    man = {'generator_version': VERSION, 'public': pack.public, 'chunks': len(pack.chunks), 'skills': sorted(skills),
           'dropped_lines': pack.dropped, 'sources': dict(sorted(pack.sources.items()))}
    files['MANIFEST.json'] = json.dumps(man, indent=1, sort_keys=True) + '\n'
    return files


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--repo')
    ap.add_argument('--out', default='docs/self-knowledge')
    ap.add_argument('--check', action='store_true', help='fail if the pack on disk differs from a fresh build')
    ap.add_argument('--local-out', help='write the local-only pack here (must be outside the repo)')
    ap.add_argument('--plans', help='dir with operator plans (local-only pack)')
    ap.add_argument('--network-note', help='file describing the home network (local-only pack)')
    a = ap.parse_args()
    root = Path(a.repo or subprocess.run(['git', 'rev-parse', '--show-toplevel'], capture_output=True, text=True,
                                         check=True).stdout.strip()).resolve()
    note = root / 'tools/self-knowledge/notes/always-on.md'
    _NOTES['always-on'] = note.read_text() if note.exists() else ''
    if a.local_out:
        lo = Path(a.local_out).resolve()
        if root == lo or root in lo.parents:
            sys.exit('--local-out must be outside the repo')
        files = render(build(root, False, a.plans, a.network_note))
        for rel, text in files.items():
            (lo / rel).parent.mkdir(parents=True, exist_ok=True)
            (lo / rel).write_text(text, encoding='utf-8')
        (lo / '.local-only').write_text('contains operator plans and home-network notes: never commit or publish\n')
        print(f'local pack: {len(files)} files in {lo}')
        return
    files = render(build(root, True))
    out = root / a.out
    if a.check:
        bad = [r for r, t in files.items() if not (out / r).exists() or (out / r).read_text(encoding='utf-8') != t]
        extra = [f'skills/{p.name}' for p in (out / 'skills').glob('*.md') if f'skills/{p.name}' not in files] if (out / 'skills').exists() else []
        if bad or extra:
            print('self-knowledge pack is stale: ' + ', '.join(sorted(bad + extra)[:10]))
            sys.exit(1)
        print(f'self-knowledge pack is current ({len(files)} files)')
        return
    if (out / 'skills').exists():
        for p in (out / 'skills').glob('*.md'):
            p.unlink()
    for rel, text in files.items():
        (out / rel).parent.mkdir(parents=True, exist_ok=True)
        (out / rel).write_text(text, encoding='utf-8')
    print(f'wrote {len(files)} files to {out}')


if __name__ == '__main__':
    main()
