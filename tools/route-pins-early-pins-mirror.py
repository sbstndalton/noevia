#!/usr/bin/env python3
# Independent mirror of crates/route-pins PinTable::early and noevia-server refusal_pins over the recording alone
# (council p32). The front is approximated by the pinned manifest (crates/route-pins/fixtures/front-owned-routes.txt,
# patterns only) and the matcher by "the probe's recorded pattern" (the real one is routes::route_for; a probe it now
# resolves elsewhere shows up in refusal_pins_tests as moved). Usage: python3 -I THIS NOEVIA_RS_DIR
# Prints: pins, conflicts, then per stub the verdict change the pins make (LIVE -> freed / still LIVE), then FREED lines.
import re, json, sys

root = sys.argv[1]
norm = lambda p: re.sub(r'\{[^}]*\}', '{}', p)
man = set()
for l in open(root + '/crates/route-pins/fixtures/front-owned-routes.txt').read().splitlines():
    if l:
        m, p = l.split(' ', 1)
        man.add((m, norm(p)))
d = json.load(open(root + '/crates/route-pins/fixtures/node-refusal-stubs.json'))
slash = lambda p: len(p) > 1 and p.endswith('/')
HELD = ('/api/diary', '/api/profile/diary-connectors')


def native(r):
    # The manifest lists patterns, never the slash spelling (the conservative direction, as Manifest::front).
    return r.get('pattern') is not None and not slash(r['path']) and (r['method'], norm(r['pattern'])) in man


def key(r):
    return None if r.get('pattern') is None else (r['method'], r['pattern'], slash(r['path']))


def recorded(s):
    yield from s.get('refusals', [])
    for w in s.get('switched', []):
        yield from w.get('refusals', [])


usable = lambda s: not s.get('error') and not s.get('switched') and not s.get('env')
keep = lambda s: not s.get('pathname_arg')
pins, conflicts = {}, set()
for s in d['stubs']:
    left_out = (not keep(s)) if usable(s) else not s.get('error')
    for r in recorded(s):
        if (left_out or r.get('error')) and not native(r) and key(r):
            conflicts.add(key(r))
taken = set()
for s in d['stubs']:
    if not usable(s):
        continue
    for r in s.get('refusals', []):
        if r.get('error') or native(r):
            continue
        if (r['method'], r['path']) in taken:
            continue
        taken.add((r['method'], r['path']))
        if not keep(s) or not key(r):
            continue
        k = key(r)
        rep = (r.get('status'), tuple(sorted(r.get('headers', {}).items())), r.get('body_text'))
        if k in conflicts:
            continue
        if k in pins and pins[k] != rep:
            del pins[k]
            conflicts.add(k)
        else:
            pins.setdefault(k, rep)
fills = max(1, len(d.get('fills') or []))
has_id = lambda p: any(not n.startswith('*') for n in re.findall(r'\{([^}]*)\}', p))
probed = {}
taken2 = set()
for s in d['stubs']:
    if not usable(s):
        continue
    for r in s.get('refusals', []):
        if r.get('error') or native(r) or (r['method'], r['path']) in taken2:
            continue
        taken2.add((r['method'], r['path']))
        if keep(s) and key(r) in pins:
            probed.setdefault(key(r), set()).add(r['path'])
# A wildcard key is never pinned (council p33, sbstndalton/noevia#2929): one probe stands for paths never probed.
wild = lambda p: any(n.startswith('*') for n in re.findall(r'\{([^}]*)\}', p))
for k in [k for k in pins if wild(k[1]) or (has_id(k[1]) and len(probed.get(k, ())) < fills)]:
    del pins[k]
    conflicts.add(k)
pins = {k: v for k, v in pins.items() if not k[1].startswith(HELD)}
print('pins', len(pins), 'conflicts', len(conflicts))
if '--keys' in sys.argv:
    for k in sorted(pins):
        print('PIN', k[0], k[1], 'slash' if k[2] else '', pins[k][0])


def pinned(r):
    return key(r) in pins


freed, still = [], []
for s in d['stubs']:
    if s.get('error') or any(r.get('error') for r in s.get('refusals', [])) or not usable(s) or not s.get('refusals'):
        continue
    leaks = [r for r in s['refusals'] if not native(r)]
    if not leaks:
        continue
    rest = [r for r in leaks if not pinned(r)]
    (still if rest else freed).append((s['file'], s['lines'], len(leaks), len(rest), s.get('pathname_arg', False)))
print('live stubs', len(freed) + len(still), 'freed by the pins', len(freed), 'still live', len(still))
for f in freed:
    print('FREED', f[0], f[1], 'lines', f[2], 'leaks pinned')
for f in still:
    print('LIVE', f[0], f[1], 'lines', f[3], 'of', f[2], 'leaks unpinned', 'late' if f[4] else '')
