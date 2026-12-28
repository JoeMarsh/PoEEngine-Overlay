"""Read public release metadata only. Never check out or execute upstream code."""
import argparse
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import time
from urllib import error, request

OVERLAY = "JoeMarsh/PoEEngine-Overlay"
TRADE = "JoeMarsh/PoEEngine-Trade"
FORK = "JoeMarsh/PathOfBuilding-PoE2"
UPSTREAM = "PathOfBuildingCommunity/PathOfBuilding-PoE2"
OWNER = OVERLAY.split("/")[0]
TRACKED = (
    (OVERLAY, "release.yml"), (OVERLAY, "sync-ecosystem.yml"),
    (TRADE, "publish-cws.yml"), (TRADE, "sync-from-engine.yml"), (TRADE, "ci.yml"),
)
ROOT = Path(__file__).resolve().parents[1]
SHA = re.compile("[0-9a-f]{40}")
TAG = re.compile(r"v?\d+\.\d+\.\d+(?:[.-][A-Za-z0-9.-]+)?")
UTC = dt.timezone.utc


def api(path, payload=None):
    if not path.startswith("repos/") or (payload is not None and path != f"repos/{OVERLAY}/issues"):
        raise ValueError("Unexpected endpoint")
    headers = {"Accept":"application/vnd.github+json", "User-Agent":"PoEEngine-release-watch"}
    token = os.environ.get("GH_TOKEN")
    if token:
        headers["Authorization"] = "Bearer " + token
    data = None if payload is None else json.dumps(payload).encode()
    if data is not None:
        headers["Content-Type"] = "application/json"
    for attempt in range(3):
        try:
            req = request.Request("https://api.github.com/" + path, data=data, headers=headers)
            with request.urlopen(req, timeout=20) as response:
                return None if response.status == 204 else json.load(response)
        except error.URLError as exc:
            code = getattr(exc, "code", 0)
            if data is not None or attempt == 2:
                raise
            if code in (403, 404) and not path.startswith(f"repos/{OVERLAY}/") and "Authorization" in headers:
                # The repository token can be limited to Overlay. Other endpoints are public.
                del headers["Authorization"]
            elif code and code < 500 and code != 429:
                raise
            else:
                time.sleep(2 ** attempt)


def checked(value, pattern=SHA):
    if not pattern.fullmatch(value):
        raise ValueError("Invalid version identifier")
    return value


def relevant(diff):
    if diff["status"] in ("behind", "identical"):
        return False
    files = diff["files"]
    # The GitHub compare API caps the file list at 300. Request review on uncertainty.
    if not files or len(files) >= 300:
        return True
    for change in files:
        for path in (change["filename"], change.get("previous_filename", "")):
            if path.startswith(("src/", "runtime/")) and not path.startswith(
                ("src/Assets/", "src/Help/", "src/Locales/")
            ) and not path.lower().endswith((".png", ".jpg", ".dds", ".md")):
                return True
    return False


def preview_checks(get, pin):
    latest = get(f"repos/{UPSTREAM}/releases/latest")
    tag = checked(latest["tag_name"], TAG)
    upstream = checked(get(f"repos/{UPSTREAM}/commits/{tag}")["sha"])
    head = checked(get(f"repos/{FORK}/branches/poeengine-1.0")["commit"]["sha"])
    for kind, base, candidate, label in (
        ("upstream", head, upstream, f"upstream PoB2 {tag}"),
        ("fork", pin, head, f"Preview {head[:10]} for Overlay and Trade"),
    ):
        if base == candidate:
            continue
        compare = f"{FORK}/compare/{base}...{candidate}"
        diff = get("repos/" + compare)
        if relevant(diff) or (kind == "fork" and diff["status"] in ("behind", "diverged")):
            yield (f"{kind}-{candidate}", f"Review {label}",
                   f"I found a change relative to {base[:10]}. [Compare revisions](https://github.com/{compare}). "
                   "Review the calculation, import and data changes before updating the fork or app pins. "
                   "Run the comparison tests before approving a release.")


def run_checks(get, repo, workflow, now):
    url = f"repos/{repo}/actions/workflows/{workflow}"
    state = get(url)["state"]
    if state != "active":
        yield (f"disabled-{repo}-{workflow}-{state}", f"Check disabled workflow {workflow}",
               f"I found an inactive [workflow](https://github.com/{repo}/actions/workflows/{workflow}) in {repo}.")
        return
    runs = get(url + "/runs?per_page=100")["workflow_runs"]
    seen = set()
    for run in sorted(runs, key=lambda x:x["id"], reverse=True):
        if run["event"] not in ("push", "workflow_dispatch", "schedule", "repository_dispatch"):
            continue
        ref = run.get("head_branch") or ""
        if run["event"] == "push" and ref != "main" and not TAG.fullmatch(ref):
            continue
        channel = "tag" if TAG.fullmatch(ref) else run["event"]
        status, conclusion = run["status"], run.get("conclusion")
        if conclusion in ("skipped", "cancelled", "neutral"):
            continue
        if status in ("waiting", "action_required") or conclusion == "action_required":
            reason = "Approval needed"
        elif channel in seen:
            continue
        elif status == "completed":
            seen.add(channel)
            if conclusion == "success":
                continue
            reason = "Failure"
        else:
            started = dt.datetime.fromisoformat(run["updated_at"].replace("Z", "+00:00"))
            if now - started < dt.timedelta(hours=3):
                continue
            reason = "Stalled run"
        run_id = int(run["id"])
        attempt = int(run.get("run_attempt", 1))
        yield (f"{repo}-{run_id}-{attempt}-{reason}", f"{reason} in {repo.split('/')[-1]} {workflow}",
               f"I found a run that needs attention. [Review run {run_id}](https://github.com/{repo}/actions/runs/{run_id}).")


def signature_check(get, pattern):
    releases = get(f"repos/{OVERLAY}/releases?per_page=30")
    stable = [r for r in releases if not r["draft"] and not r["prerelease"]]
    if not stable:
        raise ValueError("No published stable releases")
    release = max(stable, key=lambda r:r["published_at"])
    if not pattern:
        # Legacy builds have no signed envelope. Require it after the first rollout.
        if not any(a["name"] == "overlay-update.json" for r in stable for a in r["assets"]):
            return
        pattern = r"overlay-update\.json"
    tag = checked(release["tag_name"], TAG)
    if not any(re.fullmatch(pattern, a["name"]) and a["size"] > 0 for a in release["assets"]):
        yield (f"signature-{tag}", f"Check missing updater signature for {tag}",
               f"I couldn't find the expected signature asset on the [release](https://github.com/{OVERLAY}/releases/tag/{tag}).")


def scan(get, pin, now, pattern):
    checks = [("Preview",preview_checks(get,checked(pin))), ("signing",signature_check(get,pattern))]
    checks.extend((f"{r} {w}",run_checks(get,r,w,now)) for r,w in TRACKED)
    for name, check in checks:
        try:
            yield from check
        except (OSError, KeyError, TypeError, ValueError, re.error) as exc:
            print(f"Check failed for {name} ({type(exc).__name__}, HTTP {getattr(exc,'code','n/a')})")
            yield ("monitor-"+name, "Release watch failed for "+name,
                   "I couldn't verify this source. Check the watch log and GitHub API access.")


def check_assignment(call=api):
    # GitHub returns 204 for an eligible assignee and 404 otherwise.
    call(f"repos/{OVERLAY}/assignees/{OWNER}")
    print(f"Assigned issue alerts enabled. GitHub confirmed {OWNER} can be assigned.")


def report(findings, post=False, call=api):
    if not findings:
        print("No outstanding release checks.")
        return 0
    known = set()
    if post:
        for page in range(1, 21):
            issues = call(f"repos/{OVERLAY}/issues?state=all&creator=github-actions%5Bbot%5D&per_page=100&page={page}")
            for issue in issues:
                if issue["user"]["login"] == "github-actions[bot]" and "pull_request" not in issue:
                    known.update(re.findall(r"<!-- release-watch:([a-f0-9]{64}) -->", issue.get("body") or ""))
            if len(issues) < 100:
                break
        else:
            raise RuntimeError("Issue history too large to safely deduplicate")
    for key, title, body in findings:
        print(title, body)
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a", encoding="utf-8") as out:
                print(f"### {title}\n\n{body}\n", file=out)
        if not post:
            if os.environ.get("GITHUB_ACTIONS") == "true":
                print(f"::error::{title}. Check the job summary.")
            continue
        fingerprint = hashlib.sha256(key.encode()).hexdigest()
        if fingerprint in known:
            continue
        run = int(os.environ["GITHUB_RUN_ID"])
        link = f"https://github.com/{OVERLAY}/actions/runs/{run}"
        issue = call(f"repos/{OVERLAY}/issues", {
            "title": "[Release watch] " + title,
            "body": f"{body}\n\n[Monitor log]({link}). I haven't changed or published anything. "
                    f"Close this issue to acknowledge this event.\n\n<!-- release-watch:{fingerprint} -->",
            "assignees": [OWNER],
        })
        if not any(u["login"] == OWNER for u in issue["assignees"]):
            raise RuntimeError("GitHub did not assign the release alert")
        known.add(fingerprint)
    return int(any(key.startswith("monitor-") for key,_,_ in findings) or not post)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--notify", action="store_true")
    args = parser.parse_args()
    if args.notify and (os.getenv("GITHUB_REPOSITORY") != OVERLAY or os.getenv("GITHUB_REF") != "refs/heads/main"):
        raise SystemExit("Notifications are restricted to the Overlay default branch")
    if args.notify:
        check_assignment()
    else:
        print("Read-only run. Issue alerts disabled.")
    pin = json.loads((ROOT / "data/sync_state.json").read_text(encoding="utf-8-sig"))["pob2Commit"]
    problems = list(scan(api, pin, dt.datetime.now(UTC), os.getenv("SIGNATURE_ASSET_PATTERN")))
    raise SystemExit(report(problems, args.notify))
