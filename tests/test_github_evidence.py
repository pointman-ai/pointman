"""GitHub's deliveries as project evidence (server/github_evidence.py, thread 2065 [2120]–[2123]): each
delivery reaches core's projects.apply once, with the event, its detail and the refs it names in the
board-led projects of each workspace that sees the repo; a deploy covers the commits since the last."""

import subprocess

import pytest

from messageboard.server import db, github_evidence, project_evidence, projects
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_github import PR, gh  # noqa: F401  (a fixture)

MERGED = {**PR, "title": "MB-1 core model", "head": {"ref": "pm/MB-2-files"}, "body": "Part of MB-3. Fixes MB-4",
          "merged": True, "merge_commit_sha": "a" * 40}


@pytest.fixture
def applied(gh, monkeypatch):  # noqa: F811
    """The workspace has a board-led project MB and a Linear-led one SP; apply records its calls (and
    makes them)."""
    calls, real = [], project_evidence.apply

    def recording(conn, ws, event, detail, refs):
        calls.append((ws, event, detail, {r.ref: r.closes for r in refs}))
        return real(conn, ws, event, detail, refs)

    monkeypatch.setattr(project_evidence, "apply", recording)
    gh["db"] = gh["env"]["app"].state.ctx.db_path
    conn = db.connect(gh["db"])
    try:
        with db.transaction(conn):
            projects.create(conn, 1, None, level="project", title="Message Board", key="MB")
            projects.create(conn, 1, None, level="project", title="Spark", key="SP", team="spark")
            conn.execute("INSERT INTO teams (workspace_id, slug, spec) VALUES (1, 'spark', ?)",
                         (db.dumps({"title": "Spark", "led_by": "linear"}),))
    finally:
        conn.close()
    gh["calls"] = calls
    return gh


def test_reading_prs_reviews_deploys_and_releases():
    repo = {"full_name": "o/r", "default_branch": "main"}
    read = github_evidence.read
    assert [e.event for e in read("pull_request", {"repository": repo, "action": "opened", "pull_request": PR})] == [
        "pr.opened"]
    assert read("pull_request", {"repository": repo, "action": "closed", "pull_request": MERGED})[0].event == "pr.merged"
    stacked = {**MERGED, "base": {"ref": "pm/projects"}}             # into another branch: not done yet
    assert read("pull_request", {"repository": repo, "action": "closed", "pull_request": stacked}) == []
    assert read("pull_request", {"repository": repo, "action": "closed", "pull_request": PR})[0].event == "pr.closed"
    review = {"repository": repo, "action": "submitted", "pull_request": PR, "review": {"state": "changes_requested"}}
    assert read("pull_request_review", review)[0].event == "pr.changes_requested"
    assert read("pull_request_review", {**review, "review": {"state": "commented"}}) == []
    run = {"name": "Deploy", "conclusion": "success", "head_branch": "main", "head_sha": "b" * 40}
    assert read("workflow_run", {"repository": repo, "action": "completed", "workflow_run": run})[0].event == (
        "deploy.succeeded")
    for other in ({"name": "tests"}, {"conclusion": "failure"}, {"head_branch": "feature"}):
        assert read("workflow_run", {"repository": repo, "action": "completed", "workflow_run": {**run, **other}}) == []
    rel = {"tag_name": "v1.2.0", "body": "Fixes MB-9", "html_url": "u"}
    assert read("release", {"repository": repo, "action": "published", "release": rel})[0].event == "release.published"
    assert read("release", {"repository": repo, "action": "published", "release": {**rel, "prerelease": True}}) == []


def test_a_merged_pr_names_its_refs_once_with_closing_as_written(applied):
    send, calls = applied["send"], applied["calls"]
    send("pull_request", {"action": "closed", "pull_request": MERGED}, delivery="d-merge")
    assert calls == [(1, "pr.merged", calls[0][2], {"MB-1": True, "MB-2": True, "MB-3": False, "MB-4": True})]
    detail = calls[0][2]
    assert detail["url"] == PR["html_url"] and detail["delivery"] == "d-merge" and detail["sha"] == "a" * 40
    send("pull_request", {"action": "closed", "pull_request": MERGED}, delivery="d-merge")     # GitHub retries
    assert len(calls) == 1


def test_linear_led_projects_and_unknown_keys_are_left_alone(applied):
    send, calls = applied["send"], applied["calls"]
    send("pull_request", {"action": "opened", "pull_request": {**PR, "title": "SP-4 and XX-1 only"}})
    assert calls == []                                 # SP is Linear's (its own GitHub automation), XX isn't ours
    send("pull_request", {"action": "opened", "pull_request": {**PR, "title": "SP-4 and MB-7"}})
    assert [c[3] for c in calls] == [{"MB-7": True}]


def test_a_deploy_covers_the_commits_since_the_last_one(applied, monkeypatch):
    send, calls = applied["send"], applied["calls"]
    asked = []

    def commits(repo, base, head, installation, fallback=None):
        asked.append((repo, base, head))
        return {None: [fallback or ""], "1" * 40: ["Merge pull request #5 from x/MB-5-model", "Part of MB-6",
                                                   "Fixes MB-7 (#8)"]}[base]

    monkeypatch.setattr(github_evidence, "commit_messages", commits)

    def deploy(sha, message, delivery):
        return send("workflow_run", {"action": "completed", "workflow_run": {
            "name": "Deploy", "conclusion": "success", "head_branch": "main", "head_sha": sha,
            "html_url": f"https://github.com/o/r/actions/runs/{sha[:3]}", "head_commit": {"message": message}}},
            delivery=delivery)

    deploy("1" * 40, "Fixes MB-1", "d-deploy-1")         # the first: the deployed commit alone
    assert calls[-1][1:] == ("deploy.succeeded", calls[-1][2], {"MB-1": True})
    deploy("2" * 40, "whatever", "d-deploy-2")           # then everything since the last
    assert asked[-1] == ("jamescalam/message-board", "1" * 40, "2" * 40)      # the webhook's repo (test_github.REPO)
    assert calls[-1][3] == {"MB-5": True, "MB-6": False, "MB-7": True}
    assert calls[-1][2]["sha"] == "2" * 40


def test_core_records_its_own_deploy_once_per_commit(applied, tmp_path, monkeypatch):
    calls = applied["calls"]
    dbfile = applied["db"]
    deployed = tmp_path / "DEPLOYED"
    deployed.write_text("$Format:%H$\n")                 # a checkout, not an archive: nothing
    assert github_evidence.self_deploy(dbfile, deployed) == 0
    conn = db.connect(dbfile)
    try:
        with db.transaction(conn):
            conn.execute("""INSERT INTO github_installations (id, workspace_id, account, created_at)
                            VALUES (77, 1, 'pointman-ai', 0)""")          # core's own repo's owner
    finally:
        conn.close()
    monkeypatch.setattr(github_evidence, "commit_messages",
                        lambda repo, base, head, installation, fallback=None: ["Fixes MB-2", "MB-3 tidy"])
    deployed.write_text("c" * 40 + "\n")
    assert github_evidence.self_deploy(dbfile, deployed) == 0        # the first one only marks the place
    deployed.write_text("d" * 40 + "\n")
    assert github_evidence.self_deploy(dbfile, deployed) == 1
    assert calls[-1][1] == "deploy.succeeded" and calls[-1][3] == {"MB-2": True, "MB-3": True}
    assert calls[-1][2]["via"] == "core" and calls[-1][2]["delivery"] == "core:" + "d" * 40
    assert github_evidence.self_deploy(dbfile, deployed) == 0        # restarted on the same commit


def test_git_archive_writes_the_commit_into_deployed(tmp_path):
    root = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True).stdout.strip()
    head = subprocess.run(["git", "-C", root, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
    attrs = subprocess.run(["git", "-C", root, "check-attr", "export-subst", "src/messageboard/DEPLOYED"],
                           capture_output=True, text=True).stdout
    assert attrs.strip().endswith("set")
    shown = subprocess.run(["git", "-C", root, "show", "HEAD:src/messageboard/DEPLOYED"], capture_output=True, text=True)
    if shown.returncode != 0:
        pytest.skip("DEPLOYED isn't committed yet")
    out = subprocess.run(f"git -C {root} archive HEAD src/messageboard/DEPLOYED | tar -xOf -", shell=True,
                         capture_output=True, text=True).stdout.strip()
    assert out == head


def test_from_a_branch_to_a_deploy_the_items_move_themselves(gh, monkeypatch):  # noqa: F811
    """End to end, with core's apply: work starts with a branch, a bug or a task closes when its fix merges
    (or is committed to main), and a feature closes once it's merged and deployed."""
    send, dbfile = gh["send"], gh["env"]["app"].state.ctx.db_path
    conn = db.connect(dbfile)
    try:
        with db.transaction(conn):
            mb = projects.create(conn, 1, None, level="project", title="Message Board", key="MB")
            for title, kind in (("Core model", "feature"), ("Crash on start", "bug"), ("Typo", "bug"),
                                ("Docs", "task"), ("Readme", "task")):
                projects.create(conn, 1, None, level="task", title=title, kind_name=kind, parent_id=mb)
    finally:
        conn.close()

    def state(ref):
        conn = db.connect(dbfile)
        try:
            it = projects.item(conn, 1, ref)
            return it["category"]
        finally:
            conn.close()

    assert [state(f"MB-{n}") for n in (1, 2, 3, 4, 5)] == ["backlog"] * 5
    send("push", {"ref": "refs/heads/pm/MB-1-core-model", "created": True, "commits": []})
    assert state("MB-1") == "active"
    merged = {**PR, "number": 5, "title": "Core model", "head": {"ref": "pm/MB-1-core-model"}, "body": "Fixes MB-2",
              "merged": True, "merge_commit_sha": "e" * 40, "html_url": "https://github.com/o/r/pull/5"}
    send("pull_request", {"action": "closed", "pull_request": merged})
    assert (state("MB-1"), state("MB-2")) == ("active", "done")         # the feature waits for its deploy
    send("push", {"ref": "refs/heads/main", "commits": [
        {"id": "f" * 40, "message": "Fixes MB-3", "url": "https://github.com/o/r/commit/fff"},
        {"id": "9" * 40, "message": "Part of MB-4", "url": "https://github.com/o/r/commit/999"},
        {"id": "a" * 40, "message": "Fixes MB-5", "url": "https://github.com/o/r/commit/aaa"}]})
    # committed straight to main: a plain task closes on "Fixes" like a bug (MB-185)
    assert (state("MB-3"), state("MB-4"), state("MB-5")) == ("done", "active", "done")
    monkeypatch.setattr(github_evidence, "commit_messages", lambda *a, **k: [
        "Merge pull request #5 from o/pm/MB-1-core-model"])
    send("workflow_run", {"action": "completed", "workflow_run": {
        "name": "deploy", "conclusion": "success", "head_branch": "main", "head_sha": "e" * 40,
        "html_url": "https://github.com/o/r/actions/runs/1"}})
    assert state("MB-1") == "done"
