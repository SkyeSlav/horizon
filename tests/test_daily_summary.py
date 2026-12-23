"""The daily tests' one issue: what opens, changes and closes it, and what may stand in it."""
import contextlib
import datetime as dt
import io
import json
import tempfile
import unittest
from pathlib import Path

from tools.ci import daily_summary as summary

COMMIT, NEXT = "a" * 40, "b" * 40
RUN = "https://github.com/horizon-rust/horizon/actions/runs/1"
DAY = dt.datetime(2026, 12, 24, 4, 30, tzinfo=dt.timezone.utc)
PANIC = "crates/horizon-client/src/game/mobs/fangs.rs:7:3"


def failure(test, panic=PANIC, ended=None):
    return {"test": test, "panic": panic, "ended": ended}


def leg(number, count=2, **fields):
    return {"shard": f"horizon-client#{number}of{count}", "tests": 10, "complete": True, "failed": [],
            "passes_now": [], "gone": [], "not_run": 0, "known": 0, "passed": 10, "unsteady": [], **fields}


def result(*reports, legs=2):
    return summary.collect(list(reports), legs)


def issue(text, state="open"):
    return {"number": 7, "state": state, "body": text}


class CollectTests(unittest.TestCase):
    def test_green_needs_every_leg_to_its_end(self):
        self.assertFalse(summary.is_red(result(leg(1), leg(2))))
        self.assertTrue(summary.is_red(result(leg(1))))
        self.assertTrue(summary.is_red(result()))
        self.assertTrue(summary.is_red(result(leg(1), leg(2, complete=False, not_run=4))))
        # The report a leg writes before its first test.
        started = result(leg(1), {"shard": "horizon-client#2of2", "tests": 10, "complete": False})
        self.assertEqual(started["missing"], ["`horizon-client#2of2` stopped early: 10 tests have no result"])

    def test_only_names_locations_and_numbers_reach_the_issue(self):
        bad = "the game's | own text\n@someone"
        found = result(leg(1, failed=[failure("a::b", panic=bad, ended=bad), failure(bad)], passed=bad,
                           gone=[{"test": "a::c", "policy": bad}], unsteady=[bad, 3]), leg(2), {"shard": bad}, [bad])
        text = summary.body(found, COMMIT, RUN, DAY)
        self.assertNotIn("own text", text)
        self.assertNotIn("@someone", text)
        self.assertIn("| `a::b` | not reported |", text)
        self.assertIn("1 red tests whose names are withheld", text)


class PlanTests(unittest.TestCase):
    def plan(self, found, old, commit=NEXT):
        return summary.plan(found, old, commit, RUN, DAY + dt.timedelta(days=1))

    def test_nothing_is_written_while_all_is_green(self):
        self.assertEqual(self.plan(result(leg(1), leg(2)), None), [])
        self.assertEqual(self.plan(result(leg(1), leg(2)), issue("", "closed")), [])

    def test_the_same_red_changes_the_text_but_adds_no_comment(self):
        found = result(leg(1, failed=[failure("a::b")]), leg(2))
        [(action, text)] = self.plan(found, None, COMMIT)
        self.assertEqual(action, "create")
        self.assertTrue(text.startswith("🤖 Agent: "))
        [(action, later)] = self.plan(found, issue(text))
        self.assertEqual(action, "edit")
        # First seen stays the first run's day and commit.
        first = f"| `a::b` | `{PANIC}` | 2026-12-25 `{'a' * 9}` |"
        self.assertIn(first, text)
        self.assertIn(first, later)
        self.assertIn(f"on `{'b' * 9}`", later)

    def test_a_new_failure_is_a_comment_naming_only_it(self):
        text = summary.body(result(leg(1, failed=[failure("a::b")]), leg(2)), COMMIT, RUN, DAY)
        found = result(leg(1, failed=[failure("a::b"), failure("a::c", None, "timed out")]), leg(2))
        edit, comment = self.plan(found, issue(text))
        self.assertIn("| `a::c` | timed out |", edit[1])
        self.assertEqual(comment[0], "comment")
        self.assertIn("`a::c`", comment[1])
        self.assertNotIn("`a::b`", comment[1])

    def test_green_closes_it_and_the_next_red_opens_the_same_one_again(self):
        red = result(leg(1, failed=[failure("a::b")]), leg(2))
        text = summary.body(red, COMMIT, RUN, DAY)
        self.assertEqual([action for action, _ in self.plan(result(leg(1), leg(2)), issue(text))], ["close"])
        actions = self.plan(red, issue(text, "closed"))
        self.assertEqual([action[0] for action in actions], ["reopen", "edit", "comment"])
        self.assertIn(f"2026-12-25 `{'b' * 9}`", actions[1][1])


class MainTests(unittest.TestCase):
    def run_main(self, issues, reports, *options):
        writes = []

        def call(method, path, body=None):
            if method == "GET":
                self.assertIn("creator=github-actions%5Bbot%5D", path)
                return issues
            writes.append((method, path, body))
            return None

        with tempfile.TemporaryDirectory() as folder, contextlib.redirect_stdout(io.StringIO()):
            for number, report in enumerate(reports):
                Path(folder, f"r{number}").mkdir()
                Path(folder, f"r{number}", "report.json").write_text(json.dumps(report))
            summary.main([folder, "--commit", COMMIT, "--run-url", RUN, "--legs", "2", *options], call)
        return writes

    def test_only_the_issue_of_this_title_is_written(self):
        issues = [{"number": 9, "title": "Daily tests of something", "state": "open", "body": ""},
                  {"number": 8, "title": "Daily tests", "state": "closed", "body": ""},
                  {"number": 7, "title": "Daily tests", "state": "open", "body": ""}]
        writes = self.run_main(issues, [leg(1, failed=[failure("a::b")]), leg(2)])
        self.assertEqual({path for _, path, _ in writes},
                         {"repos/horizon-rust/horizon/issues/7", "repos/horizon-rust/horizon/issues/7/comments"})
        self.assertEqual(self.run_main(issues, [], "--dry-run"), [])


if __name__ == "__main__":
    unittest.main()
