#!/usr/bin/env python3
"""Do two embedders give the same vectors? Run where both can be reached (MS-02), with synthetic text only.

  embed-parity.py --a http://MS02:PORT --b http://BOARD:18082 --key-b-file embed.key [--model NAME]
Exit 0 only if every pair has cosine similarity of at least --min (0.999)."""

import argparse
import json
import math
import sys
import urllib.request

WORDS = ("garden", "invoice", "tomorrow", "river", "quiet", "engine", "recipe", "meeting", "winter", "ticket",
         "walked", "painted", "forgot", "repaired", "wrote", "the", "a", "my", "after", "before")


def texts(count):
    """Made-up sentences, the same every run."""
    return [" ".join(WORDS[(i * 7 + j * 3) % len(WORDS)] for j in range(4 + (i * 11) % 60)) for i in range(count)]


def embed(base, key, model, text):
    headers = {"Content-Type": "application/json"}
    if key:
        headers["Authorization"] = "Bearer " + key
    body = json.dumps({"input": text, "model": model}).encode()
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(urllib.request.Request(base.rstrip("/") + "/v1/embeddings", body, headers), timeout=120) as r:
        return json.load(r)["data"][0]["embedding"]


def cosine(a, b):
    if len(a) != len(b):
        return 0.0
    norm = math.sqrt(sum(x * x for x in a)) * math.sqrt(sum(x * x for x in b))
    return sum(x * y for x, y in zip(a, b)) / norm if norm else 0.0


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--a", required=True)
    ap.add_argument("--b", required=True)
    ap.add_argument("--key-a-file")
    ap.add_argument("--key-b-file")
    ap.add_argument("--model", required=True, help="the embedder name both routers already serve (from config)")
    ap.add_argument("--count", type=int, default=100)
    ap.add_argument("--min", type=float, default=0.999)
    args = ap.parse_args(argv)
    keys = [open(p, encoding="ascii").read().strip() if p else "" for p in (args.key_a_file, args.key_b_file)]
    worst = min(cosine(embed(args.a, keys[0], args.model, t), embed(args.b, keys[1], args.model, t))
                for t in texts(args.count))
    ok = worst >= args.min
    print("%s: %d texts, lowest cosine similarity %.6f (needs %.6f)" % (
        "SAME" if ok else "DIFFERENT", args.count, worst, args.min))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
