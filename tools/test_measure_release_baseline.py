#!/usr/bin/env python3
"""Unit tests for tools/measure-release-baseline.py.

Every synthetic private-looking token, hostname, IP address, home path, and
credential-like string is constructed dynamically from parts so this test file
contains no literal private network details or secrets.
"""
from __future__ import annotations

import copy
import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

TOOLS_DIR = pathlib.Path(__file__).resolve().parent
REPO_ROOT = TOOLS_DIR.parent
TOOL_PATH = TOOLS_DIR / "measure-release-baseline.py"

_spec = importlib.util.spec_from_file_location("measure_release_baseline", TOOL_PATH)
assert _spec is not None and _spec.loader is not None
mrb = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(mrb)


def _ip(*octets: int) -> str:
    return ".".join(str(o) for o in octets)


def _host(label: str, suffix: str) -> str:
    return label + "." + suffix


def _home_path(user: str) -> str:
    return "/" + "Users" + "/" + user + "/notes"


def _fake_token() -> str:
    return "gh" + "p_" + ("A1b2C3d4E5" * 3)


def _make_manifest(release: str = "V3-0102", semver: str = "3.0.0") -> dict:
    return {
        "schemaVersion": 1,
        "release": release,
        "semver": semver,
        "baselineMetricsFile": "release/baseline-metrics.json",
        "components": {
            c: {"release": release, "semver": semver}
            for c in mrb.REQUIRED_COMPONENTS
        },
    }


def _make_baseline(release: str = "V3-0102", semver: str = "3.0.0") -> dict:
    return {
        "schemaVersion": 1,
        "release": release,
        "semver": semver,
        "recordedDate": "2027-01-02",
        "status": "baseline-snapshot",
        "metrics": {
            "tests": {
                "rust": {"passed": 100, "failed": 0, "ignored": 2},
                "web_kit": {"suites_passed": 10, "suites_total": 10, "passed": 50, "failed": 0},
            },
            "startup_and_reply_speed": {
                "server_boot_ready_ms": None,
                "first_token_latency_ms": "unmeasured",
                "reference_reply_ms": 1200,
                "note": "Reference measurement snapshot.",
            },
            "context_used": {
                "acp_tool_context_trim_tokens": None,
                "target_window_tokens": 87400,
            },
            "size": {
                "web_dist_bytes": 1048576,
                "kit_tar_bytes": None,
            },
            "engine_tok_s": {
                "solo_steady_state_decode_min": 45.9,
                "solo_steady_state_decode_max": 49.6,
                "decode_at_87_4k_ctx": 40.9,
                "unit": "tok/s",
                "engine_repository": "sbstndalton/llama-fork-thing",
                "engine_commit": "0123456789abcdef",
            },
        },
    }


def _write_repo_fixture(
    root: pathlib.Path,
    version_text: str = "V3-0102\n",
    release: str = "V3-0102",
    semver: str = "3.0.0",
    web_pkg: dict | None = None,
    manifest: dict | None = None,
    baseline: dict | None = None,
) -> None:
    (root / "VERSION").write_text(version_text, encoding="utf-8")
    (root / "release").mkdir(parents=True, exist_ok=True)
    (root / "release/version.json").write_text(
        json.dumps(manifest if manifest is not None else _make_manifest(release, semver)),
        encoding="utf-8",
    )
    (root / "release/baseline-metrics.json").write_text(
        json.dumps(baseline if baseline is not None else _make_baseline(release, semver)),
        encoding="utf-8",
    )
    if web_pkg is not None:
        (root / "web").mkdir(parents=True, exist_ok=True)
        (root / "web/package.json").write_text(json.dumps(web_pkg), encoding="utf-8")


class ReleaseTagValidationTests(unittest.TestCase):
    def test_valid_release_tags(self) -> None:
        for tag in (
            "V3-0102",
            "V3-0102.2",
            "V3-0102.9",
            "V3-0102.10",
            "V12-1231.12",
            "V3-0229",  # Leap day allowed (2024 calendar check, matching check-version.py).
            "V0-0101",
            "V99-0430.25",
        ):
            self.assertTrue(mrb.is_valid_release(tag), f"expected valid: {tag!r}")

    def test_invalid_release_tags(self) -> None:
        for tag in (
            "",
            "3-0102",
            "v3-0102",
            "V3-0102.0",
            "V3-0102.1",
            "V3-0102.01",
            "V3-0102.02",
            "V3-0102.",
            "V3-0010",
            "V3-1301",
            "V3-0100",
            "V3-0230",
            "V3-0231",
            "V3-0431",
            "V3-0631",
            "V3-0102 ",
            " V3-0102",
            "V3-0102\n",
            "V3-0102\r\n",
            "V3-102",
            "V3-01022",
        ):
            self.assertFalse(mrb.is_valid_release(tag), f"expected invalid: {tag!r}")

    def test_check_rejects_crlf_and_whitespace(self) -> None:
        for bad_raw in ("V3-0102\r\n", "V3-0102", " V3-0102\n", "V3-0102 \n", "V3-0102\n\n"):
            with tempfile.TemporaryDirectory() as tmp:
                root = pathlib.Path(tmp)
                _write_repo_fixture(root, version_text=bad_raw)
                (root / "VERSION").write_bytes(bad_raw.encode("utf-8"))
                errs = mrb.check_repo(root)
                self.assertTrue(
                    any("single LF-terminated line" in e for e in errs),
                    f"raw={bad_raw!r} errs={errs!r}",
                )

    def test_check_rejects_utf8_bom_in_version(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            _write_repo_fixture(root)
            (root / "VERSION").write_bytes(b"\xef\xbb\xbfV3-0102\n")
            errs = mrb.check_repo(root)
            self.assertTrue(any("invalid release ID" in e or "single LF-terminated line" in e for e in errs))

    def test_check_rejects_dot_one_and_dot_zero(self) -> None:
        for bad_rel in ("V3-0102.0", "V3-0102.1", "V3-0230"):
            with tempfile.TemporaryDirectory() as tmp:
                root = pathlib.Path(tmp)
                _write_repo_fixture(root, version_text=f"{bad_rel}\n", release=bad_rel)
                errs = mrb.check_repo(root)
                self.assertTrue(
                    any("invalid release ID" in e for e in errs),
                    f"rel={bad_rel!r} errs={errs!r}",
                )


class RepoSchemaCheckTests(unittest.TestCase):
    def test_real_repo_passes_check(self) -> None:
        errs = mrb.check_repo(REPO_ROOT)
        self.assertEqual(errs, [])

    def test_mismatch_between_version_and_manifest_or_baseline(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            _write_repo_fixture(
                root,
                version_text="V3-0102\n",
                manifest=_make_manifest("V3-0103"),
                baseline=_make_baseline("V3-0104"),
            )
            errs = mrb.check_repo(root)
            self.assertTrue(any("release/version.json" in e for e in errs))
            self.assertTrue(any("release/baseline-metrics.json" in e for e in errs))

    def test_web_package_noevia_release_optional_and_validated(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            _write_repo_fixture(root, web_pkg={"name": "noevia-web", "version": "3.0.0"})
            self.assertEqual(mrb.check_repo(root), [])

        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            _write_repo_fixture(
                root,
                web_pkg={"name": "noevia-web", "version": "3.0.0", "noeviaRelease": "V3-0102"},
            )
            self.assertEqual(mrb.check_repo(root), [])

        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            _write_repo_fixture(
                root,
                web_pkg={"name": "noevia-web", "version": "3.0.0", "noeviaRelease": "V3-0101"},
            )
            errs = mrb.check_repo(root)
            self.assertTrue(any("web/package.json: noeviaRelease" in e for e in errs))

        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            _write_repo_fixture(
                root,
                web_pkg={"name": "noevia-web", "version": "3.0.0", "noeviaRelease": None},
            )
            errs = mrb.check_repo(root)
            self.assertTrue(any("web/package.json: noeviaRelease" in e for e in errs))

    def test_missing_mandatory_metric_section_fails(self) -> None:
        for section in mrb.REQUIRED_METRIC_SECTIONS:
            with tempfile.TemporaryDirectory() as tmp:
                root = pathlib.Path(tmp)
                baseline = _make_baseline()
                del baseline["metrics"][section]
                _write_repo_fixture(root, baseline=baseline)
                errs = mrb.check_repo(root)
                self.assertTrue(
                    any(f"metrics.{section}" in e for e in errs),
                    f"section={section} errs={errs!r}",
                )

    def test_negative_and_bool_and_non_finite_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            baseline = _make_baseline()
            baseline["metrics"]["size"]["web_dist_bytes"] = -1
            baseline["metrics"]["tests"]["rust"]["passed"] = True
            _write_repo_fixture(root, baseline=baseline)
            errs = mrb.check_repo(root)
            self.assertTrue(any("negative value rejected" in e for e in errs))
            self.assertTrue(any("boolean is not a valid metric value" in e for e in errs))

        for bad_literal in ("NaN", "Infinity", "-Infinity"):
            with tempfile.TemporaryDirectory() as tmp:
                root = pathlib.Path(tmp)
                _write_repo_fixture(root)
                bm_path = root / "release/baseline-metrics.json"
                raw = bm_path.read_text(encoding="utf-8").replace("87400", bad_literal)
                bm_path.write_text(raw, encoding="utf-8")
                errs = mrb.check_repo(root)
                self.assertTrue(
                    any("non-standard JSON numeric constant rejected" in e for e in errs),
                    f"literal={bad_literal} errs={errs!r}",
                )


class DeltaCalculationTests(unittest.TestCase):
    def test_numeric_null_unmeasured_missing_and_zero_base(self) -> None:
        prev = _make_baseline("V3-0102")
        curr = _make_baseline("V3-0103")
        curr["metrics"]["tests"]["rust"]["passed"] = 125
        curr["metrics"]["tests"]["rust"]["failed"] = 2
        curr["metrics"]["tests"]["rust"]["ignored"] = 2
        curr["metrics"]["startup_and_reply_speed"]["server_boot_ready_ms"] = 450
        curr["metrics"]["startup_and_reply_speed"]["first_token_latency_ms"] = "unmeasured"
        curr["metrics"]["startup_and_reply_speed"]["reference_reply_ms"] = None
        curr["metrics"]["context_used"]["target_window_tokens"] = 131072
        curr["metrics"]["size"]["web_dist_bytes"] = 2097152
        curr["metrics"]["engine_tok_s"]["solo_steady_state_decode_min"] = 49.6
        curr["metrics"]["engine_tok_s"]["decode_at_87_4k_ctx"] = 40.9

        result = mrb.compare_baselines(prev, curr)
        self.assertEqual(result["previousRelease"], "V3-0102")
        self.assertEqual(result["currentRelease"], "V3-0103")
        self.assertEqual(set(result["groups"].keys()), set(mrb.REQUIRED_METRIC_SECTIONS))

        rust_passed = result["groups"]["tests"]["rust.passed"]
        self.assertEqual(rust_passed["delta"], 25)
        self.assertEqual(rust_passed["pct_change"], 25.0)
        self.assertEqual(rust_passed["status"], "measured")

        # Division by zero must return pct_change=None, never Inf or fabricated 0%.
        rust_failed = result["groups"]["tests"]["rust.failed"]
        self.assertEqual(rust_failed["delta"], 2)
        self.assertIsNone(rust_failed["pct_change"])
        self.assertEqual(rust_failed["status"], "measured")

        boot = result["groups"]["startup_and_reply_speed"]["server_boot_ready_ms"]
        self.assertEqual(boot["status"], "added")
        self.assertIsNone(boot["delta"])
        self.assertIsNone(boot["pct_change"])
        self.assertEqual(boot["current"], 450)

        ft = result["groups"]["startup_and_reply_speed"]["first_token_latency_ms"]
        self.assertEqual(ft["status"], "unmeasured")
        self.assertIsNone(ft["delta"])
        self.assertIsNone(ft["pct_change"])

        reply = result["groups"]["startup_and_reply_speed"]["reference_reply_ms"]
        self.assertEqual(reply["status"], "missing")
        self.assertIsNone(reply["delta"])
        self.assertEqual(reply["previous"], 1200)

        ctx = result["groups"]["context_used"]["target_window_tokens"]
        self.assertEqual(ctx["delta"], 43672)
        self.assertEqual(ctx["pct_change"], 49.97)

        size = result["groups"]["size"]["web_dist_bytes"]
        self.assertEqual(size["delta"], 1048576)
        self.assertEqual(size["pct_change"], 100.0)

        tok = result["groups"]["engine_tok_s"]["solo_steady_state_decode_min"]
        self.assertEqual(tok["delta"], 3.7)
        self.assertEqual(tok["pct_change"], 8.06)

        # Metadata strings must not be treated as numeric metrics.
        self.assertNotIn("unit", result["groups"]["engine_tok_s"])
        self.assertNotIn("engine_repository", result["groups"]["engine_tok_s"])
        self.assertNotIn("engine_commit", result["groups"]["engine_tok_s"])

    def test_compare_rejects_nan_inf_negative(self) -> None:
        base = _make_baseline("V3-0102")
        for bad_val in (float("nan"), float("inf"), float("-inf"), -10, -0.1):
            bad = copy.deepcopy(base)
            bad["metrics"]["size"]["kit_tar_bytes"] = bad_val
            with self.assertRaises(mrb.BaselineError):
                mrb.compare_baselines(base, bad)

    def test_compare_cli_rejects_nan_json_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            t = pathlib.Path(tmp)
            p_prev = t / "prev.json"
            p_curr = t / "curr.json"
            p_prev.write_text(json.dumps(_make_baseline("V3-0102")), encoding="utf-8")
            p_curr.write_text(
                json.dumps(_make_baseline("V3-0103")).replace("87400", "NaN"),
                encoding="utf-8",
            )
            proc = subprocess.run(
                [sys.executable, str(TOOL_PATH), "--compare", str(p_prev), str(p_curr)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(proc.stdout, "")
            self.assertIn("non-standard JSON numeric constant rejected", proc.stderr)

    def test_compare_cli_markdown_output(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            t = pathlib.Path(tmp)
            p_prev = t / "prev.json"
            p_curr = t / "curr.json"
            prev = _make_baseline("V3-0102")
            curr = _make_baseline("V3-0103")
            curr["metrics"]["tests"]["rust"]["passed"] = 110
            p_prev.write_text(json.dumps(prev), encoding="utf-8")
            p_curr.write_text(json.dumps(curr), encoding="utf-8")
            proc = subprocess.run(
                [sys.executable, str(TOOL_PATH), "--compare", str(p_prev), str(p_curr), "--format", "markdown"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertIn("## Release-over-Release Deltas (V3-0102 -> V3-0103)", proc.stdout)
            self.assertIn("rust.passed", proc.stdout)
            self.assertIn("+10", proc.stdout)


class RenderNotesAndLeakGuardTests(unittest.TestCase):
    def test_render_notes_against_real_repo_files(self) -> None:
        manifest = mrb.load_json_strict(REPO_ROOT / "release/version.json", "release/version.json")
        baseline = mrb.load_json_strict(
            REPO_ROOT / "release/baseline-metrics.json", "release/baseline-metrics.json"
        )
        expected_release = (REPO_ROOT / "VERSION").read_text(encoding="utf-8").strip()
        expected_semver = manifest["semver"]
        notes = mrb.render_release_notes(manifest, baseline)
        self.assertIn(f"# Noevia {expected_release} ({expected_semver})", notes)
        self.assertIn("## Components", notes)
        self.assertIn("## Baseline Measurements", notes)
        self.assertIn("### Tests", notes)
        self.assertIn("### Startup & Reply Speed", notes)
        self.assertIn("### Context Used", notes)
        self.assertIn("### Artifact Sizes", notes)
        self.assertIn("### Engine Throughput", notes)
        self.assertIn("45.9 tok/s", notes)
        self.assertIn("unmeasured", notes)
        # Ensure clean scan even with a synthetic denylist.
        with tempfile.TemporaryDirectory() as tmp:
            deny = pathlib.Path(tmp) / "deny.txt"
            deny.write_text("secretbox-xyz\n", encoding="utf-8")
            self.assertEqual(
                mrb.scan_public_text(notes, denylist_file=str(deny), require_denylist=True),
                [],
            )

    def test_render_notes_with_comparison_table(self) -> None:
        manifest = _make_manifest("V3-0103")
        prev = _make_baseline("V3-0102")
        curr = _make_baseline("V3-0103")
        curr["metrics"]["tests"]["rust"]["passed"] = 120
        comparison = mrb.compare_baselines(prev, curr)
        notes = mrb.render_release_notes(manifest, curr, comparison=comparison)
        self.assertIn("## Release-over-Release Deltas (V3-0102 -> V3-0103)", notes)
        self.assertIn("rust.passed", notes)
        self.assertIn("+20", notes)
        self.assertIn("+20.00%", notes)

    def test_leak_guard_blocks_denylist_host_ip_home_secret_and_private_tokens(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            deny = pathlib.Path(tmp) / "deny.txt"
            sentinel_host = "synthnode" + "-99"
            deny.write_text(f"{sentinel_host}\n", encoding="utf-8")

            cases = [
                ("denylist", f"Measured on {sentinel_host} box."),
                ("local-hostname", f"Host: {_host('buildbox', 'internal')}"),
                ("local-hostname", f"Host: {_host('dev', 'ts.net')}"),
                ("private-ipv4", f"Server {_ip(192, 168, 10, 5)}"),
                ("cgnat-tailnet", f"Mesh {_ip(100, 64, 1, 2)}"),
                ("home-path", f"Saved under {_home_path('someone')}"),
                ("token-prefix", f"Token {_fake_token()}"),
                ("private-key", "-----BEGIN " + "OPENSSH PRIVATE KEY-----"),
                ("bearer-auth", "Header: Bearer " + ("z" * 24)),
                ("url-credentials", "URL: https://" + "alice" + ":" + "hunter2" + "@example.com/repo"),
                ("credential-assignment", "api_" + "key=" + "supersecret99"),
                ("credential-assignment", '{"api_' + 'key": "supersecret99"}'),
                ("diary-token", "Includes " + "Di" + "ary text excerpt."),
                ("diary-token", "Includes " + "diar" + "ies index."),
                ("diary-token", "Field " + "my_" + "diary here."),
                ("diary-token", "Field " + "diary_" + "entry here."),
                ("diary-token", "Path " + "noevia-diary" + "-private"),
                ("diary-token", "Path " + "noevia-diary" + "/entries/1"),
                ("private-diary-path", "Path: /var/lib/" + "diaryro/entry"),
                ("novie-private", "Read from " + "OpenCloud-" + "Drive"),
                ("novie-private", "Read from " + "OpenCloud " + "Drive"),
                ("novie-private", "Copied from " + "novie-" + "home"),
                ("novie-private", "Copied from " + "novie_" + "home"),
                ("novie-private", "Copied from " + "novie-" + "memory"),
                ("novie-private", "Copied from " + "novie-" + "dreams"),
            ]
            for expected_rule, line in cases:
                findings = mrb.scan_public_text(line, denylist_file=str(deny), require_denylist=True)
                found_rules = {r for _, r in findings}
                self.assertIn(
                    expected_rule,
                    found_rules,
                    f"expected {expected_rule!r} for {line!r}, got {findings!r}",
                )

    def test_public_crate_name_not_false_positived(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            deny = pathlib.Path(tmp) / "deny.txt"
            deny.write_text("synthnode-99\n", encoding="utf-8")
            findings = mrb.scan_public_text(
                "Crate package: noevia-diary",
                denylist_file=str(deny),
                require_denylist=True,
            )
            self.assertEqual(findings, [])

    def test_cli_render_notes_fails_closed_without_emitting_output(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            sentinel = "privhost" + "-88"
            deny = root / "deny.txt"
            deny.write_text(f"{sentinel}\n", encoding="utf-8")
            baseline = _make_baseline("V3-0102")
            baseline["metrics"]["size"]["note"] = f"Built on {sentinel}."
            _write_repo_fixture(root, baseline=baseline)
            out_file = root / "release-notes.md"

            proc = subprocess.run(
                [
                    sys.executable,
                    str(TOOL_PATH),
                    "--root",
                    str(root),
                    "--render-notes",
                    "--denylist-file",
                    str(deny),
                    "--require-denylist",
                    "--output",
                    str(out_file),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(proc.stdout, "")
            self.assertFalse(out_file.exists(), "output file must not be written when leak guard fires")
            # Error message must mask the matched token.
            self.assertNotIn(sentinel, proc.stderr)
            self.assertIn("rule=denylist", proc.stderr)

    def test_require_denylist_fails_closed_when_missing(self) -> None:
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("HOST_DENYLIST_FILE", None)
            os.environ.pop("HOST_DENYLIST", None)
            with mock.patch("os.path.isfile", return_value=False):
                with self.assertRaises(mrb.BaselineError):
                    mrb.scan_public_text("clean text", require_denylist=True)

    def test_render_notes_rejects_manifest_baseline_semver_mismatch(self) -> None:
        manifest = _make_manifest("V3-0102", semver="3.0.0")
        baseline = _make_baseline("V3-0102", semver="3.0.1")
        with self.assertRaises(mrb.BaselineError):
            mrb.render_release_notes(manifest, baseline)

    def test_render_notes_rejects_mismatched_comparison_release(self) -> None:
        manifest = _make_manifest("V3-0103")
        prev = _make_baseline("V3-0101")
        curr_wrong = _make_baseline("V3-0102")
        curr_right = _make_baseline("V3-0103")
        comparison = mrb.compare_baselines(prev, curr_wrong)
        with self.assertRaises(mrb.BaselineError):
            mrb.render_release_notes(manifest, curr_right, comparison=comparison)

    def test_cli_check_end_to_end_and_missing_web_override(self) -> None:
        proc_ok = subprocess.run(
            [sys.executable, str(TOOL_PATH), "--root", str(REPO_ROOT), "--check"],
            capture_output=True,
            text=True,
            check=False,
        )
        expected_release = (REPO_ROOT / "VERSION").read_text(encoding="utf-8").strip()
        self.assertEqual(proc_ok.returncode, 0, proc_ok.stderr)
        self.assertIn(f"measure-release-baseline: OK (release={expected_release})", proc_ok.stdout)

        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            _write_repo_fixture(root)
            missing_web = root / "does-not-exist-package.json"
            errs = mrb.check_repo(root, web_package_path=missing_web)
            self.assertTrue(any("override file does not exist" in e for e in errs))

    def test_baseline_missing_semver_fails_check(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            baseline = _make_baseline("V3-0102")
            del baseline["semver"]
            _write_repo_fixture(root, baseline=baseline)
            errs = mrb.check_repo(root)
            self.assertTrue(any("release/baseline-metrics.json: semver" in e for e in errs))

    def test_load_json_strict_rejects_invalid_utf8_and_duplicate_keys(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bad_utf8 = pathlib.Path(tmp) / "bad-utf8.json"
            bad_utf8.write_bytes(b"\xff\xfe{}")
            with self.assertRaises(mrb.BaselineError):
                mrb.load_json_strict(bad_utf8, "bad-utf8")

            dup_json = pathlib.Path(tmp) / "dup.json"
            dup_json.write_text('{"release": "V3-0102", "release": "V3-0103"}\n', encoding="utf-8")
            with self.assertRaises(mrb.BaselineError):
                mrb.load_json_strict(dup_json, "dup")

    def test_compare_rejects_bool_huge_int_and_preserves_tiny_float_delta_and_omitted_key(self) -> None:
        prev = _make_baseline("V3-0102")
        curr = _make_baseline("V3-0103")
        del curr["metrics"]["context_used"]["target_window_tokens"]
        curr["metrics"]["context_used"]["new_metric"] = 42
        curr["metrics"]["engine_tok_s"]["tiny"] = 2e-8
        prev["metrics"]["engine_tok_s"]["tiny"] = 1e-8
        res = mrb.compare_baselines(prev, curr)
        self.assertEqual(res["groups"]["context_used"]["target_window_tokens"]["status"], "missing")
        self.assertEqual(res["groups"]["context_used"]["new_metric"]["status"], "added")
        self.assertNotEqual(res["groups"]["engine_tok_s"]["tiny"]["delta"], 0)
        self.assertEqual(res["groups"]["engine_tok_s"]["tiny"]["pct_change"], 100.0)

        bad_bool = copy.deepcopy(prev)
        bad_bool["metrics"]["tests"]["rust"]["passed"] = False
        with self.assertRaises(mrb.BaselineError):
            mrb.compare_baselines(prev, bad_bool)

        prev_num = copy.deepcopy(prev)
        prev_num["metrics"]["size"]["kit_tar_bytes"] = 1
        huge = copy.deepcopy(prev_num)
        huge["metrics"]["size"]["kit_tar_bytes"] = 10**400
        with self.assertRaises(mrb.BaselineError):
            mrb.compare_baselines(prev_num, huge)

    def test_mixed_nested_tests_and_plural_notes_render_cleanly(self) -> None:
        manifest = _make_manifest("V3-0102")
        baseline = _make_baseline("V3-0102")
        baseline["metrics"]["tests"]["total_assertions"] = 999
        baseline["metrics"]["tests"]["nested_suite"] = {"sub": {"passed": 7, "failed": 0}}
        baseline["metrics"]["tests"]["notes"] = "Plural note line."
        notes = mrb.render_release_notes(manifest, baseline)
        self.assertIn("total_assertions", notes)
        self.assertIn("999", notes)
        self.assertIn("sub.passed=7", notes)
        self.assertNotIn("{'passed':", notes)
        self.assertIn("Note: Plural note line.", notes)

    def test_denylist_env_empty_warning_and_missing_scanner_fail_closed(self) -> None:
        with mock.patch.dict(os.environ, {"HOST_DENYLIST": "envsentinel-42"}, clear=False):
            os.environ.pop("HOST_DENYLIST_FILE", None)
            with mock.patch("os.path.isfile", return_value=False):
                findings = mrb.scan_public_text("from envsentinel-42 host", require_denylist=True)
                self.assertIn("denylist", {r for _, r in findings})

        with mock.patch.dict(os.environ, {"HOST_HYGIENE_REQUIRE": "1"}, clear=False):
            os.environ.pop("HOST_DENYLIST_FILE", None)
            os.environ.pop("HOST_DENYLIST", None)
            with mock.patch("os.path.isfile", return_value=False):
                with self.assertRaises(mrb.BaselineError):
                    mrb.scan_public_text("clean text")

        with tempfile.TemporaryDirectory() as tmp:
            empty_deny = pathlib.Path(tmp) / "empty.txt"
            empty_deny.write_text("# comment only\n", encoding="utf-8")
            with self.assertRaises(mrb.BaselineError):
                mrb.scan_public_text("clean text", denylist_file=str(empty_deny))

        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("HOST_DENYLIST_FILE", None)
            os.environ.pop("HOST_DENYLIST", None)
            os.environ.pop("HOST_HYGIENE_REQUIRE", None)
            import io
            buf = io.StringIO()
            with mock.patch("os.path.isfile", return_value=False), mock.patch("sys.stderr", buf):
                mrb._load_denylist_regex(None, False)
            self.assertIn("WARNING no private denylist found", buf.getvalue())

        with mock.patch.object(pathlib.Path, "is_file", return_value=False):
            with self.assertRaises(mrb.BaselineError):
                mrb._load_host_hygiene_scanner(None)


if __name__ == "__main__":
    unittest.main()
