#!/usr/bin/env python3
# Independent mirror of crates/route-pins shadowed.rs (council p33, the sbstndalton/noevia#2929 class): the quoted
# /api/ and /internal/ literals of a core tree that a parameter key of the early pin table covers, that are no recorded
# probe of that key and that no more specific routes.toml row takes. The pin table is this repo's
# tools/route-pins-early-pins-mirror.py rule (manifest front) unless --no-front (every probe forwarded: a superset).
# Usage: python3 -I THIS NOEVIA_RS_DIR CORE_DIR [--no-front] [--leaked-wildcards]
#   --leaked-wildcards keeps wildcard keys (the p32 table) to show what the #2929 rule removed.
import json, os, re, sys

root, core = sys.argv[1], sys.argv[2]
no_front = '--no-front' in sys.argv
keep_wild = '--leaked-wildcards' in sys.argv
norm = lambda p: re.sub(r'\{[^}]*\}', '{}', p)
man = set()
for l in open(root + '/crates/route-pins/fixtures/front-owned-routes.txt').read().splitlines():
    if l:
        m, p = l.split(' ', 1)
        man.add((m, norm(p)))
d = json.load(open(root + '/crates/route-pins/fixtures/node-refusal-stubs.json'))
slash = lambda p: len(p) > 1 and p.endswith('/')
HELD = ('/api/diary', '/api/profile/diary-connectors')
native = lambda r: (not no_front) and r.get('pattern') is not None and not slash(r['path']) and (r['method'], norm(r['pattern'])) in man
key = lambda r: None if r.get('pattern') is None else (r['method'], r['pattern'], slash(r['path']))
recorded = lambda s: list(s.get('refusals', [])) + [r for w in s.get('switched', []) for r in w.get('refusals', [])]
usable = lambda s: not s.get('error') and not s.get('switched') and not s.get('env')
keep = lambda s: not s.get('pathname_arg')
pins, conflicts, taken, probed = {}, set(), set(), {}
for s in d['stubs']:
    left_out = (not keep(s)) if usable(s) else not s.get('error')
    for r in recorded(s):
        if (left_out or r.get('error')) and not native(r) and key(r):
            conflicts.add(key(r))
for s in d['stubs']:
    if not usable(s):
        continue
    for r in s.get('refusals', []):
        if r.get('error') or native(r) or (r['method'], r['path']) in taken:
            continue
        taken.add((r['method'], r['path']))
        if not keep(s) or not key(r) or key(r) in conflicts:
            continue
        k = key(r)
        probed.setdefault(k, set()).add(r['path'])
        rep = (r.get('status'), tuple(sorted(r.get('headers', {}).items())), r.get('body_text'))
        if k in pins and pins[k] != rep:
            del pins[k]
            conflicts.add(k)
        else:
            pins.setdefault(k, rep)
fills = max(1, len(d.get('fills') or []))
names = lambda p: re.findall(r'\{([^}]*)\}', p)
for k in list(pins):
    wild = any(n.startswith('*') for n in names(k[1]))
    thin = any(not n.startswith('*') for n in names(k[1])) and len(probed.get(k, ())) < fills
    if (wild and not keep_wild) or thin:
        del pins[k]
pins = {k: v for k, v in pins.items() if not k[1].startswith(HELD)}

routes = [m for m in re.findall(r'^path = "([^"]*)"', open(root + '/contracts/http/routes.toml').read(), re.M)]


def covers(pattern, path):
    pattern = pattern.replace('{*?}', '')
    t = lambda s: s[:-1] if len(s) > 1 and s.endswith('/') else s
    ps, xs = t(pattern).split('/'), t(path).split('/')
    if len(ps) != len(xs):
        return None
    lit = 0
    for a, b in zip(ps, xs):
        if a.startswith('{') and a.endswith('}'):
            if not b:
                return None
        elif a == b:
            lit += 1
        else:
            return None
    return lit


LIT = re.compile(r"""(['"`])((?:/api/|/internal/)[A-Za-z0-9/\-_.~%:@!]*)(?=['"`])""")
test = lambda p: '.test.' in p or '/test/' in p or '/tests/' in p or p.startswith(('test/', 'tests/')) or '/fixtures/' in p
named = {}
for dp, dn, fn in os.walk(core):
    dn[:] = sorted(x for x in dn if x not in ('node_modules', '.git', 'target'))
    for f in sorted(fn):
        rel = os.path.relpath(os.path.join(dp, f), core)
        if not f.endswith(('.cjs', '.js', '.mjs')) or test(rel):
            continue
        for n, line in enumerate(open(os.path.join(dp, f), encoding='utf-8', errors='replace').read().splitlines(), 1):
            for m in LIT.finditer(line):
                if line[m.end()] == m.group(1):
                    named.setdefault(m.group(2), set()).add(f'{rel}:{n}')
param_keys = [k for k in pins if '{' in k[1]]
print('pins', len(pins), 'parameter keys', len(param_keys), 'literals', len(named))
hits = 0
for k in sorted(param_keys):
    for lit, at in sorted(named.items()):
        if slash(lit) != k[2]:
            continue
        sc = covers(k[1], lit)
        if sc is None or lit in probed.get(k, ()):
            continue
        if any(r != k[1] and (covers(r, lit) or -1) > sc for r in routes):
            continue
        hits += 1
        print('SHADOW', k[0], k[1], 'slash' if k[2] else '', lit, ' '.join(sorted(at)))
print('shadows', hits)
