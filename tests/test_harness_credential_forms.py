"""Process-free harness forms, with a fake catalogue and a small SQL store.

These tests exercise core's queries and typed output without a Postgres service. Manifest validation
is covered separately: the fake catalogue supplies already-validated models, as it does in production.
"""
import json
import sqlite3
from pathlib import Path
from types import SimpleNamespace

import pytest

from messageboard.extensions import manifest
from messageboard.server import board, db, ext_commands, ext_vault, extension_releases, node_binding
from messageboard.server.v1 import people, secrets
from messageboard.server.v1.common import ApiError
from messageboard.typed.nodes import node_pb


class SqlStore(sqlite3.Connection):
    """Only the transaction entry point differs from core's Postgres connection."""
    def begin(self):
        self.execute("BEGIN")


@pytest.fixture
def store(monkeypatch):
    c = sqlite3.connect(":memory:", factory=SqlStore, isolation_level=None)
    c.row_factory = sqlite3.Row
    c.executescript("""
        CREATE TABLE machines (id INTEGER PRIMARY KEY, name TEXT);
        INSERT INTO machines VALUES (1, 'studio'), (2, 'nixos');
        CREATE TABLE node_health (workspace_id INTEGER, machine_id INTEGER, parts TEXT);
        CREATE TABLE node_machines (token_id INTEGER, machine_id INTEGER, bound_at REAL);
        INSERT INTO node_machines VALUES (7, 1, 0);
        CREATE TABLE tokens (id INTEGER, name TEXT, member_id INTEGER, kind TEXT);
        INSERT INTO tokens VALUES (7, 'mac', 8, 'node');
        CREATE TABLE agents (name TEXT, last_seen REAL, info TEXT);
        INSERT INTO agents VALUES ('mac', 0, '{"hostname":"studio"}');
        CREATE TABLE machine_keys (token_name TEXT, machine_id INTEGER, opens TEXT);
        CREATE TABLE members (id INTEGER, handle TEXT, kind TEXT, session_id TEXT, despawned_at REAL);
        CREATE TABLE agent_settings (member_id INTEGER PRIMARY KEY, workspace_id INTEGER NOT NULL, machine_id INTEGER,
                                     folder TEXT, harness TEXT NOT NULL DEFAULT 'claude', model TEXT,
                                     mcp TEXT NOT NULL DEFAULT 'board', resident INTEGER NOT NULL DEFAULT 0,
                                     profile TEXT, limits TEXT, source TEXT NOT NULL, updated_at REAL NOT NULL,
                                     updated_by INTEGER);
        CREATE TABLE usage (machine_id INTEGER NOT NULL, session_id TEXT NOT NULL, hour REAL NOT NULL,
                            model TEXT NOT NULL, tool TEXT NOT NULL DEFAULT 'claude', cwd TEXT, input INTEGER NOT NULL DEFAULT 0,
                            output INTEGER NOT NULL DEFAULT 0, cache_read INTEGER NOT NULL DEFAULT 0,
                            cache_write INTEGER NOT NULL DEFAULT 0, turns INTEGER NOT NULL DEFAULT 0,
                            active_seconds REAL NOT NULL DEFAULT 0, updated_at REAL NOT NULL,
                            PRIMARY KEY (machine_id, session_id, hour, model));
        CREATE TABLE resident_sessions (machine_id INTEGER, member_id INTEGER, state TEXT, state_since REAL);
        CREATE TABLE machine_sessions (machine_id INTEGER, member_id INTEGER, name TEXT, session_id TEXT,
                                      ram_mb REAL, procs INTEGER, top TEXT, scratch_mb REAL,
                                      scratch_partial INTEGER, seen_at REAL);
        CREATE TABLE workspace_members (member_id INTEGER, workspace_id INTEGER);
        INSERT INTO workspace_members VALUES (8, 1);
        CREATE TABLE vault_items (id INTEGER PRIMARY KEY, name TEXT, workspace_id INTEGER, revoked_at REAL);
        CREATE TABLE secrets (id INTEGER PRIMARY KEY, item_id INTEGER, version INTEGER, status TEXT, expires_at REAL);
        CREATE TABLE secret_seals (secret_id INTEGER, machine_id INTEGER, sealed TEXT);
    """)
    base = manifest.load(Path(__file__).parent / "fixtures/extensions/codex/extension.toml")
    # A fake trusted catalogue entry isolates the server from the independently owned manifest validator.
    form = manifest.Credential(id="key", title="API key", item="codex.key", help="Paste your API key")
    command = manifest.Command(kind="codex.add", title="Add API key", params={"type": "object"},
                               slash="add", form="key")
    harness = base.model_copy(update={"credentials": [form], "commands": [command]})
    catalogue = {"codex": SimpleNamespace(manifest=harness),
                 "rota": SimpleNamespace(manifest=SimpleNamespace(harness=None))}
    monkeypatch.setattr(extension_releases, "catalogue",
                        lambda conn, *, workspace_id: catalogue if workspace_id == 1 else {})
    monkeypatch.setattr(ext_commands, "manifests", lambda *a: {"codex": harness})
    yield c, harness
    c.close()


def health(c, *ids, workspace=1, machine=1):
    c.execute("DELETE FROM node_health WHERE workspace_id = ? AND machine_id = ?", (workspace, machine))
    c.execute("INSERT INTO node_health VALUES (?, ?, ?)",
              (workspace, machine, json.dumps([{"id": i, "version": "9.0"} for i in ids])))


def item(c, ident, name, *, machine=1, workspace=1, status="ready", expires=None, revoked=None):
    c.execute("INSERT INTO vault_items VALUES (?, ?, ?, ?)", (ident, name, workspace, revoked))
    c.execute("INSERT INTO secrets VALUES (?, ?, 1, ?, ?)", (ident, ident, status, expires))
    if machine:
        c.execute("INSERT INTO secret_seals VALUES (?, ?, 'opaque')", (ident, machine))


def test_harness_health_enables_form_commands_and_vault_following(store):
    c, _ = store
    health(c, "harness/codex")
    item(c, 1, "codex.key")
    assert ext_commands.machines_with(c, 1, "codex") == ["studio"]
    assert ext_vault.machines_for_item(c, "codex.key") == {"studio"}
    (command,) = ext_commands.listing(None, c, 1)
    assert command["verbs"] == [{"name": "add", "summary": "Add API key", "machines": "one", "required": [],
                                 "form": "key"}, {"name": "migrate", "summary": "Move every Codex CLI agent on one "
                                 "model to another", "machines": "any", "required": ["old", "new"]}]
    assert ext_commands.machines_with(c, 2, "codex") == []
    with pytest.raises(board.BoardError, match="in the app"):
        ext_commands.run(c, None, None, "/codex add", channel_id=1, workspace_id=1)


def test_arbitrary_harness_health_does_not_authorize_extension_secrets(store):
    c, _ = store
    health(c, "harness/rota", "harness/unknown")
    assert ext_commands.machines_with(c, 1, "rota") == []
    assert ext_commands.machines_with(c, 1, "unknown") == []
    item(c, 1, "rota.work")
    assert ext_vault.machines_for_item(c, "rota.work") == set()
    health(c, "extension/rota")
    assert ext_commands.machines_with(c, 1, "rota") == ["studio"]


def test_vault_harness_access_keeps_namespace_and_node_binding(store, monkeypatch):
    c, _ = store
    health(c, "harness/codex", "harness/rota")
    p = SimpleNamespace(token_id=7, token_kind="node", member_id=8)
    assert secrets._for_extension(c, p, "studio", "codex") == ("studio", 1)
    for ext in ("rota", "unknown"):
        with pytest.raises(ApiError) as e:
            secrets._for_extension(c, p, "studio", ext)
        assert e.value.status == 403
    # Use the real binding check and the strict policy, with just audit persistence faked.
    monkeypatch.setattr(node_binding, "enforcing", lambda: True)
    monkeypatch.setattr(node_binding.audit, "by", lambda *a, **k: None)
    health(c, "harness/codex", machine=2)
    with pytest.raises(ApiError) as e:
        secrets._for_extension(c, p, "nixos", "codex")
    assert e.value.status == 403


def test_node_vault_lists_only_the_harnesses_own_namespace(store, monkeypatch):
    c, _ = store
    health(c, "harness/codex", "harness/rota")
    item(c, 1, "codex.key")
    item(c, 2, "rota.work")
    item(c, 3, "codex.elsewhere", machine=2)
    p = SimpleNamespace(token_id=7, token_kind="node", member_id=8)
    followed = []
    monkeypatch.setattr(ext_vault, "follow", lambda *args: followed.append(args[1:]))
    assert secrets.node_vault("studio", "codex.", p, c) == [{"name": "codex.key", "version": 1}]
    assert followed == [(1, "studio", "codex")]
    with pytest.raises(ApiError) as e:
        secrets.node_vault_seal("rota.work", "studio", extension=None, p=p, c=c)
    assert e.value.status == 403
    with pytest.raises(ApiError) as e:
        secrets.node_vault("studio", "rota.", p, c)
    assert e.value.status == 403


def test_catalogue_forms_reach_typed_nodes_without_a_running_host(store):
    c, harness = store
    health(c, "harness/codex", "harness/unknown")
    forms = people.harness_extensions(c, 1, "studio", {"codex": harness})
    out = people.node_extensions(None, {}, forms)
    assert len(out) == 1 and out[0]["state"] == "installed"
    (n,) = people.nodes_out(c, SimpleNamespace(streams=None), 1)
    typed = node_pb(c, n)
    (form,) = typed.extensions[0].credentials
    assert form.id == "key" and form.secret.name == "codex.key" and form.needed == 1 and form.have == 0
    assert people.harness_extensions(c, 2, "studio", {"codex": harness}) == []
    assert people.harness_extensions(c, 1, "nixos", {"codex": harness}) == []
    # Catalogue forms replace stale host forms, without mutating the stream's dictionaries.
    stream = {"extensions": [{"id": "codex", "credentials": [{"id": "old"}]}]}
    merged = people.node_extensions(stream, {}, forms)
    assert merged[0]["credentials"][0]["id"] == "key"
    assert stream["extensions"][0]["credentials"] == [{"id": "old"}]


@pytest.mark.parametrize("variant,expected", [("ready", 1), ("expired", 0), ("revoked", 0), ("reading", 0),
                                             ("elsewhere", 0), ("unsealed", 0), ("newer_expired", 0)])
def test_form_counts_only_usable_items_sealed_to_this_machine(store, variant, expected):
    c, harness = store
    health(c, "harness/codex")
    item(c, 1, "codex.key", expires=db.now() - 10 if variant == "expired" else None,
         revoked=1 if variant == "revoked" else None, status="reading" if variant == "reading" else "ready",
         machine=2 if variant == "elsewhere" else None if variant == "unsealed" else 1)
    if variant == "newer_expired":
        c.execute("INSERT INTO secrets VALUES (2, 1, 2, 'ready', ?)", (db.now() - 10,))
    item(c, 3, "other.key")
    (ext,) = people.harness_extensions(c, 1, "studio", {"codex": harness})
    assert ext["credentials"][0]["have"] == expected


def test_a_labelled_key_counts_toward_its_fixed_form(store):
    # `/codex add work` seals codex.key.work, the item `/secrets add codex.key.work` makes (EXT-115)
    c, harness = store
    health(c, "harness/codex")
    item(c, 1, "codex.key.work")
    item(c, 2, "codex.keyring")
    item(c, 3, "codex.key.")
    item(c, 4, "codex.key.my_key")    # a label no session hook can name: sealed, it'd never be used, so it isn't counted
    (ext,) = people.harness_extensions(c, 1, "studio", {"codex": harness})
    assert ext["credentials"][0]["have"] == 1
    item(c, 5, "codex.key")
    (ext,) = people.harness_extensions(c, 1, "studio", {"codex": harness})
    assert ext["credentials"][0]["have"] == 2
    form = harness.credentials[0]
    names = ("codex.key", "codex.key.work", "codex.key.work-2", "codex.key.a.b", "codex.key.my_key", "codex.keys",
             "rota.key.work")
    assert [form.matches(n) for n in names] == [True, True, True, False, False, False, False]


def test_every_form_verb_takes_a_label_in_the_menu(store):
    c, _ = store
    health(c, "harness/codex")
    (command,) = ext_commands.listing(None, c, 1)
    assert [a["name"] for a in command["args"]] == ["verb", "name", "old", "new"]
    assert command["args"][1]["optional"] and command["args"][1]["verbs"] == ["add"]
    rota = manifest.Credential(id="account", title="Claude account", item="rota.{label}")
    assert rota.matches("rota.work") and rota.matches("rota.my_key") and not rota.matches("rota.")


def test_harness_add_does_not_echo_accidentally_supplied_key_words(store, monkeypatch):
    c, _ = store
    health(c, "harness/codex")
    def no_parse(*args):
        pytest.fail("private-form input must not reach argument parsing")
    monkeypatch.setattr(ext_commands, "_params", no_parse)
    with pytest.raises(board.BoardError, match="in the app") as caught:
        ext_commands.run(c, None, None, "/codex add fixture-secret-value", channel_id=1, workspace_id=1)
    assert "fixture-secret-value" not in str(caught.value)


def test_nodes_without_harness_health_do_not_read_the_catalogue(store, monkeypatch):
    c, _ = store
    health(c, "extension/rota")
    def unexpected(*args, **kwargs):
        raise AssertionError("a node without harness health does not need the harness catalogue")
    monkeypatch.setattr(extension_releases, "catalogue", unexpected)
    queries = []
    c.set_trace_callback(queries.append)
    assert len(people.nodes_out(c, SimpleNamespace(streams=None), 1)) == 1
    assert len(queries) == 3, "health joins the node read; only nodes, sessions and usage are read"


def test_multiple_nodes_share_one_catalogue_read(store, monkeypatch):
    c, harness = store
    c.executescript("""
        INSERT INTO tokens VALUES (9, 'linux', 10, 'node');
        INSERT INTO workspace_members VALUES (10, 1);
        INSERT INTO agents VALUES ('linux', 0, '{"hostname":"nixos"}');
        INSERT INTO node_machines VALUES (9, 2, 0);
    """)
    health(c, "harness/codex", machine=1)
    health(c, "harness/codex", machine=2)
    calls = []
    def catalogue(conn, *, workspace_id):
        calls.append(workspace_id)
        return {'codex': SimpleNamespace(manifest=harness)}
    monkeypatch.setattr(extension_releases, "catalogue", catalogue)
    assert len(people.nodes_out(c, SimpleNamespace(streams=None), 1)) == 2
    assert calls == [1]
