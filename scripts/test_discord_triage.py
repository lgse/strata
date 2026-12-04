import unittest

from discord_triage import (
    CHECKED_FOOTER, FORUMS, duplicate_candidates, issue_body, linked_issue, report_marker, similarity, triage_thread,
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
        checked = {"id": "m", "author": {"id": "bot"}, "embeds": [{"footer": {"text": CHECKED_FOOTER}}]}
        wait_client = FakeClient([self.starter, checked])
        self.assertIsNone(triage_thread(wait_client, "bot", self.config, self.forum, self.thread, []))
        self.assertFalse(wait_client.discord_calls or wait_client.github_calls)


if __name__ == "__main__":
    unittest.main()
