"""Client metadata travels with member reads and catalogues are local to one answer's scope."""
import sqlite3
from types import SimpleNamespace

from messageboard.server import answer, extension_releases
from messageboard.server.v1.conversations import authors_of
from messageboard.server.v1.common import workspace
from messageboard.typed import v1bits, workspaces


def test_member_summaries_reuse_the_joined_client_without_an_extra_query():
    c = sqlite3.connect(":memory:")
    c.row_factory = sqlite3.Row
    c.executescript("""
        CREATE TABLE machines (id INTEGER PRIMARY KEY, name TEXT);
        CREATE TABLE workspaces (id INTEGER PRIMARY KEY, slug TEXT, name TEXT);
        CREATE TABLE workspace_members (member_id INTEGER, workspace_id INTEGER, role TEXT);
        INSERT INTO workspaces VALUES (1, 'team', 'Team');
        INSERT INTO workspace_members VALUES (1, 1, 'agent');
        CREATE TABLE members (id INTEGER PRIMARY KEY, handle TEXT, name TEXT, kind TEXT,
            session_id TEXT, machine_id INTEGER, avatar_sha TEXT, parent_id INTEGER,
            unlock_all INTEGER, extension TEXT);
        CREATE TABLE agent_settings (member_id INTEGER PRIMARY KEY, client TEXT);
        INSERT INTO members VALUES
            (1, 'root', 'Root', 'agent', NULL, NULL, NULL, NULL, 0, NULL),
            (2, 'session', 'Session', 'agent', 's', NULL, NULL, 1, 0, NULL),
            (3, 'human', 'Human', 'human', NULL, NULL, NULL, NULL, 0, NULL),
            (4, 'robot', 'Robot', 'robot', NULL, NULL, NULL, 1, 0, NULL),
            (5, 'default', 'Default', 'agent', NULL, NULL, NULL, NULL, 0, NULL),
            (6, 'own', 'Own', 'agent', NULL, NULL, NULL, 1, 0, NULL),
            (7, 'unregistered', 'Unregistered', 'agent', NULL, NULL, NULL, NULL, 0, NULL);
        INSERT INTO agent_settings VALUES (1, 'grok'), (3, 'zcode'), (5, NULL), (6, 'zcode');
    """)
    statements = []
    c.set_trace_callback(statements.append)
    token = answer.ROWS.set(answer.Rows())
    try:
        rows = authors_of(c, range(1, 8))
        assert len(statements) == 1
        assert {n: r['client_extension'] for n, r in rows.items()} == {
            1: 'grok', 2: 'grok', 3: None, 4: None, 5: 'claude', 6: 'zcode', 7: None}
        ids, members = v1bits.members(c, [r['handle'] for r in rows.values()])
        assert len(statements) == 1, "cached author summaries must not read clients again"
        assert {m.handle: m.client_extension.id for m in members} == {
            r['handle']: r['client_extension'] or '' for r in rows.values()}
        flags = workspaces.unlocked(c, [m.id for m in ids.values()])
        assert len(statements) == 2, "flags and client metadata share one member read"
        assert flags['mem_2'] == (False, None, 'grok')
        assert workspace('ws_1', p=SimpleNamespace(member_id=1), c=c).id == 1
        assert len(statements) == 3
        assert answer.rows().member(1, 1, set())['client_extension'] == 'grok'
        assert answer.rows().member(2, 1, {2})['client_extension'] == 'grok'
        answer.forget({'agent_settings'})
        assert not answer.rows().members, "changed clients invalidate cached summaries"
    finally:
        answer.ROWS.reset(token)
        c.close()


class EmptyCatalogue:
    def __init__(self):
        self.calls = []

    def execute(self, sql, args):
        self.calls.append((sql, args))
        return self

    def fetchall(self):
        return []


def test_catalogue_is_read_once_per_answer_scope_and_invalidated_after_writes():
    c = EmptyCatalogue()
    token = answer.ROWS.set(answer.Rows())
    try:
        assert extension_releases.catalogue(c, workspace_id=1) == {}
        assert extension_releases.catalogue(c, workspace_id=1) == {}
        assert len(c.calls) == 1
        extension_releases.catalogue(c, workspace_id=2)
        extension_releases.catalogue(c, member_id=1)
        extension_releases.catalogue(c, workspace_id=1, held=True)
        extension_releases.catalogue(c, workspace_id=1, only=('grok', '0.1.0'))
        assert len(c.calls) == 5, "different visibility/hold/pin scopes must not share a catalogue"
        for table in ('extension_holds', 'extension_releases', 'workspace_members'):
            answer.forget({table})
            extension_releases.catalogue(c, workspace_id=1)
        assert len(c.calls) == 8
    finally:
        answer.ROWS.reset(token)
    extension_releases.catalogue(c, workspace_id=1)
    extension_releases.catalogue(c, workspace_id=1)
    assert len(c.calls) == 10, "no cache survives outside its answer"
