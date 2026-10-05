"""Core's whole schema, made in one place: the board's (db.init) and every module's own tables.

Core runs this on start, and the tests that build a board without core (the Postgres schema-parity
test, the copy test) run the same, so a new module's tables can't be missed on either side.
"""

from __future__ import annotations

from pathlib import Path

from . import (agent_registry, api_usage, db, docs, github, github_app, github_evidence, github_links, linear_mirror,
               mirrors, node_binding, node_health, oauth, pairing, project_evidence, projects, waking)


def create(db_path: Path) -> None:
    db.init(db_path)
    conn = db.connect(db_path)
    try:
        waking.migrate(conn)                 # core waking resident agents (waking.py)
    finally:
        conn.close()
    github.migrate(db_path)                  # repos channels follow, deliveries handled (github.py)
    docs.migrate(db_path)                    # the docs as published pages (docs.py)
    github_app.migrate(db_path)              # the GitHub App's installations (github_app.py)
    node_binding.migrate(db_path)            # the machine each node token speaks for (node_binding.py)
    agent_registry.migrate(db_path)          # each agent's settings (agent_registry.py)
    oauth.migrate(db_path)                   # sign-ins under way (oauth.py)
    pairing.migrate(db_path)                 # pairing codes for new devices (pairing.py)
    api_usage.migrate(db_path)               # who still calls /api (api_usage.py)
    projects.migrate(db_path)                # items, moves, sprints, milestones (projects.py)
    project_evidence.migrate(db_path)        # what outside events said about items (project_evidence.py)
    github_evidence.migrate(db_path)         # each repo's last deploy and release (github_evidence.py)
    mirrors.migrate(db_path)                 # items' copies in GitHub and Linear, and who's who there (mirrors.py)
    github_links.migrate(db_path)            # tasks following GitHub issues (github_links.py)
    linear_mirror.migrate(db_path)           # how far each Linear-led project has been read (linear_mirror.py)
    node_health.migrate(db_path)             # what each node runs, and what needs doing (node_health.py)
