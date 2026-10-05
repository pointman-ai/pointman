"""Settings from the environment (env.py): POINTMAN_<NAME> first, so machines move to the new names in
their own time (MB-117), then MB_<NAME>, then the older DAILIES_<NAME>."""

from messageboard.env import env


def test_pointman_first_then_mb_then_dailies(monkeypatch):
    for k in ("POINTMAN_X", "MB_X", "DAILIES_X"):
        monkeypatch.delenv(k, raising=False)
    assert env("X", "default") == "default"
    monkeypatch.setenv("DAILIES_X", "dailies")
    assert env("X") == "dailies"
    monkeypatch.setenv("MB_X", "mb")
    assert env("X") == "mb"
    monkeypatch.setenv("POINTMAN_X", "pointman")
    assert env("X") == "pointman"
    monkeypatch.setenv("POINTMAN_X", "")              # set but empty is still what was set
    assert env("X") == ""
