#!/usr/bin/env python3
"""Replace one section of a llama.cpp router models.ini with a reviewed section file.

  models-ini-apply.py --ini LIVE.ini --section SECTION.ini --check
  models-ini-apply.py --ini LIVE.ini --section SECTION.ini --apply

--check prints a unified diff of what --apply would change and exits 0 when the live file already matches,
1 when it differs (nothing is written). --apply writes a timestamped backup beside the live file first, then
replaces ONLY the named section, atomically (temp file + rename); a second --apply changes nothing.
The section file holds exactly one section: its first non-comment line is "[name]". Everything else in the live
file (the [*] section, other models, comments) is left byte for byte as it is. The rollback is the same
command with the rollback section file (deploy/models.d/*.131k.ini). Exit 2: bad input.
"""
import argparse
import difflib
import importlib.util
import os
import pathlib
import sys
import tempfile
import time

_guard_spec = importlib.util.spec_from_file_location(
    "check_models_ini", pathlib.Path(__file__).with_name("check-models-ini.py")
)
check_models_ini = importlib.util.module_from_spec(_guard_spec)
_guard_spec.loader.exec_module(check_models_ini)


def header_of(text):
    """The section name of a section file (its first non-comment, non-blank line)."""
    for line in text.splitlines():
        s = line.strip()
        if not s or s.startswith("#") or s.startswith(";"):
            continue
        if s.startswith("[") and s.endswith("]") and len(s) > 2:
            return s[1:-1]
        raise ValueError("the section file must start with a [section] header")
    raise ValueError("the section file is empty")


def headers(text):
    return [
        line.strip()[1:-1]
        for line in text.splitlines()
        if line.strip().startswith("[") and line.strip().endswith("]")
    ]


def section_bounds(lines, name):
    """(start, end) line indexes of [name] in lines: start is the header, end the next header or the end of the
    file, minus the comment and blank lines that sit directly above the next header (they belong to it)."""
    start = None
    for i, line in enumerate(lines):
        s = line.strip()
        if s.startswith("[") and s.endswith("]"):
            if start is None and s[1:-1] == name:
                start = i
            elif start is not None:
                end = i
                while end > start + 1 and (
                    lines[end - 1].strip() == "" or lines[end - 1].lstrip().startswith(("#", ";"))
                ):
                    end -= 1
                return start, end
    if start is None:
        raise KeyError(name)
    return start, len(lines)


def replaced(live_text, section_text):
    name = header_of(section_text)
    if len(headers(section_text)) != 1:
        raise ValueError("the section file must hold exactly one section")
    if headers(live_text).count(name) > 1:
        raise ValueError(f"the live file has [{name}] more than once; fix that by hand first")
    lines = live_text.splitlines(keepends=True)
    if lines and not lines[-1].endswith("\n"):
        lines[-1] += "\n"
    start, end = section_bounds(lines, name)
    new = section_text.splitlines(keepends=True)
    # Drop the section file's leading comments and blank lines: the header comment above the live section stays.
    while new and not new[0].lstrip().startswith("["):
        new.pop(0)
    while new and new[-1].strip() == "":
        new.pop()
    if new and not new[-1].endswith("\n"):
        new[-1] += "\n"
    out = lines[:start] + new + lines[end:]
    # Keep one blank line before the next section if the old section had it.
    return "".join(out)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ini", required=True)
    ap.add_argument("--section", required=True)
    mode = ap.add_mutually_exclusive_group(required=True)
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--apply", action="store_true")
    args = ap.parse_args(argv)
    try:
        ini = os.path.realpath(args.ini)  # a symlinked live file is edited where it points
        raw = pathlib.Path(ini).read_bytes()
        live = raw.decode("utf-8")
        section = pathlib.Path(args.section).read_text(encoding="utf-8")
        crlf = "\r\n" in live
        want = replaced(live.replace("\r\n", "\n"), section)
        if crlf:
            want = want.replace("\n", "\r\n")
    except (OSError, ValueError, KeyError, UnicodeDecodeError) as e:
        print(f"models-ini-apply: {type(e).__name__}: {e}", file=sys.stderr)
        return 2
    # The guard (check-models-ini.py): the file this would leave must pass, whether it is checked or applied.
    problems = check_models_ini.check(want.replace("\r\n", "\n"))
    if problems:
        for n, msg in problems[:10]:
            print(f"models-ini-apply: the result would be invalid, line {n}: {msg}", file=sys.stderr)
        return 2
    if want == live:
        print("models-ini-apply: no change")
        return 0
    if args.check:
        sys.stdout.writelines(
            difflib.unified_diff(
                live.splitlines(keepends=True), want.splitlines(keepends=True), "live", "wanted"
            )
        )
        return 1
    stamp = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
    n = 0
    while True:  # never overwrite an earlier backup, even within the same second
        backup = f"{ini}.bak-{stamp}-section" + (f"-{n}" if n else "")
        try:
            with open(backup, "xb") as f:
                f.write(raw)
            break
        except FileExistsError:
            n += 1
    st = os.stat(ini)
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(ini), prefix=".models.ini.")
    try:
        with os.fdopen(fd, "wb") as f:
            f.write(want.encode("utf-8"))
        os.chmod(tmp, st.st_mode & 0o777)
        try:
            os.chown(tmp, st.st_uid, st.st_gid)
        except OSError:
            pass  # not allowed to give it away: the mode is kept, the owner is whoever ran this
        os.replace(tmp, ini)
    finally:
        if os.path.exists(tmp):
            os.unlink(tmp)
    print(f"models-ini-apply: section replaced; backup {backup}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
