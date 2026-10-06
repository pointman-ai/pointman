"""A repo core keeps track of was renamed or moved (James, thread 2318 [3596]: jamescalam/message-board
became pointman-ai/pointman). GitHub's webhooks name a repo as it is now, so every row core keeps under
the old name moves to the new one: follows, watched PRs, issue links, deploys, published docs, CI
results, items' links and projects' GitHub mirrors. Owners and admins run it
(POST /v1/workspaces/{ws}/github/rename), after the move on GitHub."""

from __future__ import annotations

# (table, column) holding a repo's full name
NAMED = (("github_follows", "repo"), ("github_watches", "repo"), ("github_issue_links", "repo"),
         ("github_deploys", "repo"), ("docs_pages", "repo"))


def rename(conn, old: str, new: str) -> dict[str, int]:
    """Every row naming `old` names `new` (inside the caller's transaction): how many, by place."""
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
