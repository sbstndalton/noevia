#!/usr/bin/env python3
"""Structural guard for a llama.cpp router models.ini (noevia: same rules as rs/crates/llamacpp-presets guard.rs).

  check-models-ini.py FILE...        exit 0: every file passes; 1: a problem (printed, one per line); 2: unreadable

A file passes when it has no duplicate section, no duplicate key inside a section (a key's aliases count as the same key:
`c` / `ctx-size` / `LLAMA_ARG_CTX_SIZE`), no malformed line, no key outside a section (except one `version = <int>` line before the
first section), no section name or key outside its character set, no control character (an empty value `key =` is allowed: it means inherit), and the `[*]` section is
not written twice. Unknown keys are allowed (the router passes any llama.cpp flag through); the writers' own value rules
(llamacpp-presets) are not applied here, because real files use flag values they do not allow (split-mode = tensor).
"""
import re
import sys

SECTION = re.compile(r"^[A-Za-z0-9_./:*-]{1,200}$")
KEY = re.compile(r"^[A-Za-z0-9_.-]{1,120}$")
# One group per option: the canonical name first, then every spelling llamacpp-presets folds into it.
ALIASES = [
    ("ctx-size", "c", "LLAMA_ARG_CTX_SIZE"),
    ("parallel", "np", "LLAMA_ARG_N_PARALLEL"),
    ("n-gpu-layers", "ngl", "gpu-layers", "LLAMA_ARG_N_GPU_LAYERS"),
    ("cache-type-k", "ctk", "LLAMA_ARG_CACHE_TYPE_K"),
    ("cache-type-v", "ctv", "LLAMA_ARG_CACHE_TYPE_V"),
    ("flash-attn", "fa", "LLAMA_ARG_FLASH_ATTN"),
    ("batch-size", "b", "LLAMA_ARG_BATCH"),
    ("ubatch-size", "ub", "LLAMA_ARG_UBATCH"),
    ("cache-ram", "cram", "LLAMA_ARG_CACHE_RAM"),
    ("image-max-tokens", "LLAMA_ARG_IMAGE_MAX_TOKENS"),
    ("spec-type", "LLAMA_ARG_SPEC_TYPE"),
    ("spec-draft-n-max", "LLAMA_ARG_SPEC_DRAFT_N_MAX"),
    ("spec-draft-p-min", "LLAMA_ARG_SPEC_DRAFT_P_MIN"),
    ("top-k", "LLAMA_ARG_TOP_K"),
    ("n-cpu-moe", "ncmoe", "LLAMA_ARG_N_CPU_MOE"),
    ("tensor-split", "ts", "LLAMA_ARG_TENSOR_SPLIT"),
    ("main-gpu", "mg", "LLAMA_ARG_MAIN_GPU"),
    ("split-mode", "sm", "LLAMA_ARG_SPLIT_MODE"),
    ("threads", "t", "LLAMA_ARG_THREADS"),
]
FOLD = {a: g[0] for g in ALIASES for a in g}


def fold(key):
    if key == "m":  # the readers' short spelling of `model`
        return "model"
    return FOLD.get(key, key)


def banned_disk_cache_key(key):
    """Canonical name of a forbidden disk-cache / slot-save key, or None."""
    stripped = key.strip().lstrip("-")
    if stripped[:4].lower() == "env.":
        stripped = stripped[4:]
    norm = stripped.lstrip("-").lower()
    if norm in ("cache-disk", "cdisk", "llama_arg_cache_disk"):
        return "cache-disk"
    if norm in ("slot-save-path", "llama_arg_slot_save_path"):
        return "slot-save-path"
    return None


def check(text):
    """The problems of one models.ini text: a list of (line number, message). Empty: it passes."""
    problems = []
    sections = {}
    keys = None
    in_section = False
    seen_version = False
    for n, raw in enumerate(text.split("\n"), 1):
        line = raw[:-1] if raw.endswith("\r") else raw
        if any(ord(c) < 32 and c != "\t" for c in line) or any(0x7f <= ord(c) <= 0x9f for c in line) or "\ufeff" in line:
            problems.append((n, "control character"))
            continue
        s = line.strip()
        if not s or s[0] in "#;":
            continue
        if s[0] == "[":
            close = s.find("]")
            tail = s[close + 1:].strip() if close >= 0 else None
            if tail is None or not (tail == "" or tail[0] in "#;"):
                problems.append((n, "unterminated section header"))
                in_section = False
                continue
            name = s[1:close].strip()
            keys = {}
            in_section = True
            if not SECTION.match(name):
                problems.append((n, "bad section name"))
                continue
            if name in sections:
                problems.append((n, "duplicate section [%s] (first at line %d)" % (name, sections[name])))
            else:
                sections[name] = n
            continue
        if "=" not in s:
            problems.append((n, "not a section header or key = value"))
            continue
        key, _, value = s.partition("=")
        key, value = key.strip(), value.strip()
        if not KEY.match(key):
            problems.append((n, "bad key"))
            continue
        banned = banned_disk_cache_key(key)
        if banned is not None:
            problems.append((n, "banned key %s (%s is forbidden)" % (key, banned)))
            continue
        if not in_section:
            if key == "version" and not seen_version and re.fullmatch(r"[0-9]{1,6}", value):
                seen_version = True
            else:
                problems.append((n, "%s outside a section" % key))
            continue
        k = fold(key)
        if k in keys:
            problems.append((n, "duplicate key %s%s (first at line %d)" % (key, "" if k == key else " = " + k, keys[k])))
        else:
            keys[k] = n
    return problems


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 2
    bad = False
    for path in argv[1:]:
        try:
            with open(path, encoding="utf-8", newline="") as f:
                text = f.read()
        except (OSError, UnicodeDecodeError) as e:
            print("%s: unreadable (%s)" % (path, type(e).__name__))
            return 2
        for n, msg in check(text):
            bad = True
            print("%s:%d: %s" % (path, n, msg))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
