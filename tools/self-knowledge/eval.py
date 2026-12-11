#!/usr/bin/env python3
"""Self-knowledge eval: 20 synthetic questions, scored before and after the pack.

  python3 tools/self-knowledge/eval.py --retrieval                 # no model: does retrieval surface the facts?
  python3 tools/self-knowledge/eval.py --model-url URL --model ID [--token-file F] --mode before|after

--retrieval: BM25 over docs/self-knowledge/chunks.jsonl; a question passes when the top-K chunks together
  contain at least one term of every `must` group. "before" = the always-on INDEX.md alone (what the model
  has with no retrieval), "after" = INDEX.md + the top-K chunks.
--model-url: asks an OpenAI-compatible /v1/chat/completions endpoint (the Noevia gateway). before = no pack,
  after = INDEX.md + top-K chunks in the system prompt. The answer is scored with the same `must` groups.
  The token is read from a 0600 file, never from argv or the environment, and is never printed.
Questions are synthetic; nothing private is sent.
"""
import argparse, json, math, re, sys, urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
TOK = re.compile(r'[a-z0-9_]+')


def load(pack):
    return [json.loads(l) for l in (pack / 'chunks.jsonl').read_text(encoding='utf-8').splitlines() if l.strip()]


class Bm25:
    def __init__(self, chunks, k1=1.4, b=0.75):
        self.chunks, self.k1, self.b = chunks, k1, b
        self.docs = [TOK.findall((c['title'] + ' ' + c['title'] + ' ' + c['source'] + ' ' + c['text']).lower()) for c in chunks]
        self.avg = sum(map(len, self.docs)) / max(1, len(self.docs))
        self.df = {}
        for d in self.docs:
            for t in set(d):
                self.df[t] = self.df.get(t, 0) + 1

    def top(self, q, k):
        qs = TOK.findall(q.lower())
        n = len(self.docs)
        scored = []
        for i, d in enumerate(self.docs):
            tf = {}
            for t in d:
                tf[t] = tf.get(t, 0) + 1
            s = 0.0
            for t in qs:
                if t in tf:
                    idf = math.log(1 + (n - self.df[t] + 0.5) / (self.df[t] + 0.5))
                    s += idf * tf[t] * (self.k1 + 1) / (tf[t] + self.k1 * (1 - self.b + self.b * len(d) / self.avg))
            scored.append((s, i))
        scored.sort(key=lambda x: (-x[0], x[1]))
        return [self.chunks[i] for s, i in scored[:k] if s > 0]


def passes(text, must):
    low = text.lower()
    return all(any(t.lower() in low for t in group) for group in must)


def ask(url, model, token, system, question):
    body = {'model': model, 'messages': ([{'role': 'system', 'content': system}] if system else []) + [{'role': 'user', 'content': question}],
            'temperature': 0, 'max_tokens': 1500,
            'chat_template_kwargs': {'enable_thinking': False}}
    req = urllib.request.Request(url.rstrip('/') + '/chat/completions', data=json.dumps(body).encode(),
                                 headers={'Content-Type': 'application/json', **({'Authorization': 'Bearer ' + token} if token else {})})
    with urllib.request.urlopen(req, timeout=180) as r:
        m = json.load(r)['choices'][0]['message']
        return m.get('content') or ''


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--pack', default=str(ROOT / 'docs/self-knowledge'))
    ap.add_argument('--questions', default=str(HERE / 'eval/questions.json'))
    ap.add_argument('--k', type=int, default=5)
    ap.add_argument('--retrieval', action='store_true')
    ap.add_argument('--model-url'); ap.add_argument('--model'); ap.add_argument('--token-file')
    ap.add_argument('--mode', choices=['before', 'after'])
    ap.add_argument('--verbose', action='store_true')
    a = ap.parse_args()
    pack = Path(a.pack)
    qs = json.loads(Path(a.questions).read_text())['questions']
    chunks = load(pack)
    index = (pack / 'INDEX.md').read_text(encoding='utf-8')
    bm = Bm25(chunks)
    if a.retrieval:
        before = sum(passes(index, q['must']) for q in qs)
        after, miss = 0, []
        for q in qs:
            got = '\n'.join(c['title'] + ' ' + c['source'] + '\n' + c['text'] for c in bm.top(q['q'], a.k))
            ok = passes(index + '\n' + got, q['must'])
            after += ok
            if not ok:
                miss.append(q['id'])
        print(f'retrieval eval ({len(qs)} questions, top {a.k}): before (index only) {before}/{len(qs)}, after (index + retrieved chunks) {after}/{len(qs)}; missed: {", ".join(miss) or "none"}')
        return
    token = Path(a.token_file).read_text().strip() if a.token_file else ''
    score, miss = 0, []
    for q in qs:
        system = '' if a.mode == 'before' else index + '\n\nPack excerpts:\n\n' + '\n\n'.join(c['title'] + ' (' + c['source'] + ')\n' + c['text'] for c in bm.top(q['q'], a.k))
        ans = ask(a.model_url, a.model, token, system, q['q'])
        ok = passes(ans, q['must'])
        score += ok
        if not ok:
            miss.append(q['id'])
        if a.verbose:
            print(q['id'], 'ok' if ok else 'MISS')
    print(f'model eval {a.mode}: {score}/{len(qs)}; missed: {", ".join(miss) or "none"}')


if __name__ == '__main__':
    main()
