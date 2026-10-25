"""EXT-83: an extension posts as its own member, through the node that runs it, and a post carries what else it's
about: tasks and pages outside Pointman (James, thread 6914 [21132]; shipwright [21137], [21151])."""
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_typed_conversations import NEXT, new_thread


def running(env, ext: str = "spacesheep", machine: str = "studio") -> None:  # noqa: F811
    """The node on `machine` says `ext` is running there (its heartbeat), as create_job reads it."""
    hb = {"hostname": machine, "extensions": [{"id": ext, "version": "0.7.0", "state": "running"}]}
    assert env["client"].post("/api/agent/heartbeat", json={"info": hb}, headers=env["mac"]).status_code == 200


def test_only_the_node_running_an_extension_posts_for_it(env):  # noqa: F811
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    tid = new_thread(c, james, "Pages", "hi")["id"]["value"]

    def post(who, **more):
        return c.post(f"{NEXT}/posts", headers=who,
                      json={"thread": {"value": tid}, "blocks": [{"text": {"markdown": "A comment"}}], **more})

    r = post(mac)                                                 # a node, for no extension
    assert r.status_code == 403 and "as_extension names it" in r.text, r.text
    r = post(mac, asExtension={"value": "spacesheep"})            # a node, for one it doesn't run
    assert r.status_code == 403 and "isn't running spacesheep" in r.text, r.text
    running(env)
    r = post(mac, asExtension={"value": "obs"})                   # ... still not that one
    assert r.status_code == 403 and "isn't running obs" in r.text, r.text
    r = post(scene, asExtension={"value": "spacesheep"})          # an agent, setting the node's own field
    assert r.status_code == 403 and "only nodes set it" in r.text, r.text
    r = post(james, asExtension={"value": "spacesheep"})          # a person too
    assert r.status_code == 403 and "only nodes set it" in r.text, r.text
