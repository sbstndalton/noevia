"""Self-hosted jobs keep no cache steps: python3 -m unittest -v tools/ci/test_workflow_cache.py

sbstndalton/noevia#3033: every job runs on the self-hosted DaPC runners, which still hold the platform's
default cache access. A cache step there (even one skipped by `if: runner.environment == 'github-hosted'`)
is either dead or lets a self-hosted job, which runs pull-request code, write a cache another job
restores. No job restores a GitHub cache any more, so a self-hosted job must not have a cache step at all.
"""
import pathlib
import re
import unittest

REPO = pathlib.Path(__file__).resolve().parent.parent.parent
CACHE = re.compile(r"^\s*(?:-\s+)?uses:\s*(?:Swatinem/rust-cache|actions/cache(?:/(?:save|restore))?)@", re.M)


def jobs(text):
    """Each job of a workflow as (name, its own text): the keys two spaces in under `jobs:`."""
    lines = text.split("\n")
    try:
        start = next(i for i, l in enumerate(lines) if l.rstrip() == "jobs:")
    except StopIteration:
        return []
    found, name, own = [], None, []
    for line in lines[start + 1:]:
        m = re.match(r"^  ([A-Za-z0-9_-]+):\s*$", line)
        if m or (line and not line.startswith(" ") and not line.startswith("#")):
            if name:
                found.append((name, "\n".join(own)))
            if not m:
                return found
            name, own = m.group(1), []
            continue
        own.append(line)
    if name:
        found.append((name, "\n".join(own)))
    return found


class SelfHostedJobsHaveNoCache(unittest.TestCase):
    def test_no_self_hosted_job_has_a_cache_step(self):
        workflows = sorted((REPO / ".github" / "workflows").glob("*.y*ml"))
        self.assertTrue(any(w.name == "ci.yml" for w in workflows), "the workflows are read")
        self_hosted = 0
        for workflow in workflows:
            for name, own in jobs(workflow.read_text()):
                if not re.search(r"^\s*runs-on:.*self-hosted", own, re.M):
                    continue
                self_hosted += 1
                steps = CACHE.findall(own)
                self.assertEqual(steps, [], f"{workflow.name} job {name} has a cache step")
        self.assertGreater(self_hosted, 0, "the self-hosted jobs are found")

    def test_no_composite_action_has_a_cache_step(self):
        for action in sorted((REPO / ".github" / "actions").glob("*/action.y*ml")):
            self.assertEqual(CACHE.findall(action.read_text()), [], f"{action} has a cache step")

    def test_the_job_reader_sees_runs_on_and_cache_steps(self):
        text = (
            "on: push\njobs:\n  a:\n    runs-on: [\"self-hosted\"]\n    steps:\n"
            "      - if: runner.environment == 'github-hosted'\n        uses: Swatinem/rust-cache@abc\n"
            "  b:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/cache@def\n"
        )
        got = {n: (bool(re.search(r"runs-on:.*self-hosted", o)), len(CACHE.findall(o))) for n, o in jobs(text)}
        self.assertEqual(got, {"a": (True, 1), "b": (False, 1)})


if __name__ == "__main__":
    unittest.main()
