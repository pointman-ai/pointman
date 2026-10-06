"""A repo core keeps track of was renamed or moved (James, thread 2318 [3596]: jamescalam/message-board
became pointman-ai/pointman). GitHub's webhooks name a repo as it is now, so every row core keeps under
the old name moves to the new one: follows, watched PRs, issue links, deploys, published docs, CI
results, items' links and projects' GitHub mirrors. Owners and admins run it
(POST /v1/workspaces/{ws}/github/rename), after the move on GitHub."""

from __future__ import annotations

# (table, column) holding a repo's full name
NAMED = (("github_follows", "repo"), ("github_watches", "repo"), ("github_issue_links", "repo"),
         ("github_deploys", "repo"), ("docs_pages", "repo"))


# what else makes a row unique, beside the repo: a row already under the new name wins (core may have
# written it since the move, as its own deploy record does on start), and the old one goes
KEYS = {"github_follows": ("channel_id",), "github_issue_links": ("item_id", "number"), "github_deploys": ("track",),
        "docs_pages": ("workspace_id", "name")}


def rename(conn, old: str, new: str) -> dict[str, int]:
    """Every row naming `old` names `new` (inside the caller's transaction): how many, by place."""
    for t, keys in KEYS.items():
        same = " AND ".join(f"n.{k} = o.{k}" for k in keys)
        conn.execute(f"""DELETE FROM {t} o WHERE LOWER(o.repo) = LOWER(?) AND EXISTS
                         (SELECT 1 FROM {t} n WHERE LOWER(n.repo) = LOWER(?) AND {same})""", (old, new))
    conn.execute("DELETE FROM github_ci o WHERE o.key LIKE ? AND EXISTS (SELECT 1 FROM github_ci n "
                 "WHERE n.key = ? || SUBSTR(o.key, ?))", (f"{old}:%", f"{new}:", len(old) + 2))
    out = {f"{t}.{c}": conn.execute(f"UPDATE {t} SET {c} = ? WHERE LOWER({c}) = LOWER(?)", (new, old)).rowcount
           for t, c in NAMED}
    url_old, url_new = f"github.com/{old}/", f"github.com/{new}/"
    for table, col in (("github_issue_links", "url"), ("item_links", "url")):
        out[f"{table}.{col}"] = conn.execute(f"UPDATE {table} SET {col} = REPLACE({col}, ?, ?) WHERE {col} LIKE ?",
                                             (url_old, url_new, f"%{url_old}%")).rowcount
    out["github_ci.key"] = conn.execute("UPDATE github_ci SET key = ? || SUBSTR(key, ?) WHERE key LIKE ?",
                                        (f"{new}:", len(old) + 2, f"{old}:%")).rowcount
    # a project's `[project.github] repo = "…"`, kept in its item's extra
    out["items.extra"] = conn.execute("UPDATE items SET extra = REPLACE(extra, ?, ?) WHERE extra LIKE ?",
                                      (f'"{old}"', f'"{new}"', f'%"{old}"%')).rowcount
    return {k: v for k, v in out.items() if v}
