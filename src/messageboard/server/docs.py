"""The developer docs as pages, published through the Spacesheep integration (James, thread 868
[1922]; loupe, [1923]): the apps open a doc link as its rendered page, not a Markdown file on GitHub.

- **When:** a push to main that changes `docs/dev` (the GitHub App's push event), or someone asking
  (`POST /v1/workspaces/{ws}/docs/publish`). Core queues one `docs.publish` job; a newer push while
  it waits only moves it to the newer commit.
- **Where:** a node with the Spacesheep extension and a checkout of the repo
  (agent/docs_publish.py). It builds the docs at that commit with `docs/dev/tools/build.py` and
  redeploys only the pages that changed, as the owner, whose Spacesheep sign-in it uses.
- **What core keeps:** each page's name, source file, title, URL, space and hash (`docs_pages`), so
  `GET /v1/workspaces/{ws}/docs` lists them and the apps turn a GitHub doc link into its page, and
  the next build knows what's changed.
"""

from __future__ import annotations

import re

from ..env import env
from . import db

KIND = "docs.publish"
FOLDER = "docs/dev/"
GITHUB = "https://github.com/{repo}/blob/{branch}/{path}"
NAME = re.compile(r"^[a-z0-9][a-z0-9-]{0,63}$")

SCHEMA = """
CREATE TABLE IF NOT EXISTS docs_pages (           -- the docs as published pages (docs.py)
    workspace_id INTEGER NOT NULL,
    name TEXT NOT NULL,                         -- overview, extensions… (index: the docs' index page)
    repo TEXT NOT NULL,                         -- owner/name
    source TEXT,                                -- docs/dev/extensions.md (none for the index)
    title TEXT,
    url TEXT NOT NULL,                          -- its page on Spacesheep
    space TEXT,
    sha TEXT,                                   -- the HTML last published, so a build knows what changed
    commit_sha TEXT,
    published_at REAL NOT NULL,
    PRIMARY KEY (workspace_id, name)
);
"""


def migrate(db_path) -> None:
    """SQLite's table (Postgres has it in pg.SCHEMA)."""
    conn = db.connect(db_path)
    try:
        if not db.is_postgres(conn):
            conn.executescript(SCHEMA)
    finally:
        conn.close()


def repo() -> str:
    """The repo whose docs are published: this one, unless MB_DOCS_REPO names another."""
    return env("DOCS_REPO") or "jamescalam/message-board"


def pages(conn, workspace_id: int = 1) -> list:
    return conn.execute("SELECT * FROM docs_pages WHERE workspace_id = ? ORDER BY name = 'index' DESC, name",
                        (workspace_id,)).fetchall()


def queue(conn, *, commit: str, member_id: int, by: str, workspace_id: int = 1) -> int:
    """A docs.publish job for this commit ("main": whatever main is when the node starts), or the
    one already waiting, moved to it."""
    known = {r["name"]: {"url": r["url"], "space": r["space"], "sha": r["sha"]} for r in pages(conn, workspace_id)}
    owner = conn.execute("SELECT handle FROM members WHERE id = ?", (db.owner_member(conn),)).fetchone()["handle"]
    params = {"repo": repo(), "commit": commit, "person": owner, "pages": known}
    waiting = conn.execute("SELECT id FROM requests WHERE kind = ? AND status = 'queued' AND workspace_id = ? "
                           "ORDER BY id LIMIT 1", (KIND, workspace_id)).fetchone()
    t = db.now()
    if waiting:
        conn.execute("UPDATE requests SET params = ?, updated_at = ? WHERE id = ?",
                     (db.dumps(params), t, waiting["id"]))
        return waiting["id"]
    return conn.execute("""INSERT INTO requests (kind, params, created_by, member_id, workspace_id, created_at,
                                                 updated_at) VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id""",
                        (KIND, db.dumps(params), by, member_id, workspace_id, t, t)).fetchone()[0]


def on_push(conn, payload: dict) -> int | None:
    """GitHub's push event: to the docs repo's default branch, touching docs/dev, queues a publish."""
    r = payload.get("repository") or {}
    branch = r.get("default_branch") or "main"
    if (r.get("full_name") or "").lower() != repo().lower() or payload.get("ref") != f"refs/heads/{branch}":
        return None
    touched = [p for c in payload.get("commits") or [] for k in ("added", "modified", "removed")
               for p in c.get(k) or []]
    if not any(p.startswith(FOLDER) for p in touched) or not re.fullmatch(r"[0-9a-f]{40}", payload.get("after") or ""):
        return None
    from . import github

    return queue(conn, commit=payload["after"], member_id=github.member(conn), by="github")


def on_done(conn, row) -> None:
    """The node published: keep each page it reports (all of them, changed or not)."""
    result = db.loads(row["result"], {}) or {}
    params = db.loads(row["params"], {}) or {}
    t = db.now()
    for p in result.get("pages") or []:
        name, url = str(p.get("name") or ""), str(p.get("url") or "")
        if not NAME.match(name) or not url.startswith("https://"):
            continue
        conn.execute("""INSERT INTO docs_pages (workspace_id, name, repo, source, title, url, space, sha, commit_sha,
                                                published_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                        ON CONFLICT (workspace_id, name) DO UPDATE SET repo = excluded.repo, source = excluded.source,
                            title = excluded.title, url = excluded.url, space = excluded.space, sha = excluded.sha,
                            commit_sha = excluded.commit_sha,
                            published_at = CASE WHEN docs_pages.sha = excluded.sha THEN docs_pages.published_at
                                                ELSE excluded.published_at END""",
                     (row["workspace_id"], name, params.get("repo") or repo(), p.get("source"), p.get("title"), url,
                      p.get("space"), p.get("sha"), result.get("commit"), t))


def github_url(row) -> str | None:
    return GITHUB.format(repo=row["repo"], branch="main", path=row["source"]) if row["source"] else None
