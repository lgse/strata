import io
import unittest
from contextlib import redirect_stdout

from discord_triage import (
    CHECKED_FOOTER, DUPLICATE_TITLE, FORUMS, UNIQUE_TITLE, duplicate_candidates, issue_body, linked_issue, report_marker, run, similarity, triage_thread,
)


class FakeClient:
    def __init__(self, messages):
        self.messages, self.discord_calls, self.github_calls, self.repository = messages, [], [], "lgse/strata"

    def discord(self, path, method="GET", payload=None):
        if method == "GET":
            return self.messages
        self.discord_calls.append((path, method, payload))
        return {"id": "discord-message"}

    def github(self, path, method="GET", payload=None):
        self.github_calls.append((path, method, payload))
        return {"number": 42, "title": payload["title"], "html_url": "https://github.com/lgse/strata/issues/42", "body": payload["body"], "state": "open"}


class ForumClient(FakeClient):
    """Serves a whole forum to `run` and rejects writes to the threads in `broken`."""

    def __init__(self, forum, threads, broken):
        super().__init__([])
        self.forum, self.threads, self.broken = forum, threads, broken

    def discord(self, path, method="GET", payload=None):
        thread_id = path.split("/")[2]
        if method != "GET" and thread_id in self.broken:
            raise RuntimeError(f"{method} {path} failed (403)")
        if method != "GET":
            return super().discord(path, method, payload)
        if path == "/users/@me":
            return {"id": "bot"}
        if "/threads/" in path:
            return {"threads": self.threads if "active" in path else []}
        if path.endswith("/messages?limit=100"):
            return [{"id": thread_id, "content": "Report", "author": {"username": "reporter"}}]
        return self.forum

    def all_issues(self):
        return []


class DiscordTriageTests(unittest.TestCase):
    def setUp(self):
        self.config = FORUMS["1546248382882910360"]
        self.forum = {"available_tags": [{"name": n, "id": i} for n, i in (
            ("New", "new"), ("Potential Duplicate", "duplicate"), ("Ready for Review", "ready"), ("Confirmed", "confirmed"), ("Fixed", "fixed"),
        )]}
        self.thread = {"id": "123", "parent_id": self.config.channel_id, "name": "Preview pane crashes on large PDF", "applied_tags": ["new"]}
        self.starter = {"id": "123", "content": "Open a large PDF and press Space.", "author": {"username": "reporter", "global_name": "Reporter"}}

    def test_similarity_duplicates_markers_and_mention_defanging(self):
        self.assertGreater(similarity("Preview pane crashes", "Crash in preview pane"), 0.62)
        self.assertLess(similarity("Preview pane crashes", "Preview colors look muted"), 0.5)
        issues = [
            {"number": 1, "title": "Crash in preview pane for large PDFs", "html_url": "https://example.test/1", "state": "open"},
            {"number": 2, "title": "Preview pane crashes on large PDF", "html_url": "https://example.test/2", "state": "closed", "pull_request": {}},
        ]
        self.assertEqual([i["number"] for i in duplicate_candidates(self.thread["name"], issues)], [1])
        issue = {"body": f"Imported\n\n{report_marker('123')}"}
        self.assertIs(linked_issue("123", [issue]), issue)
        self.assertIsNone(linked_issue("other", [issue]))
        self.starter["content"] += " Ask @maintainer."
        body = issue_body(self.thread, self.starter)
        self.assertIn("@\u200bmaintainer", body)
        self.assertNotIn("@maintainer", body)
        self.assertIn(report_marker("123"), body)

    def test_triage_duplicate_confirmed_and_already_checked(self):
        dup_client = FakeClient([self.starter])
        issues = [{"number": 7, "title": "Large PDF crashes the preview pane", "html_url": "https://github.com/lgse/strata/issues/7", "state": "open", "body": ""}]
        self.assertIsNone(triage_thread(dup_client, "bot", self.config, self.forum, self.thread, issues))
        self.assertFalse(dup_client.github_calls)
        self.assertEqual(dup_client.discord_calls[1][2]["applied_tags"], ["duplicate"])

        self.thread["applied_tags"] = ["confirmed"]
        ok_client = FakeClient([self.starter])
        created = triage_thread(ok_client, "bot", self.config, self.forum, self.thread, [])
        self.assertEqual(created["number"], 42)
        self.assertEqual(ok_client.github_calls[0][2]["labels"], ["bug", "from discord"])
        self.assertIn(report_marker("123"), ok_client.github_calls[0][2]["body"])

        self.thread["applied_tags"] = ["new"]
        checked = self.check(UNIQUE_TITLE)
        wait_client = FakeClient([self.starter, checked])
        self.assertIsNone(triage_thread(wait_client, "bot", self.config, self.forum, self.thread, []))
        self.assertFalse(wait_client.discord_calls or wait_client.github_calls)

    def check(self, title):
        return {"id": f"check-{title}", "author": {"id": "bot"}, "embeds": [{"title": title, "footer": {"text": CHECKED_FOOTER}}]}

    def test_moderator_approval_after_a_duplicate_check(self):
        issues = [{"number": 7, "title": "Large PDF crashes the preview pane", "html_url": "https://github.com/lgse/strata/issues/7", "state": "open", "body": ""}]
        for tags, checks, creates_issue, retagged in (
            (["confirmed"], [DUPLICATE_TITLE], True, None),
            (["ready"], [DUPLICATE_TITLE], False, None),
            (["confirmed"], [], False, ["duplicate"]),
            (["ready"], [UNIQUE_TITLE], False, ["duplicate"]),
        ):
            with self.subTest(tags=tags, checks=checks):
                thread = {**self.thread, "applied_tags": tags}
                client = FakeClient([self.starter, *map(self.check, checks)])
                triage_thread(client, "bot", self.config, self.forum, thread, list(issues))
                self.assertEqual(bool(client.github_calls), creates_issue)
                tag_edits = [payload["applied_tags"] for _, method, payload in client.discord_calls if method == "PATCH"]
                self.assertEqual(tag_edits, [retagged] if retagged else [])

    def test_archived_thread_is_reopened_only_to_write(self):
        self.thread["thread_metadata"] = {"archived": True}
        checked = self.check(UNIQUE_TITLE)
        issues = [{"number": 7, "title": "Large PDF crashes the preview pane", "html_url": "https://github.com/lgse/strata/issues/7", "state": "open", "body": ""}]
        dup_client = FakeClient([self.starter, checked])
        triage_thread(dup_client, "bot", self.config, self.forum, self.thread, issues)
        self.assertEqual([(method, payload.get("archived"), payload.get("applied_tags")) for _, method, payload in dup_client.discord_calls], [
            ("PATCH", False, None), ("POST", None, None), ("PATCH", None, ["duplicate"]), ("PATCH", True, None),
        ])
        self.assertEqual(dup_client.discord_calls[1][2]["embeds"][0]["title"], DUPLICATE_TITLE)

        self.thread["applied_tags"] = ["ready"]
        idle_client = FakeClient([self.starter, checked])
        triage_thread(idle_client, "bot", self.config, self.forum, self.thread, [])
        self.assertFalse(idle_client.discord_calls)

    def test_run_triages_remaining_threads_after_one_fails(self):
        threads = [{"id": thread_id, "parent_id": self.config.channel_id, "name": f"Report {thread_id}", "applied_tags": ["new"]} for thread_id in ("1", "2")]
        client = ForumClient(self.forum, threads, broken={"1"})
        log = io.StringIO()
        with redirect_stdout(log):
            self.assertEqual(run(client), 1)
        self.assertIn("::error::Could not triage Discord thread 1", log.getvalue())
        self.assertEqual([(path, method) for path, method, _ in client.discord_calls], [
            ("/channels/2/messages", "POST"), ("/channels/2", "PATCH"),
        ])


if __name__ == "__main__":
    unittest.main()
