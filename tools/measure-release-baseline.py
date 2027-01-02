#!/usr/bin/env python3
"""Deterministic V<major>-MMDD[.N] baseline validator, delta calculator, and release-notes renderer.

Supports three composable modes (Python 3 standard library only):
  --check                  Validate VERSION, release/version.json,
                           release/baseline-metrics.json, and optional
                           web/package.json["noeviaRelease"].
  --compare PREV CURR      Compute deterministic numeric deltas and percentage
                           changes across the five mandatory metric groups.
                           Safely preserves null / "unmeasured" / missing values
                           without guessing or fabricating numbers.
  --render-notes           Render clean, plain-English Markdown release notes
                           for public GitHub Releases (optionally including a
                           --compare delta table). Fails closed before emitting
                           any output if a denylist token, private network/host
                           detail, secret pattern, or private storage reference
                           is detected.
"""
from __future__ import annotations

import argparse
import datetime
import importlib.util
import json
import math
import os
import pathlib
import re
import sys
from typing import Any, Dict, List, Optional, Set, Tuple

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
SECTION_TITLES = {
    "tests": "Tests",
    "startup_and_reply_speed": "Startup & Reply Speed",
    "context_used": "Context Used",
    "size": "Artifact Sizes",
    "engine_tok_s": "Engine Throughput",
}
METADATA_KEYS = frozenset(
    {
        "note",
        "notes",
        "unit",
        "engine_repository",
        "engine_commit",
        "source",
        "hardware",
    }
)
EXPECTED_BASELINE_FILE = "release/baseline-metrics.json"
DEFAULT_DENYLIST = "~/.config/noevia/private-hosts.txt"
UNMEASURED_SENTINEL = "unmeasured"

# Built from parts so this source file contains no literal credential prefixes or private paths.
_SECRET_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    (
        "private-key",
        re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----"),
    ),
    (
        "token-prefix",
        re.compile(
            r"(?<![A-Za-z0-9_])(?:"
            + "|".join(
                [
                    "gh" + "p_[A-Za-z0-9]{20,}",
                    "gh" + "o_[A-Za-z0-9]{20,}",
                    "gh" + "u_[A-Za-z0-9]{20,}",
                    "gh" + "s_[A-Za-z0-9]{20,}",
                    "gh" + "r_[A-Za-z0-9]{20,}",
                    "github_" + "pat_[A-Za-z0-9_]{20,}",
                    "sk" + "-[A-Za-z0-9_-]{20,}",
                    "xox" + "[baprs]-[A-Za-z0-9-]{10,}",
                    "AK" + "IA[0-9A-Z]{16}",
                ]
            )
            + r")(?![A-Za-z0-9_])"
        ),
    ),
    (
        "bearer-auth",
        re.compile(r"\bBearer\s+[A-Za-z0-9._~+/=-]{16,}"),
    ),
    (
        "url-credentials",
        re.compile(r"[a-zA-Z][a-zA-Z0-9+.-]*://[^\s/@:]+:[^\s/@]+@"),
    ),
    (
        "credential-assignment",
        re.compile(
            r"(?i)['\"]?\b(?:password|passwd|api_?key|secret_?key|access_?token|client_?secret)['\"]?\s*[:=]\s*['\"]?[^\s'\",;]{6,}"
        ),
    ),
)

_DIARY_WORD_RE = re.compile(r"(?i)diar(?:y|ies)")
_NOEVIA_DIARY_CRATE_RE = re.compile(
    r"(?i)(?<![A-Za-z0-9_/-])" + "noevia-" + "diary" + r"(?![A-Za-z0-9_/-])"
)

_PRIVATE_PATTERNS: Tuple[Tuple[str, re.Pattern[str]], ...] = (
    (
        "private-diary-path",
        re.compile(
            r"(?i)(?:"
            + "|".join(
                [
                    r"/var/lib/" + "noevia-diary",
                    r"/var/lib/" + "diaryro",
                    "cowork/state/" + "diary",
                    r"Notes to " + "check",
                ]
            )
            + r")"
        ),
    ),
    (
        "novie-private",
        re.compile(
            r"(?i)(?:"
            + "|".join(
                [
                    "novie(?:[-_/\\s]+|'s\\s+)" + "home",
                    "novie(?:[-_/\\s]+|'s\\s+)" + "memory",
                    "novie(?:[-_/\\s]+|'s\\s+)" + "dreams?",
                    "novie[-_/\\s]+" + "private",
                    "OpenCloud[-_/\\s]+" + "Drive",
                ]
            )
            + r")"
        ),
    ),
)


class BaselineError(Exception):
    """Raised when validation, comparison, or rendering fails closed."""


def _is_number(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def is_valid_release(release: str) -> bool:
    """Return True iff release matches V<major>-MMDD[.N] (N >= 2) with a valid calendar date."""
    if not isinstance(release, str):
        return False
    m = RELEASE_RE.match(release)
    if not m:
        return False
    month, day = int(m.group(1)), int(m.group(2))
    try:
        datetime.date(2024, month, day)  # Leap year allows Feb 29.
    except ValueError:
        return False
    return True


def _reject_json_constant(token: str) -> Any:
    raise BaselineError(f"non-standard JSON numeric constant rejected: {token}")


def _reject_duplicate_keys(pairs: List[Tuple[str, Any]]) -> dict:
    obj: Dict[str, Any] = {}
    for key, value in pairs:
        if key in obj:
            raise BaselineError(f"duplicate JSON key rejected: {key!r}")
        obj[key] = value
    return obj


def load_json_strict(path: pathlib.Path, label: str) -> dict:
    """Load a JSON object strictly, rejecting NaN, Infinity, -Infinity, and duplicate keys."""
    try:
        raw = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        raise BaselineError(f"{label}: unreadable ({exc})") from exc
    try:
        data = json.loads(
            raw,
            parse_constant=_reject_json_constant,
            object_pairs_hook=_reject_duplicate_keys,
        )
    except BaselineError as exc:
        raise BaselineError(f"{label}: {exc}") from exc
    except json.JSONDecodeError as exc:
        raise BaselineError(f"{label}: invalid JSON ({exc})") from exc
    if not isinstance(data, dict):
        raise BaselineError(f"{label}: expected JSON object")
    return data


def _validate_metric_node(node: Any, path_label: str, errors: List[str]) -> None:
    if isinstance(node, dict):
        for key, value in node.items():
            child_label = f"{path_label}.{key}"
            if isinstance(key, str) and key in METADATA_KEYS:
                if value is not None and not isinstance(value, str):
                    errors.append(f"{child_label}: metadata field must be a string or null")
                continue
            _validate_metric_node(value, child_label, errors)
        return
    if node is None:
        return
    if isinstance(node, bool):
        errors.append(f"{path_label}: boolean is not a valid metric value")
        return
    if _is_number(node):
        if isinstance(node, float) and not math.isfinite(node):
            errors.append(f"{path_label}: non-finite numeric value rejected")
            return
        if node < 0:
            errors.append(f"{path_label}: negative value rejected ({node})")
        return
    if isinstance(node, str):
        if node == UNMEASURED_SENTINEL:
            return
        errors.append(
            f"{path_label}: invalid string value {node!r} (expected number, null, or {UNMEASURED_SENTINEL!r})"
        )
        return
    errors.append(f"{path_label}: unsupported metric value type {type(node).__name__}")


def validate_baseline_data(data: dict, label: str = EXPECTED_BASELINE_FILE) -> List[str]:
    """Validate structure, release ID, mandatory sections, and numeric sanity of a baseline snapshot."""
    errors: List[str] = []
    if "schemaVersion" in data:
        sv = data["schemaVersion"]
        if isinstance(sv, bool) or sv != 1:
            errors.append(f"{label}: unsupported schemaVersion {sv!r} (expected 1)")

    release = data.get("release")
    if not isinstance(release, str) or not is_valid_release(release):
        errors.append(
            f"{label}: invalid release ID {release!r} (expected V<major>-MMDD[.N] with N >= 2)"
        )

    if "semver" in data:
        semver = data.get("semver")
        if not isinstance(semver, str) or not SEMVER_RE.match(semver):
            errors.append(f"{label}: invalid semver {semver!r}")

    metrics = data.get("metrics")
    if not isinstance(metrics, dict):
        errors.append(f"{label}: metrics must be a JSON object")
        return errors

    for section in REQUIRED_METRIC_SECTIONS:
        sec_val = metrics.get(section)
        if not isinstance(sec_val, dict):
            errors.append(f"{label}: missing or invalid metrics.{section}")
            continue
        _validate_metric_node(sec_val, f"{label}: metrics.{section}", errors)
    return errors


def check_repo(
    root: pathlib.Path,
    version_path: Optional[pathlib.Path] = None,
    manifest_path: Optional[pathlib.Path] = None,
    baseline_path: Optional[pathlib.Path] = None,
    web_package_path: Optional[pathlib.Path] = None,
) -> List[str]:
    """Validate VERSION, release/version.json, release/baseline-metrics.json, and optional web/package.json."""
    errors: List[str] = []
    v_path = version_path or (root / "VERSION")
    m_path = manifest_path or (root / "release/version.json")
    b_path = baseline_path or (root / EXPECTED_BASELINE_FILE)
    w_path = web_package_path or (root / "web/package.json")

    try:
        version_raw = v_path.read_bytes().decode("utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        return [f"VERSION: unreadable ({exc})"]

    if (
        not version_raw.endswith("\n")
        or "\r" in version_raw
        or len(version_raw.splitlines()) != 1
        or version_raw[:-1] != version_raw.strip()
    ):
        errors.append("VERSION: must be a single LF-terminated line with no surrounding whitespace")

    release = version_raw.strip()
    if not is_valid_release(release):
        errors.append(
            f"VERSION: invalid release ID {release!r} (expected V<major>-MMDD[.N] with N >= 2)"
        )

    manifest: Optional[dict] = None
    try:
        manifest = load_json_strict(m_path, "release/version.json")
    except BaselineError as exc:
        errors.append(str(exc))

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
        if baseline_path is None and bm_file != EXPECTED_BASELINE_FILE:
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
                    errors.append(f"release/version.json: missing component {comp!r}")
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

    baseline: Optional[dict] = None
    try:
        baseline = load_json_strict(b_path, EXPECTED_BASELINE_FILE)
    except BaselineError as exc:
        errors.append(str(exc))

    if baseline is not None:
        errors.extend(validate_baseline_data(baseline, EXPECTED_BASELINE_FILE))
        if baseline.get("release") != release:
            errors.append(
                f"{EXPECTED_BASELINE_FILE}: release {baseline.get('release')!r} != VERSION {release!r}"
            )
        if semver is not None and baseline.get("semver") != semver:
            errors.append(
                f"{EXPECTED_BASELINE_FILE}: semver {baseline.get('semver')!r} != {semver!r}"
            )

    if web_package_path is not None and not w_path.exists():
        errors.append(f"web/package.json: override file does not exist ({w_path})")
    elif w_path.exists():
        try:
            web_pkg = load_json_strict(w_path, "web/package.json")
        except BaselineError as exc:
            errors.append(str(exc))
        else:
            if "noeviaRelease" in web_pkg:
                web_rel = web_pkg.get("noeviaRelease")
                if not isinstance(web_rel, str) or web_rel != release:
                    errors.append(
                        f"web/package.json: noeviaRelease {web_rel!r} != VERSION {release!r}"
                    )

    return errors


def _flatten_metrics(section: dict, prefix: str = "") -> Dict[str, Any]:
    out: Dict[str, Any] = {}
    for key in sorted(section.keys()):
        if key in METADATA_KEYS:
            continue
        value = section[key]
        full_key = f"{prefix}.{key}" if prefix else key
        if isinstance(value, dict):
            out.update(_flatten_metrics(value, full_key))
        else:
            out[full_key] = value
    return out


def _is_missing_or_unmeasured(value: Any, present: bool) -> bool:
    return (not present) or value is None or value == UNMEASURED_SENTINEL


def _compute_numeric_delta(prev_val: int | float, curr_val: int | float) -> Tuple[int | float, Optional[float]]:
    try:
        prev_f = float(prev_val)
        curr_f = float(curr_val)
    except OverflowError as exc:
        raise BaselineError("numeric value overflowed float range during delta calculation") from exc
    if not math.isfinite(prev_f) or not math.isfinite(curr_f):
        raise BaselineError("non-finite numeric value encountered during delta calculation")
    if isinstance(prev_val, int) and isinstance(curr_val, int):
        delta: int | float = curr_val - prev_val
    else:
        raw_delta = curr_f - prev_f
        if not math.isfinite(raw_delta):
            raise BaselineError("delta overflow produced non-finite value")
        delta = round(raw_delta, 6) if abs(raw_delta) >= 1e-6 or raw_delta == 0 else raw_delta
    if isinstance(delta, float) and not math.isfinite(delta):
        raise BaselineError("delta overflow produced non-finite value")
    if prev_val == 0:
        pct_change: Optional[float] = None
    else:
        pct = ((curr_f - prev_f) / prev_f) * 100.0
        if not math.isfinite(pct):
            raise BaselineError("percentage change overflow produced non-finite value")
        pct_change = round(pct, 2)
    return delta, pct_change


def compare_baselines(prev_data: dict, curr_data: dict) -> dict:
    """Compute exact numeric deltas and percentage changes across all five metric groups."""
    errors = validate_baseline_data(prev_data, "prev") + validate_baseline_data(curr_data, "curr")
    if errors:
        raise BaselineError("; ".join(errors))

    groups: Dict[str, Dict[str, dict]] = {}
    for section in REQUIRED_METRIC_SECTIONS:
        prev_flat = _flatten_metrics(prev_data["metrics"][section])
        curr_flat = _flatten_metrics(curr_data["metrics"][section])
        all_keys = sorted(set(prev_flat.keys()) | set(curr_flat.keys()))
        entries: Dict[str, dict] = {}
        for key in all_keys:
            in_prev = key in prev_flat
            in_curr = key in curr_flat
            prev_val = prev_flat.get(key)
            curr_val = curr_flat.get(key)
            prev_missing = _is_missing_or_unmeasured(prev_val, in_prev)
            curr_missing = _is_missing_or_unmeasured(curr_val, in_curr)
            if prev_missing and curr_missing:
                entries[key] = {
                    "previous": prev_val if in_prev else None,
                    "current": curr_val if in_curr else None,
                    "delta": None,
                    "pct_change": None,
                    "status": "unmeasured",
                }
            elif prev_missing and not curr_missing:
                entries[key] = {
                    "previous": prev_val if in_prev else None,
                    "current": curr_val,
                    "delta": None,
                    "pct_change": None,
                    "status": "added",
                }
            elif not prev_missing and curr_missing:
                entries[key] = {
                    "previous": prev_val,
                    "current": curr_val if in_curr else None,
                    "delta": None,
                    "pct_change": None,
                    "status": "missing",
                }
            else:
                delta, pct_change = _compute_numeric_delta(prev_val, curr_val)
                entries[key] = {
                    "previous": prev_val,
                    "current": curr_val,
                    "delta": delta,
                    "pct_change": pct_change,
                    "status": "measured",
                }
        groups[section] = entries

    return {
        "schemaVersion": 1,
        "previousRelease": prev_data["release"],
        "currentRelease": curr_data["release"],
        "groups": groups,
    }


def _format_number(value: Any) -> str:
    if value is None or value == UNMEASURED_SENTINEL:
        return UNMEASURED_SENTINEL
    if isinstance(value, int) and not isinstance(value, bool):
        return f"{value:,}"
    if isinstance(value, float):
        if value.is_integer():
            return f"{int(value):,}"
        return f"{value:,.6f}".rstrip("0").rstrip(".")
    return str(value)


def _format_delta(value: Any) -> str:
    if value is None:
        return "n/a"
    if isinstance(value, int) and not isinstance(value, bool):
        return f"{value:+,}"
    if isinstance(value, float):
        text = f"{value:+,.6f}".rstrip("0").rstrip(".")
        return "+0" if text in ("-0", "+0") else text
    return str(value)


def _format_pct(value: Optional[float]) -> str:
    if value is None:
        return "n/a"
    return f"{value:+.2f}%"


def _format_bytes(value: Any) -> str:
    if value is None or value == UNMEASURED_SENTINEL:
        return UNMEASURED_SENTINEL
    if not _is_number(value):
        return str(value)
    num = float(value)
    if num >= 1024 * 1024:
        return f"{int(num):,} B ({num / (1024 * 1024):.2f} MiB)"
    if num >= 1024:
        return f"{int(num):,} B ({num / 1024:.2f} KiB)"
    return f"{int(num):,} B"


def _humanize_key(key: str) -> str:
    return key.replace("_", " ").replace(".", " / ")


def _escape_md_cell(text: str) -> str:
    return text.replace("\r", " ").replace("\n", " ").replace("|", "\\|")


def render_delta_markdown(comparison: dict) -> str:
    """Render a release-over-release delta dictionary as Markdown tables."""
    lines: List[str] = [
        f"## Release-over-Release Deltas ({comparison['previousRelease']} -> {comparison['currentRelease']})",
        "",
    ]
    for section in REQUIRED_METRIC_SECTIONS:
        lines.append(f"### {SECTION_TITLES[section]}")
        lines.append("")
        lines.append("| Metric | Previous | Current | Delta | Change | Status |")
        lines.append("| --- | ---: | ---: | ---: | ---: | --- |")
        entries = comparison["groups"].get(section, {})
        for key, item in entries.items():
            lines.append(
                "| "
                + " | ".join(
                    [
                        _escape_md_cell(key),
                        _escape_md_cell(_format_number(item["previous"])),
                        _escape_md_cell(_format_number(item["current"])),
                        _escape_md_cell(_format_delta(item["delta"])),
                        _escape_md_cell(_format_pct(item["pct_change"])),
                        _escape_md_cell(str(item["status"])),
                    ]
                )
                + " |"
            )
        lines.append("")
    return "\n".join(lines).rstrip() + "\n"


def _render_notes_lines(section: dict) -> List[str]:
    out: List[str] = []
    for note_key in ("note", "notes"):
        val = section.get(note_key)
        if isinstance(val, str) and val.strip():
            out.extend(["", f"Note: {val.strip()}"])
    return out


def _render_tests_section(section: dict) -> List[str]:
    lines = ["### Tests", ""]
    nested_keys = sorted(k for k in section.keys() if isinstance(section[k], dict))
    scalar_keys = sorted(
        k for k in section.keys() if k not in METADATA_KEYS and not isinstance(section[k], dict)
    )
    if nested_keys:
        lines.append("| Suite | Details |")
        lines.append("| --- | --- |")
        for suite in nested_keys:
            flat_info = _flatten_metrics(section[suite])
            parts = [f"{k}={_format_number(flat_info[k])}" for k in sorted(flat_info.keys())]
            lines.append(
                f"| {_escape_md_cell(suite)} | {_escape_md_cell(', '.join(parts) if parts else UNMEASURED_SENTINEL)} |"
            )
    if scalar_keys:
        if nested_keys:
            lines.append("")
        lines.append("| Metric | Value |")
        lines.append("| --- | ---: |")
        for k in scalar_keys:
            lines.append(f"| {_escape_md_cell(k)} | {_escape_md_cell(_format_number(section[k]))} |")
    lines.extend(_render_notes_lines(section))
    lines.append("")
    return lines


def _render_kv_section(section_name: str, section: dict) -> List[str]:
    lines = [f"### {SECTION_TITLES[section_name]}", ""]
    lines.append("| Metric | Value |")
    lines.append("| --- | ---: |")
    unit = section.get("unit") if isinstance(section.get("unit"), str) else ""
    flat = _flatten_metrics(section)
    for k, v in flat.items():
        if section_name == "size" and k.endswith("_bytes"):
            formatted = _format_bytes(v)
        elif section_name == "startup_and_reply_speed" and k.endswith("_ms") and _is_number(v):
            formatted = f"{_format_number(v)} ms"
        elif section_name == "context_used" and k.endswith("_tokens") and _is_number(v):
            formatted = f"{_format_number(v)} tokens"
        elif section_name == "engine_tok_s" and unit and _is_number(v):
            formatted = f"{_format_number(v)} {unit}"
        else:
            formatted = _format_number(v)
        lines.append(f"| {_escape_md_cell(_humanize_key(k))} | {_escape_md_cell(formatted)} |")
    meta_bits = []
    for meta_key, label in (
        ("engine_repository", "Engine repository"),
        ("engine_commit", "Engine commit"),
        ("hardware", "Hardware"),
        ("source", "Source"),
    ):
        val = section.get(meta_key)
        if isinstance(val, str) and val.strip():
            meta_bits.append(f"{label}: `{val.strip()}`")
    if meta_bits:
        lines.extend(["", " | ".join(meta_bits)])
    lines.extend(_render_notes_lines(section))
    lines.append("")
    return lines


def render_release_notes(
    manifest: dict,
    baseline: dict,
    comparison: Optional[dict] = None,
) -> str:
    """Render public GitHub Release notes Markdown from manifest, baseline, and optional comparison."""
    errors = validate_baseline_data(baseline, EXPECTED_BASELINE_FILE)
    if errors:
        raise BaselineError("; ".join(errors))

    release = manifest.get("release")
    if not isinstance(release, str) or not is_valid_release(release):
        raise BaselineError(f"release/version.json: invalid release ID {release!r}")
    if baseline.get("release") != release:
        raise BaselineError(
            f"{EXPECTED_BASELINE_FILE}: release {baseline.get('release')!r} != {release!r}"
        )

    semver = manifest.get("semver")
    if not isinstance(semver, str) or not SEMVER_RE.match(semver):
        raise BaselineError(f"release/version.json: invalid semver {semver!r}")
    if "semver" in baseline and baseline.get("semver") != semver:
        raise BaselineError(
            f"{EXPECTED_BASELINE_FILE}: semver {baseline.get('semver')!r} != {semver!r}"
        )

    lines: List[str] = [f"# Noevia {release} ({semver})", ""]

    summary_parts = []
    recorded_date = baseline.get("recordedDate")
    if isinstance(recorded_date, str) and recorded_date.strip():
        summary_parts.append(f"Recorded: {recorded_date.strip()}")
    status = baseline.get("status")
    if isinstance(status, str) and status.strip():
        summary_parts.append(f"Snapshot status: {status.strip()}")
    if summary_parts:
        lines.extend([" | ".join(summary_parts), ""])

    components = manifest.get("components")
    if isinstance(components, dict) and components:
        lines.extend(["## Components", ""])
        lines.append("| Component | Release | SemVer | Reference |")
        lines.append("| --- | --- | --- | --- |")
        for comp in sorted(components.keys()):
            entry = components.get(comp)
            if not isinstance(entry, dict):
                continue
            ref_parts = []
            if isinstance(entry.get("repository"), str) and entry["repository"].strip():
                ref_parts.append(entry["repository"].strip())
            elif isinstance(entry.get("upstream"), str) and entry["upstream"].strip():
                ref_parts.append(entry["upstream"].strip())
            if isinstance(entry.get("commit"), str) and entry["commit"].strip():
                ref_parts.append(entry["commit"].strip()[:12])
            elif isinstance(entry.get("baseCommit"), str) and entry["baseCommit"].strip():
                ref_parts.append(entry["baseCommit"].strip()[:12])
            elif isinstance(entry.get("pin"), str) and entry["pin"].strip():
                ref_parts.append(entry["pin"].strip()[:12])
            ref_text = " @ ".join(ref_parts) if ref_parts else "-"
            lines.append(
                "| "
                + " | ".join(
                    [
                        _escape_md_cell(comp),
                        _escape_md_cell(str(entry.get("release", "-"))),
                        _escape_md_cell(str(entry.get("semver", "-"))),
                        _escape_md_cell(ref_text),
                    ]
                )
                + " |"
            )
        lines.append("")

    lines.extend(["## Baseline Measurements", ""])
    metrics = baseline["metrics"]
    lines.extend(_render_tests_section(metrics["tests"]))
    for sec in ("startup_and_reply_speed", "context_used", "size", "engine_tok_s"):
        lines.extend(_render_kv_section(sec, metrics[sec]))

    if comparison is not None:
        if comparison.get("currentRelease") != release:
            raise BaselineError(
                f"comparison currentRelease {comparison.get('currentRelease')!r} != release {release!r}"
            )
        lines.append(render_delta_markdown(comparison).rstrip())
        lines.append("")

    return "\n".join(lines).rstrip() + "\n"


def _load_denylist_regex(explicit: Optional[str], require: bool) -> Optional[re.Pattern[str]]:
    """Load private denylist entries from file or env; fail closed on invalid explicit sources."""
    names: Optional[List[str]] = None
    candidates: List[Tuple[str, bool]] = []
    if explicit:
        candidates.append((explicit, True))
    if os.environ.get("HOST_DENYLIST_FILE"):
        candidates.append((os.environ["HOST_DENYLIST_FILE"], True))
    candidates.append((DEFAULT_DENYLIST, False))

    for raw_path, must_exist in candidates:
        expanded = os.path.expanduser(raw_path)
        if os.path.isfile(expanded):
            try:
                text = pathlib.Path(expanded).read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError) as exc:
                raise BaselineError("cannot read private denylist file") from exc
            names = [s.strip() for s in text.splitlines() if s.strip() and not s.strip().startswith("#")]
            if not names:
                raise BaselineError("private denylist file has no usable entries")
            break
        if must_exist:
            raise BaselineError("configured private denylist file does not exist")

    if names is None and os.environ.get("HOST_DENYLIST", "").strip():
        names = [
            s.strip()
            for s in os.environ["HOST_DENYLIST"].splitlines()
            if s.strip() and not s.strip().startswith("#")
        ]
        if not names:
            raise BaselineError("HOST_DENYLIST has no usable entries")

    if names is None:
        if require:
            raise BaselineError("a private denylist is required but not available")
        sys.stderr.write("measure-release-baseline: WARNING no private denylist found; generic rules only\n")
        return None

    for entry in names:
        if len(entry) < 3 or not re.fullmatch(r"[\x21-\x7e]+", entry):
            raise BaselineError("private denylist contains an invalid entry")
    names.sort(key=len, reverse=True)
    return re.compile(
        r"(?<![A-Za-z0-9_])(?:" + "|".join(re.escape(n) for n in names) + r")(?![A-Za-z0-9_])",
        re.I,
    )


def _load_host_hygiene_scanner(deny_rx: Optional[re.Pattern[str]]) -> Any:
    scan_path = pathlib.Path(__file__).resolve().parent / "host-hygiene" / "scan.py"
    if not scan_path.is_file():
        raise BaselineError("host-hygiene scanner unavailable; refusing to emit public release notes")
    spec = importlib.util.spec_from_file_location("_noevia_host_hygiene_scan", scan_path)
    if spec is None or spec.loader is None:
        raise BaselineError("host-hygiene scanner could not be loaded; refusing to emit public release notes")
    module = importlib.util.module_from_spec(spec)
    try:
        spec.loader.exec_module(module)
    except Exception as exc:
        raise BaselineError(
            f"host-hygiene scanner failed to load ({type(exc).__name__}); refusing to emit public release notes"
        ) from exc
    return module.Scanner(deny_rx, [])


def scan_public_text(
    text: str,
    denylist_file: Optional[str] = None,
    require_denylist: bool = False,
) -> List[Tuple[int, str]]:
    """Return list of (line_number, rule_id) for any leak detected in public release text."""
    require = require_denylist or os.environ.get("HOST_HYGIENE_REQUIRE") == "1"
    deny_rx = _load_denylist_regex(denylist_file, require)
    hh_scanner = _load_host_hygiene_scanner(deny_rx)

    findings: List[Tuple[int, str]] = []
    for lineno, line in enumerate(text.splitlines(), 1):
        seen_rules: Set[str] = set()
        for rule, _tok in hh_scanner.hits(line):
            if rule not in seen_rules:
                seen_rules.add(rule)
                findings.append((lineno, rule))
        for rule, pattern in _SECRET_PATTERNS:
            if rule not in seen_rules and pattern.search(line):
                seen_rules.add(rule)
                findings.append((lineno, rule))
        for rule, pattern in _PRIVATE_PATTERNS:
            if rule not in seen_rules and pattern.search(line):
                seen_rules.add(rule)
                findings.append((lineno, rule))
        sanitized = _NOEVIA_DIARY_CRATE_RE.sub("", line)
        if "diary-token" not in seen_rules and _DIARY_WORD_RE.search(sanitized):
            seen_rules.add("diary-token")
            findings.append((lineno, "diary-token"))
    return findings


def _write_output(text: str, output_path: Optional[pathlib.Path]) -> None:
    if output_path is None:
        sys.stdout.write(text)
    else:
        output_path.write_text(text, encoding="utf-8")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Validate V<major>-MMDD[.N] baselines, calculate deltas, and render public release notes."
    )
    parser.add_argument(
        "--root",
        type=pathlib.Path,
        default=pathlib.Path(__file__).resolve().parent.parent,
        help="Repository root (defaults to parent of tools/).",
    )
    parser.add_argument("--version-file", type=pathlib.Path, help="Override VERSION file path.")
    parser.add_argument("--manifest", type=pathlib.Path, help="Override release/version.json path.")
    parser.add_argument(
        "--baseline", type=pathlib.Path, help="Override release/baseline-metrics.json path."
    )
    parser.add_argument(
        "--web-package", type=pathlib.Path, help="Override web/package.json path."
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Validate VERSION, manifest, baseline metrics, and optional web/package.json['noeviaRelease'].",
    )
    parser.add_argument(
        "--compare",
        nargs=2,
        metavar=("PREV_JSON", "CURR_JSON"),
        type=pathlib.Path,
        help="Compare two baseline-metrics.json snapshots.",
    )
    parser.add_argument(
        "--render-notes",
        action="store_true",
        help="Render public GitHub Release notes Markdown (guarded against leaks).",
    )
    parser.add_argument(
        "--format",
        choices=("json", "markdown"),
        default="json",
        help="Output format for standalone --compare (default: json).",
    )
    parser.add_argument(
        "--denylist-file",
        help="Private denylist file path for --render-notes leak checks.",
    )
    parser.add_argument(
        "--require-denylist",
        action="store_true",
        help="Fail closed if no private denylist source is available for --render-notes.",
    )
    parser.add_argument(
        "--output",
        type=pathlib.Path,
        help="Write rendered output to this file instead of stdout (only after checks pass).",
    )
    args = parser.parse_args(argv)

    if not (args.check or args.compare or args.render_notes):
        parser.error("specify at least one of --check, --compare, or --render-notes")

    try:
        if args.check:
            errors = check_repo(
                args.root,
                version_path=args.version_file,
                manifest_path=args.manifest,
                baseline_path=args.baseline,
                web_package_path=args.web_package,
            )
            if errors:
                for err in errors:
                    print(f"ERROR: {err}", file=sys.stderr)
                return 1
            if not args.compare and not args.render_notes:
                v_path = args.version_file or (args.root / "VERSION")
                release = v_path.read_text(encoding="utf-8").strip()
                print(f"measure-release-baseline: OK (release={release})")

        comparison: Optional[dict] = None
        if args.compare is not None:
            prev_path, curr_path = args.compare
            prev_data = load_json_strict(prev_path, str(prev_path))
            curr_data = load_json_strict(curr_path, str(curr_path))
            comparison = compare_baselines(prev_data, curr_data)
            if not args.render_notes:
                if args.format == "markdown":
                    _write_output(render_delta_markdown(comparison), args.output)
                else:
                    _write_output(json.dumps(comparison, indent=2) + "\n", args.output)

        if args.render_notes:
            m_path = args.manifest or (args.root / "release/version.json")
            b_path = args.baseline or (args.root / EXPECTED_BASELINE_FILE)
            m_label = str(args.manifest) if args.manifest else "release/version.json"
            b_label = str(args.baseline) if args.baseline else EXPECTED_BASELINE_FILE
            manifest = load_json_strict(m_path, m_label)
            baseline = load_json_strict(b_path, b_label)
            notes = render_release_notes(manifest, baseline, comparison=comparison)
            findings = scan_public_text(
                notes,
                denylist_file=args.denylist_file,
                require_denylist=args.require_denylist,
            )
            if findings:
                for lineno, rule in findings:
                    print(
                        f"ERROR: public release notes blocked at line {lineno} (rule={rule})",
                        file=sys.stderr,
                    )
                return 1
            _write_output(notes, args.output)

    except BaselineError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
