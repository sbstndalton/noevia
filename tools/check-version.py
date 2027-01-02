#!/usr/bin/env python3
"""Verify Noevia's unified release ID, baseline metrics manifest, and SemVer pins.

Checks that:
  - VERSION matches V<major>-MMDD[.N] (N >= 2) with a valid month/day.
  - release/version.json matches VERSION, declares a valid SemVer, references
    release/baseline-metrics.json, and aligns all unified components.
  - release/baseline-metrics.json matches release and semver and contains all
    five required measurement sections.
  - Unified npm package.json and package-lock.json files match semver.
  - rs/Cargo.toml [workspace.package].version matches semver.
  - Key workspace bin Cargo.toml files inherit version.workspace = true.
  - rs/Cargo.lock matches semver for those exact workspace packages.

Python 3 standard library only.
"""
from __future__ import annotations

import argparse
import datetime
import json
import pathlib
import re
import sys
import tempfile
from typing import Dict, List, Optional, Tuple

try:
    import tomllib  # Python 3.11+
except ImportError:  # pragma: no cover
    tomllib = None  # type: ignore[assignment]

RELEASE_RE = re.compile(
    r"^V[0-9]+-(0[1-9]|1[0-2])(0[1-9]|[12][0-9]|3[01])(\.([2-9]|[1-9][0-9]+))?\Z"
)
SEMVER_RE = re.compile(
    r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\Z"
)

REQUIRED_COMPONENTS = ("server", "web", "t3", "harness", "engine")
REQUIRED_METRIC_SECTIONS = (
    "tests",
    "startup_and_reply_speed",
    "context_used",
    "size",
    "engine_tok_s",
)
UNIFIED_PACKAGE_JSONS = (
    "web/package.json",
    "core/server/package.json",
    "packages/noevia-look/package.json",
    "integrations/n8n/n8n-nodes-noevia/package.json",
)
UNIFIED_PACKAGE_LOCKS = (
    "web/package-lock.json",
    "core/server/package-lock.json",
)
UNIFIED_CARGO_BINS: Tuple[Tuple[str, str], ...] = (
    ("rs/bins/noevia-server/Cargo.toml", "noevia-server"),
    ("rs/bins/cli-runner/Cargo.toml", "cli-runner"),
    ("rs/bins/noevia-diary/Cargo.toml", "noevia-diary"),
    ("rs/bins/egress-proxy/Cargo.toml", "egress-proxy"),
)
EXPECTED_BASELINE_FILE = "release/baseline-metrics.json"


def _is_valid_release(release: str) -> bool:
    m = RELEASE_RE.match(release)
    if not m:
        return False
    month, day = int(m.group(1)), int(m.group(2))
    try:
        datetime.date(2024, month, day)  # 2024 allows Feb 29.
    except ValueError:
        return False
    return True


def _load_json(path: pathlib.Path, errors: List[str], label: str) -> Optional[dict]:
    try:
        raw = path.read_text(encoding="utf-8")
    except OSError as exc:
        errors.append(f"{label}: unreadable ({exc})")
        return None
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        errors.append(f"{label}: invalid JSON ({exc})")
        return None
    if not isinstance(data, dict):
        errors.append(f"{label}: expected JSON object")
        return None
    return data


def _read_toml_section_value(text: str, section: str, key: str) -> Optional[str]:
    current = None
    key_re = re.compile(rf"^{re.escape(key)}\s*=\s*(.+?)\s*(?:#.*)?$")
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            current = line[1:-1].strip()
            continue
        if current == section:
            m = key_re.match(line)
            if m:
                return m.group(1).strip()
    return None


def _get_workspace_cargo_version(path: pathlib.Path, errors: List[str]) -> Optional[str]:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as exc:
        errors.append(f"rs/Cargo.toml: unreadable ({exc})")
        return None
    if tomllib is not None:
        try:
            data = tomllib.loads(text)
        except Exception as exc:
            errors.append(f"rs/Cargo.toml: invalid TOML ({exc})")
            return None
        val = data.get("workspace", {}).get("package", {}).get("version")
        return val if isinstance(val, str) else None
    val = _read_toml_section_value(text, "workspace.package", "version")
    if val and len(val) >= 2 and val[0] == '"' and val[-1] == '"':
        return val[1:-1]
    return None


def _bin_uses_workspace_version(path: pathlib.Path, rel: str, errors: List[str]) -> bool:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as exc:
        errors.append(f"{rel}: unreadable ({exc})")
        return False
    if tomllib is not None:
        try:
            data = tomllib.loads(text)
        except Exception as exc:
            errors.append(f"{rel}: invalid TOML ({exc})")
            return False
        version = data.get("package", {}).get("version")
        return isinstance(version, dict) and version.get("workspace") is True
    val = _read_toml_section_value(text, "package", "version.workspace")
    if val == "true":
        return True
    inline = _read_toml_section_value(text, "package", "version")
    return bool(inline and re.match(r"^\{\s*workspace\s*=\s*true\s*\}$", inline))


def _parse_cargo_lock_packages(text: str) -> Dict[str, List[str]]:
    if tomllib is not None:
        data = tomllib.loads(text)
        versions: Dict[str, List[str]] = {}
        for pkg in data.get("package", []):
            if isinstance(pkg, dict) and isinstance(pkg.get("name"), str):
                ver = pkg.get("version")
                versions.setdefault(pkg["name"], []).append(
                    ver if isinstance(ver, str) else "<missing>"
                )
        return versions
    versions = {}
    in_pkg = False
    name: Optional[str] = None
    version: Optional[str] = None
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if line == "[[package]]":
            if in_pkg and name is not None:
                versions.setdefault(name, []).append(version if version is not None else "<missing>")
            in_pkg = True
            name = None
            version = None
            continue
        if in_pkg and line.startswith("[") and line != "[[package]]":
            if name is not None:
                versions.setdefault(name, []).append(version if version is not None else "<missing>")
            in_pkg = False
            name = None
            version = None
            continue
        if in_pkg:
            if name is None and line.startswith('name = "') and line.endswith('"'):
                name = line[len('name = "') : -1]
            elif version is None and line.startswith('version = "') and line.endswith('"'):
                version = line[len('version = "') : -1]
    if in_pkg and name is not None:
        versions.setdefault(name, []).append(version if version is not None else "<missing>")
    return versions


def check_repo(root: pathlib.Path) -> List[str]:
    errors: List[str] = []

    version_path = root / "VERSION"
    try:
        version_raw = version_path.read_text(encoding="utf-8")
    except OSError as exc:
        return [f"VERSION: unreadable ({exc})"]
    if (
        not version_raw.endswith("\n")
        or "\r" in version_raw
        or len(version_raw.splitlines()) != 1
        or version_raw[:-1] != version_raw.strip()
    ):
        errors.append("VERSION: must be a single LF-terminated line with no surrounding whitespace")
    release = version_raw.strip()
    if not _is_valid_release(release):
        errors.append(
            f"VERSION: invalid release ID {release!r} (expected V<major>-MMDD[.N] with N >= 2)"
        )

    manifest = _load_json(root / "release/version.json", errors, "release/version.json")
    semver: Optional[str] = None
    if manifest is not None:
        m_release = manifest.get("release")
        if m_release != release:
            errors.append(
                f"release/version.json: release {m_release!r} != VERSION {release!r}"
            )
        m_semver = manifest.get("semver")
        if not isinstance(m_semver, str) or not SEMVER_RE.match(m_semver):
            errors.append(f"release/version.json: invalid semver {m_semver!r}")
        else:
            semver = m_semver
        bm_file = manifest.get("baselineMetricsFile")
        if bm_file != EXPECTED_BASELINE_FILE:
            errors.append(
                f"release/version.json: baselineMetricsFile {bm_file!r} != {EXPECTED_BASELINE_FILE!r}"
            )
        components = manifest.get("components")
        if not isinstance(components, dict):
            errors.append("release/version.json: components must be a JSON object")
        else:
            for comp in REQUIRED_COMPONENTS:
                entry = components.get(comp)
                if not isinstance(entry, dict):
                    errors.append(
                        f"release/version.json: missing component {comp!r}"
                    )
                    continue
                if entry.get("release") != release:
                    errors.append(
                        f"release/version.json: components.{comp}.release "
                        f"{entry.get('release')!r} != {release!r}"
                    )
                if semver is not None and entry.get("semver") != semver:
                    errors.append(
                        f"release/version.json: components.{comp}.semver "
                        f"{entry.get('semver')!r} != {semver!r}"
                    )

    baseline_path = root / EXPECTED_BASELINE_FILE
    baseline = _load_json(baseline_path, errors, EXPECTED_BASELINE_FILE)
    if baseline is not None:
        if baseline.get("release") != release:
            errors.append(
                f"{EXPECTED_BASELINE_FILE}: release {baseline.get('release')!r} != VERSION {release!r}"
            )
        if semver is not None and baseline.get("semver") != semver:
            errors.append(
                f"{EXPECTED_BASELINE_FILE}: semver {baseline.get('semver')!r} != {semver!r}"
            )
        metrics = baseline.get("metrics")
        if not isinstance(metrics, dict):
            errors.append(f"{EXPECTED_BASELINE_FILE}: metrics must be a JSON object")
        else:
            for section in REQUIRED_METRIC_SECTIONS:
                if not isinstance(metrics.get(section), dict):
                    errors.append(
                        f"{EXPECTED_BASELINE_FILE}: missing or invalid metrics.{section}"
                    )

    if semver is None:
        return errors

    for rel in UNIFIED_PACKAGE_JSONS:
        pkg = _load_json(root / rel, errors, rel)
        if pkg is not None and pkg.get("version") != semver:
            errors.append(f"{rel}: version {pkg.get('version')!r} != {semver!r}")

    for rel in UNIFIED_PACKAGE_LOCKS:
        lock = _load_json(root / rel, errors, rel)
        if lock is not None:
            if lock.get("version") != semver:
                errors.append(f"{rel}: version {lock.get('version')!r} != {semver!r}")
            root_pkg = lock.get("packages", {}).get("") if isinstance(lock.get("packages"), dict) else None
            if not isinstance(root_pkg, dict) or root_pkg.get("version") != semver:
                got = root_pkg.get("version") if isinstance(root_pkg, dict) else None
                errors.append(f"{rel}: packages[''].version {got!r} != {semver!r}")

    ws_version = _get_workspace_cargo_version(root / "rs/Cargo.toml", errors)
    if ws_version != semver:
        errors.append(
            f"rs/Cargo.toml: [workspace.package].version {ws_version!r} != {semver!r}"
        )

    for rel, _name in UNIFIED_CARGO_BINS:
        if not _bin_uses_workspace_version(root / rel, rel, errors):
            errors.append(f"{rel}: expected version.workspace = true")

    lock_path = root / "rs/Cargo.lock"
    try:
        lock_pkgs = _parse_cargo_lock_packages(lock_path.read_text(encoding="utf-8"))
    except Exception as exc:
        errors.append(f"rs/Cargo.lock: unreadable or invalid TOML ({exc})")
    else:
        for _rel, pkg_name in UNIFIED_CARGO_BINS:
            found = lock_pkgs.get(pkg_name, [])
            if found != [semver]:
                errors.append(
                    f"rs/Cargo.lock: package {pkg_name!r} versions {found!r} != [{semver!r}]"
                )

    return errors


def _write_fixture(root: pathlib.Path, release: str = "V3-0102", semver: str = "3.0.0") -> None:
    (root / "VERSION").write_text(f"{release}\n", encoding="utf-8")
    (root / "release").mkdir(parents=True, exist_ok=True)
    components = {
        c: {"release": release, "semver": semver} for c in REQUIRED_COMPONENTS
    }
    (root / "release/version.json").write_text(
        json.dumps(
            {
                "schemaVersion": 1,
                "release": release,
                "semver": semver,
                "baselineMetricsFile": EXPECTED_BASELINE_FILE,
                "components": components,
            }
        )
        + "\n",
        encoding="utf-8",
    )
    (root / EXPECTED_BASELINE_FILE).write_text(
        json.dumps(
            {
                "schemaVersion": 1,
                "release": release,
                "semver": semver,
                "metrics": {s: {} for s in REQUIRED_METRIC_SECTIONS},
            }
        )
        + "\n",
        encoding="utf-8",
    )
    for rel in UNIFIED_PACKAGE_JSONS:
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps({"name": rel, "version": semver}) + "\n", encoding="utf-8")
    for rel in UNIFIED_PACKAGE_LOCKS:
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(
            json.dumps(
                {"name": rel, "version": semver, "packages": {"": {"version": semver}}}
            )
            + "\n",
            encoding="utf-8",
        )
    (root / "rs").mkdir(parents=True, exist_ok=True)
    (root / "rs/Cargo.toml").write_text(
        f'[workspace]\nmembers = ["bins/*"]\n\n[workspace.package]\nversion = "{semver}"\n',
        encoding="utf-8",
    )
    lock_blocks = []
    for rel, pkg_name in UNIFIED_CARGO_BINS:
        p = root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(
            f'[package]\nname = "{pkg_name}"\nversion.workspace = true\n',
            encoding="utf-8",
        )
        lock_blocks.append(f'[[package]]\nname = "{pkg_name}"\nversion = "{semver}"\n')
    (root / "rs/Cargo.lock").write_text("\n".join(lock_blocks), encoding="utf-8")


def run_self_test() -> int:
    failures: List[str] = []

    def expect_ok(label: str, mutate=None, release: str = "V3-0102") -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            _write_fixture(root, release=release)
            if mutate:
                mutate(root)
            errs = check_repo(root)
            if errs:
                failures.append(f"{label}: expected OK, got {errs}")

    def expect_fail(label: str, needle: str, mutate=None, release: str = "V3-0102") -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            _write_fixture(root, release=release)
            if mutate:
                mutate(root)
            errs = check_repo(root)
            if not errs or not any(needle in e for e in errs):
                failures.append(f"{label}: expected error containing {needle!r}, got {errs}")

    expect_ok("valid baseline", release="V3-0102")
    expect_ok("valid same-day .2", release="V3-0102.2")
    expect_ok("valid multi-digit suffix .10", release="V3-0102.10")
    expect_ok("valid multi-digit suffix .12", release="V12-1231.12")
    expect_fail("invalid month 13", "invalid release ID", release="V3-1301")
    expect_fail("invalid day Feb 30", "invalid release ID", release="V3-0230")
    expect_fail("invalid .1 suffix", "invalid release ID", release="V3-0102.1")
    expect_fail("invalid .0 suffix", "invalid release ID", release="V3-0102.0")
    expect_fail("invalid .02 suffix", "invalid release ID", release="V3-0102.02")

    def bad_pkg(root: pathlib.Path) -> None:
        p = root / "web/package.json"
        data = json.loads(p.read_text(encoding="utf-8"))
        data["version"] = "0.9.0"
        p.write_text(json.dumps(data), encoding="utf-8")

    expect_fail("mismatched web/package.json", "web/package.json", mutate=bad_pkg)

    def missing_metric(root: pathlib.Path) -> None:
        p = root / EXPECTED_BASELINE_FILE
        data = json.loads(p.read_text(encoding="utf-8"))
        del data["metrics"]["engine_tok_s"]
        p.write_text(json.dumps(data), encoding="utf-8")

    expect_fail("missing metric section", "engine_tok_s", mutate=missing_metric)

    def bad_lock(root: pathlib.Path) -> None:
        p = root / "rs/Cargo.lock"
        p.write_text(
            p.read_text(encoding="utf-8").replace('name = "noevia-server"\nversion = "3.0.0"', 'name = "noevia-server"\nversion = "0.1.0"'),
            encoding="utf-8",
        )

    expect_fail("mismatched Cargo.lock version", "noevia-server", mutate=bad_lock)

    def bad_bin_toml(root: pathlib.Path) -> None:
        p = root / "rs/bins/egress-proxy/Cargo.toml"
        p.write_text('[package]\nname = "egress-proxy"\nversion = "3.0.0"\n', encoding="utf-8")

    expect_fail("hardcoded bin version", "version.workspace = true", mutate=bad_bin_toml)

    def trailing_nl_semver(root: pathlib.Path) -> None:
        p = root / "release/version.json"
        data = json.loads(p.read_text(encoding="utf-8"))
        data["semver"] = "3.0.0\n"
        p.write_text(json.dumps(data), encoding="utf-8")

    expect_fail("semver trailing newline rejected", "invalid semver", mutate=trailing_nl_semver)

    def ws_version(root: pathlib.Path) -> None:
        (root / "VERSION").write_text(" V3-0102 \n", encoding="utf-8")

    expect_fail("VERSION surrounding whitespace rejected", "single LF-terminated line", mutate=ws_version)

    if failures:
        for f in failures:
            print(f"FAIL: {f}", file=sys.stderr)
        return 1
    print("check-version self-test: 15/15 passed")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--root",
        type=pathlib.Path,
        default=pathlib.Path(__file__).resolve().parent.parent,
        help="Repository root to verify (defaults to parent of tools/)",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run built-in unit checks against synthetic fixtures",
    )
    args = parser.parse_args()

    if args.self_test:
        return run_self_test()

    errors = check_repo(args.root)
    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1
    release = (args.root / "VERSION").read_text(encoding="utf-8").strip()
    semver = json.loads((args.root / "release/version.json").read_text(encoding="utf-8"))["semver"]
    print(f"check-version: OK (release={release}, semver={semver})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
