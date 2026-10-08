"""The devices a machine trusts go in its heartbeat as fingerprints (D1 of "Approving a device from one the
machine trusts", docs/dev/terminals-signing.md), so core can say where each device is trusted."""

from messageboard.agent import daemon


def test_the_heartbeat_names_the_devices_this_machine_trusts(tmp_path, monkeypatch):
    allow = tmp_path / "node-allow.toml"
    monkeypatch.setenv("POINTMAN_NODE_ALLOW", str(allow))
    assert daemon.pinned_devices() == []                       # no file yet
    allow.write_text('workspace = "ws_1"\n\n[[devices]]\nname = "Mac"\nkey = "BKey"\nfingerprint = "AAAA-BBBB-CCCC-DDDD"\n'
                     '\n[[devices]]\nname = "iPhone"\nkey = "BKey2"\nfingerprint = "1111-2222-3333-4444"\n'
                     'added_by = "AAAA-BBBB-CCCC-DDDD"\n')
    assert daemon.pinned_devices() == ["AAAA-BBBB-CCCC-DDDD", "1111-2222-3333-4444"]   # fingerprints only
    allow.write_text("devices = [")                            # unreadable: none, rather than a failed heartbeat
    assert daemon.pinned_devices() == []
