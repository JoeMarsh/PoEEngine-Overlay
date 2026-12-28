import contextlib
import io
import datetime as dt
import os
import unittest
from unittest.mock import patch

from scripts import release_watch as watch


NOW = dt.datetime(2026, 12, 28, 12, tzinfo=dt.timezone.utc)
PIN, UPSTREAM, HEAD = ("a"*40, "b"*40, "c"*40)


def run(n, branch="main", status="completed", conclusion="success", age=1):
    return {"id":n, "head_branch":branch, "status":status, "conclusion":conclusion,
            "event":"push", "updated_at":(NOW-dt.timedelta(hours=age)).isoformat()}


def states(*runs):
    def get(path):
        return {"workflow_runs":runs} if "/runs?" in path else {"state":"active"}
    return list(watch.run_checks(get,watch.OVERLAY,"release.yml",NOW))


class ReleaseWatch(unittest.TestCase):
    def setUp(self):
        capture = contextlib.redirect_stdout(io.StringIO())
        capture.__enter__()
        self.addCleanup(capture.__exit__,None,None,None)
        env = patch.dict(os.environ, {"GITHUB_STEP_SUMMARY":""})
        env.start()
        self.addCleanup(env.stop)

    def test_upstream_already_included(self):
        def get(path):
            if "/branches/" in path:
                return {"commit":{"sha":PIN}}
            if "/commits/" in path:
                return {"sha":UPSTREAM}
            if "/compare/" in path:
                self.assertTrue(path.endswith(PIN+"..."+UPSTREAM))
                return {"status":"behind"}
            return {"tag_name":"v0.28.0"}
        self.assertEqual(list(watch.preview_checks(get,PIN)), [])

    def test_new_release_and_fork(self):
        def get(path):
            if "/branches/" in path:
                return {"commit":{"sha":HEAD}}
            if "/commits/" in path:
                return {"sha":UPSTREAM}
            if "/compare/" in path:
                return {"status":"diverged", "files":[{"filename":"src/Modules/CalcOffence.lua"}]}
            return {"tag_name":"v0.29.0"}
        results = list(watch.preview_checks(get,PIN))
        self.assertEqual([x[0] for x in results], ["upstream-"+UPSTREAM, "fork-"+HEAD])

    def test_assets_and_docs_skip_review(self):
        diff = {"status":"ahead","files":[{"filename":"src/Assets/icon.png"},{"filename":"README.md"}]}
        self.assertFalse(watch.relevant(diff))
        diff["files"][0]["previous_filename"] = "src/Data/Gems.lua"
        self.assertTrue(watch.relevant(diff))

    def test_truncated_diff(self):
        self.assertTrue(watch.relevant({"status":"ahead","files":[{"filename":"README.md"}]*300}))

    def test_recovered_main_does_not_hide_failed_tag(self):
        problems = states(run(4),run(3,"v1.0.0",conclusion="failure"),run(2,conclusion="failure"))
        self.assertEqual(len(problems),1)
        self.assertIn("runs/3",problems[0][2])

    def test_approval_and_stall(self):
        self.assertEqual(len(states(run(8),run(7,status="waiting",conclusion=None))),1)
        self.assertFalse(states(run(5,status="queued",conclusion=None)))
        self.assertIn("Stalled",states(run(5,status="queued",conclusion=None,age=4))[0][1])

    def test_pull_request_is_ignored(self):
        self.assertFalse(states(dict(run(2,conclusion="failure"),event="pull_request")))

    def test_missing_signature_is_opt_in(self):
        def get(path):
            return [{"tag_name":"v0.1.1","assets":[{"name":"file.sig","size":12}],
                     "published_at":"2026-12-01","draft":False,"prerelease":False}]
        self.assertFalse(list(watch.signature_check(get,None)))
        self.assertFalse(list(watch.signature_check(get,r".*\.sig")))
        self.assertEqual(len(list(watch.signature_check(get,r".*\.zip\.sig"))),1)

    def test_signature_required_after_rollout(self):
        releases = [
            {"tag_name":"v0.1.2","assets":[{"name":"overlay-update.json","size":512}],
             "published_at":"2026-12-02","draft":False,"prerelease":False},
            {"tag_name":"v0.1.3","assets":[],
             "published_at":"2026-12-03","draft":False,"prerelease":False}]
        self.assertEqual(len(list(watch.signature_check(lambda _:releases,None))),1)
        releases[1]["draft"] = True
        self.assertFalse(list(watch.signature_check(lambda _:releases,None)))

    @patch.dict(os.environ, {"GITHUB_RUN_ID":"88"})
    def test_one_assigned_issue_even_after_acknowledgement(self):
        issues = []
        def call(path, payload=None):
            if payload is None:
                return issues
            self.assertEqual(path,"repos/JoeMarsh/PoEEngine-Overlay/issues")
            self.assertEqual(payload["assignees"],[watch.OWNER])
            issue = dict(payload, user={"login":"github-actions[bot]"}, state="closed",
                         assignees=[{"login":watch.OWNER}])
            issues.append(issue)
            return issue
        findings = states(run(5,conclusion="failure"))
        self.assertEqual(watch.report(findings,True,call),0)
        self.assertEqual(watch.report(findings,True,call),0)
        self.assertEqual(len(issues),1)
        watch.report(states(run(6,conclusion="failure")),True,call)
        self.assertEqual(len(issues),2)

    def test_success_and_dry_run_never_write(self):
        self.assertEqual(watch.report([],True,self.fail),0)
        self.assertEqual(watch.report(states(run(1,conclusion="failure")),False,self.fail),1)

    def test_assignment_check_is_read_only(self):
        requests = []
        watch.check_assignment(requests.append)
        self.assertEqual(requests, ["repos/JoeMarsh/PoEEngine-Overlay/assignees/JoeMarsh"])

    @patch.dict(os.environ, {"GITHUB_RUN_ID":"88"})
    def test_approval_is_assigned_and_silent_rejection_fails(self):
        def call(path, payload=None):
            if payload is None:
                return []
            self.assertIn("Approval needed", payload["title"])
            self.assertEqual(payload["assignees"], ["JoeMarsh"])
            self.assertIn("/actions/runs/42", payload["body"])
            return {"assignees":[]}
        with self.assertRaisesRegex(RuntimeError, "did not assign"):
            watch.report(states(run(42,status="waiting",conclusion=None)), True, call)

    def test_api_failure_is_visible(self):
        def broken(path):
            raise OSError()
        results = list(watch.scan(broken,PIN,NOW,None))
        self.assertEqual(len(results),1+len(watch.TRACKED)+1)
        self.assertTrue(all(k.startswith("monitor-") for k,_,_ in results))

    def test_invalid_ref_is_rejected(self):
        with self.assertRaises(ValueError):
            watch.checked("v1.2.3/../../",watch.TAG)
