"""check-models-ini.py: the structural guard for a router models.ini (synthetic files only)."""
import importlib.util
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
TOOL = ROOT / "tools" / "check-models-ini.py"
spec = importlib.util.spec_from_file_location("check_models_ini", TOOL)
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)

GOOD = (
    "version = 1\n\n# note\n[*]\nsleep-idle-seconds = 1800\nthreads = 16\n\n"
    "[Qwen3.8-27B-UD-Q4_K_XL]\nmodel = /models/a.gguf\nctx-size = 81920\nsplit-mode = tensor\n"
    "tensor-split = 14255,14255\nenv.GGML_SYCL_ASYNC_H2D = 1\n"
)


def whats(text):
    return guard.check(text)


class Guard(unittest.TestCase):
    def test_a_real_style_file_passes(self):
        self.assertEqual(whats(GOOD), [])
        self.assertEqual(whats(""), [])
        self.assertEqual(whats("[a]\r\nmodel = x\r\n"), [])

    def test_the_flash_next_section_files_pass(self):
        for p in sorted((ROOT / "models.d").glob("*.ini")):
            self.assertEqual(whats(p.read_text()), [], p.name)

    def test_duplicate_section(self):
        self.assertEqual(
            whats("[a]\nmodel = x\n[b]\nmodel = y\n[a]\nmodel = z\n"),
            [(5, "duplicate section [a] (first at line 1)")],
        )

    def test_duplicate_key_counts_aliases(self):
        self.assertEqual(
            whats("[a]\nctx-size = 8192\nc = 4096\nLLAMA_ARG_CTX_SIZE = 1\nmodel = x\nmodel = y\n"),
            [
                (3, "duplicate key c = ctx-size (first at line 2)"),
                (4, "duplicate key LLAMA_ARG_CTX_SIZE = ctx-size (first at line 2)"),
                (6, "duplicate key model (first at line 5)"),
            ],
        )
        self.assertEqual(whats("[a]\nc = 1\n[b]\nc = 2\n"), [])

    def test_malformed(self):
        self.assertEqual(whats("model = x\n"), [(1, "model outside a section")])
        self.assertEqual(whats("version = 1\nversion = 2\n[a]\n"), [(2, "version outside a section")])
        self.assertEqual(whats("[a]\nnot a line\n"), [(2, "not a section header or key = value")])
        self.assertEqual(whats("[a b]\n"), [(1, "bad section name")])
        self.assertEqual(whats("[a]\nbad key = 1\n"), [(2, "bad key")])
        self.assertEqual(whats("[a]\nmodel =\n"), [(2, "empty value for model")])
        self.assertEqual(whats("[a]\nmodel = x\x01y\n"), [(2, "control character")])
        self.assertEqual(whats("[a\nmodel = x\n"), [(1, "unterminated section header"), (2, "model outside a section")])

    def test_review_cases(self):
        self.assertEqual(whats("[a]\nmodel = x\nm = y\n"), [(3, "duplicate key m = model (first at line 2)")])
        self.assertEqual(whats("[a] # note\nmodel = x\n"), [])
        self.assertEqual(whats("[a] junk\n"), [(1, "unterminated section header")])
        self.assertEqual(whats("\ufeffversion = 1\n[a]\n"), [(1, "control character")])
        self.assertEqual(whats("[a]\nmodel = x\r\r\n"), [(2, "control character")])
        out = repr(whats("[env.TOKEN = synthetic-secret]\n[env.TOKEN = synthetic-secret]\n"))
        self.assertNotIn("synthetic-secret", out)

    def test_first_bracket_and_c1_controls(self):
        self.assertEqual(whats("[a] # see [example]\nmodel = x\n"), [])
        self.assertEqual(whats("[a]\nmodel=\u0085\n"), [(2, "control character")])
        with tempfile.TemporaryDirectory() as d:
            p = pathlib.Path(d, "cr.ini")
            p.write_bytes(b"[a]\nmodel = x\r\r\n")
            r = subprocess.run([sys.executable, str(TOOL), str(p)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 1)

    def test_empty_second_spelling_is_a_duplicate(self):
        self.assertIn((3, "duplicate key c = ctx-size (first at line 2)"), whats("[a]\nctx-size = 1\nc =\n"))

    def test_command_line_exit_codes(self):
        with tempfile.TemporaryDirectory() as d:
            good, bad = pathlib.Path(d, "good.ini"), pathlib.Path(d, "bad.ini")
            good.write_text(GOOD)
            bad.write_text("[a]\nmodel = x\n[a]\n")
            run = lambda *a: subprocess.run([sys.executable, str(TOOL), *a], capture_output=True, text=True)
            self.assertEqual(run(str(good)).returncode, 0)
            r = run(str(good), str(bad))
            self.assertEqual(r.returncode, 1)
            self.assertIn("bad.ini:3: duplicate section [a] (first at line 1)", r.stdout)
            self.assertEqual(run(str(pathlib.Path(d, "missing.ini"))).returncode, 2)


if __name__ == "__main__":
    unittest.main()
