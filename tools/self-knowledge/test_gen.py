#!/usr/bin/env python3
"""Tests for the self-knowledge generator: determinism, privacy filter, secret refusal, skill limits."""
import json, os, re, subprocess, sys, tempfile, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
import gen  # noqa: E402


class CleanTests(unittest.TestCase):
    def test_private_lines_are_dropped_from_the_public_pack_only(self):
        text = (
            'keep this\nhost at 10.1.2.3 here\nmail me a@b.example\n'  # host-hygiene: allow private-ipv4 -- synthetic fixture for the scrubber test
            'path /Users/x/y\n'  # host-hygiene: allow home-path -- synthetic fixture for the scrubber test
            'the zzbox host\nowner zzperson repo\nalso keep'
        )
        p = gen.Pack(True, ['zzbox', 'zzperson'])
        self.assertEqual(p.clean(text, 't'), 'keep this\nalso keep')
        self.assertEqual(p.dropped, 5)
        q = gen.Pack(False)
        self.assertIn('10.1.2.3', q.clean(text, 't'))  # host-hygiene: allow private-ipv4 -- synthetic fixture for the scrubber test

    def test_a_secret_shaped_line_is_refused_in_both_packs_and_never_kept(self):
        planted = ['api_key = "' + 'A1b2C3d4' * 4 + '"', 'token: ' + 'x' * 30, 'sk-' + 'a' * 30, 'ghp_' + 'b' * 30,
                   '-----BEGIN PRIVATE KEY-----', 'nvs_' + 'c' * 20, 'AKIA' + 'D' * 16]
        for public in (True, False):
            for line in planted:
                p = gen.Pack(public)
                out = p.clean('ok\n' + line, 'src')
                self.assertEqual(out, 'ok', line)
                self.assertEqual(p.failures, ['src:2'])

    def test_a_long_hash_is_shortened(self):
        p = gen.Pack(True)
        self.assertEqual(p.clean('sha ' + 'a' * 64, 't'), 'sha <hash>')

    def test_chunks_stay_under_the_cap(self):
        p = gen.Pack(True)
        p.add('harness', 't', 's', '\n\n'.join('para %d ' % i + 'w' * 900 for i in range(30)) + '\n\n' + 'z' * 9000)
        self.assertTrue(p.chunks and all(len(c['text']) <= gen.CHUNK_MAX for c in p.chunks))


class PackTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        gen._NOTES['always-on'] = (ROOT / 'tools/self-knowledge/notes/always-on.md').read_text()
        cls.terms = [re.compile(r'(?<![A-Za-z0-9])' + re.escape(x) + r'(?![A-Za-z0-9])', re.I) for x in gen.private_terms(ROOT)]
        cls.files = gen.render(gen.build(ROOT, True))
        cls.again = gen.render(gen.build(ROOT, True))

    def test_build_is_deterministic(self):
        self.assertEqual(self.files, self.again)

    def test_skill_files_fit_the_loader(self):
        skills = {k: v for k, v in self.files.items() if k.startswith('skills/')}
        self.assertTrue(skills)
        for name, text in skills.items():
            self.assertLess(len(text.encode()), 32768, name)
            m = re.match(r'^---\nname: (\S+)\ndescription: (.{1,500})\nversion: (\w+)\n---\n', text)
            self.assertTrue(m, name)
            self.assertLess(len(m.group(0).encode()), 2048)
            self.assertEqual(m.group(1), Path(name).stem)

    def test_index_is_short_and_carries_the_rules(self):
        idx = self.files['INDEX.md']
        self.assertLessEqual(len(idx), gen.INDEX_MAX)
        for needle in ('approval card', 'secret', 'Diary', 'search the pack'):
            self.assertIn(needle, idx)

    def test_public_output_has_no_private_or_secret_text(self):
        for name, text in self.files.items():
            if name == 'chunks.jsonl':  # scan the decoded text, not its JSON escapes (\\n5 would read as a word)
                text = '\n'.join(c['title'] + '\n' + c['source'] + '\n' + c['text'] for c in map(json.loads, text.splitlines()))
            for i, line in enumerate(text.split('\n'), 1):
                for rx in gen.PRIVATE + gen.SECRET + self.terms:
                    self.assertIsNone(rx.search(line), f'{name}:{i}')

    def test_every_tool_the_code_offers_is_in_the_pack(self):
        dump = json.loads(subprocess.run(['node', str(ROOT / 'tools/self-knowledge/dump-tools.cjs'), str(ROOT)],
                                         capture_output=True, text=True, check=True).stdout)
        text = self.files['chunks.jsonl']
        names = [t['name'] for k in ('core', 'internal', 'storage', 'drive') for t in dump[k]]
        self.assertGreater(len(names), 10)
        for n in names:
            self.assertIn(n, text)

    def test_every_catalog_flag_is_in_the_pack(self):
        cat = json.loads((ROOT / 'rs/contracts/features/catalog.json').read_text())
        for f in (cat['features'] if isinstance(cat, dict) else cat):
            self.assertIn(f['env'], self.files['chunks.jsonl'])

    def test_the_committed_pack_is_current(self):
        # The committed pack is generated on the operator host, where deploy/private/self-knowledge-private-terms.txt
        # names the private words to drop; a checkout without that file would build a different pack.
        out = ROOT / 'docs/self-knowledge'
        if os.environ.get('SELF_KNOWLEDGE_CHECK') != '1' or not out.exists():
            self.skipTest('set SELF_KNOWLEDGE_CHECK=1 on the host that generates the pack')
        stale = [r for r, t in self.files.items() if not (out / r).exists() or (out / r).read_text(encoding='utf-8') != t]
        self.assertEqual(stale, [], 'regenerate with: python3 tools/self-knowledge/gen.py')


class LocalPackTests(unittest.TestCase):
    def test_local_out_inside_the_repo_is_refused(self):
        r = subprocess.run([sys.executable, str(HERE / 'gen.py'), '--local-out', str(ROOT / 'docs/x-local')], capture_output=True, text=True, cwd=ROOT)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn('outside the repo', r.stderr)

    def test_local_pack_keeps_what_the_public_pack_drops_and_is_marked(self):
        with tempfile.TemporaryDirectory() as plans, tempfile.TemporaryDirectory() as out:
            (Path(plans) / 'noevia-gateway.md').write_text('# Gateway\n\nThe gate listens on 10.9.8.7 for the inference lane and routes by scope.\n')  # host-hygiene: allow private-ipv4 -- synthetic fixture for the scrubber test
            r = subprocess.run([sys.executable, str(HERE / 'gen.py'), '--local-out', out, '--plans', plans], capture_output=True, text=True, cwd=ROOT)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn('10.9.8.7', (Path(out) / 'chunks.jsonl').read_text())  # host-hygiene: allow private-ipv4 -- synthetic fixture for the scrubber test
            self.assertTrue((Path(out) / '.local-only').exists())


if __name__ == '__main__':
    unittest.main()
