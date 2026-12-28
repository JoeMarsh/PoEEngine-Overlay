# Release watch

The [workflow](../.github/workflows/release-watch.yml) runs on GitHub-hosted Linux every six hours at minute 23 UTC, after the main Overlay build and catalogue workflows, and on manual dispatch. The schedule takes effect on the default branch. The workflow never changes pins, signs, tags, uploads or publishes. It has no access to signing keys. It reads public repository metadata and executes the trusted Overlay main branch only.

## Alerts

With the default settings, a finding makes the check fail and adds a summary with links. In [GitHub notifications](https://github.com/settings/notifications), choose **Only notify for failed workflows** under Actions to suppress routine success notifications. That preference affects the entire GitHub account.

For deduplicated alerts, set the Overlay Actions repository variable `RELEASE_WATCH_ISSUES` to `true`. This authorises creating public issues assigned to the repository owner. A successful check creates nothing. One issue covers each new revision or affected workflow attempt and reason. Closing an issue acknowledges it without a daily reminder. The bot checks its own open and closed issues. The workflow itself fails on API, test, or notification errors. Issue assignment notifications use the owner's GitHub notification preferences. Issues are review requests only. Closing an issue never grants a release approval.

## What to review

- Compare the latest stable upstream release to the Preview fork. Check the fork against `data/sync_state.json`, the Overlay catalogue pin. This is a review signal. It cannot certify which PoB engine was bundled with an existing app. Uncertain diffs, renames affecting source files, and truncated file lists get reviewed. Documentation and image-only diffs are ignored.
- Inspect release, CI and sync runs in Overlay and Trade. The script checks the newest 100 runs per workflow, separating tag pushes from main builds and dispatches. Waiting approvals, failures, disabled workflows and runs inactive for three hours need attention. Open the linked run to review a real GitHub deployment gate.
- After the first stable release containing `overlay-update.json` in the latest 30 releases, check subsequent stable releases for the nonempty asset. To require a particular asset starting with the first signed rollout, set `OVERLAY_SIGNATURE_ASSET_PATTERN` to a matching regular expression such as `overlay-update[.]json`. The client and signing workflow remain responsible for signature verification.

## Test and recovery

Run `python -B -m unittest scripts.test_release_watch` for offline tests. Run `python -B scripts/release_watch.py` for a read-only live check. Manual dispatch defaults to dry run and never creates an issue in that mode. Checks with findings exit unsuccessfully in dry runs.

If the [schedule stops](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule), inspect Actions → Release watch and re-enable it. GitHub may disable public-repository schedules after 60 days without repository activity. Scheduled runs can also be delayed. A disabled workflow cannot alert on itself. Keep an independent check for missed runs if needed.
