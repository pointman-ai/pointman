"""github_service.proto's calls in core (TYPES-5), each over today's /v1 route functions (server/v1/github.py).
GitHub's deliveries (POST /v1/hooks/github) stay a plain route: GitHub's signed body, not a call of ours."""

from __future__ import annotations

from starlette.datastructures import URL

from pointman.v1 import github_pb2, github_service_pb2 as svc, ids_pb2

from ..server.v1 import github as v1_github
from ..server.v1.github import AppIn, FollowIn, OpenIssue, RepoRenameIn
from .agents import body, enum, member_id, page, paged, put
from .convert import linked, stamp
from .routes import PREFIX, Call


class AtCore:
    """The request as /v1's functions read it: core's own address (a hook's URL), not /next's beneath it."""

    def __init__(self, request):
        self._request = request
        self.base_url = URL(str(request.base_url).removesuffix(PREFIX.strip("/") + "/"))

    def __getattr__(self, name):
        return getattr(self._request, name)


def app_pb(a) -> github_pb2.GithubApp:
    out = github_pb2.GithubApp(slug=a.slug)
    put(out, "owner", a.owner)
    put(out, "url", a.url)
    return out


def GetGithub(req: svc.GetGithubRequest, x: Call) -> svc.GetGithubResponse:
    s = v1_github.github_status(AtCore(x.request), p=x.p)
    out = github_pb2.Github(connected=s.connected, hook_url=s.hook_url, events=s.events)
    if s.app is not None:
        out.app.CopyFrom(app_pb(s.app))
    return svc.GetGithubResponse(github=out)


def OfferGithubApp(req: svc.OfferGithubAppRequest, x: Call) -> svc.OfferGithubAppResponse:
    given = {"org": req.org if req.HasField("org") else None, **({"name": req.name} if req.HasField("name") else {})}
    o = v1_github.offer_app(AtCore(x.request), body(AppIn, **given), w=x.w, p=x.p, c=x.c)
    out = svc.OfferGithubAppResponse(thread=ids_pb2.ThreadId(value="thr_" + o.message.removeprefix("msg_")))
    put(out, "sent_to", member_id(x.c, o.sent_to))
    out.linked.CopyFrom(linked(x, out))
    return out


def link_pb(s) -> github_pb2.GithubLink:
    L = github_pb2.GithubLink
    out = L(repo=s.repo, kind=enum(L.Kind, s.kind), show=[enum(L.Part, p) for p in s.show or []])
    if s.state:
        out.state = enum(L.State, s.state)
    if s.checks:
        out.checks = enum(L.Checks, s.checks)
    for f in ("title", "number", "sha", "additions", "deletions", "changed_files"):
        put(out, f, getattr(s, f))
    return out


def GetGithubLink(req: svc.GetGithubLinkRequest, x: Call) -> svc.GetGithubLinkResponse:
    return svc.GetGithubLinkResponse(link=link_pb(v1_github.link_state(x.request, url=req.url, w=x.w, c=x.c)))


def task_item(task) -> str:
    """A TaskRef as /v1's item: its ref (MB-12), or task_412 as today's item_412."""
    return task.ref if task.WhichOneof("kind") == "ref" else "item_" + task.id.value.split("_", 1)[1]


def CreateGithubIssue(req: svc.CreateGithubIssueRequest, x: Call) -> svc.CreateGithubIssueResponse:
    made = v1_github.open_github_issue(task_item(req.task), body(OpenIssue, repo=req.repo if req.HasField("repo") else None),
                                       w=x.w, p=x.p, c=x.c)
    return svc.CreateGithubIssueResponse(issue=github_pb2.GithubIssue(url=made.url, number=made.number, repo=made.repo))


def follow_pb(f) -> github_pb2.GithubFollow:
    out = github_pb2.GithubFollow(id=ids_pb2.GithubFollowId(value=f.id), repo=f.repo,
                                  channel=ids_pb2.ChannelId(value=f.channel))
    put(out, "created_at", stamp(f.created_at))
    return out


def ListGithubFollows(req: svc.ListGithubFollowsRequest, x: Call) -> svc.ListGithubFollowsResponse:
    got, nxt = page(v1_github.list_follows(w=x.w, c=x.c), req.page, key=lambda f: f.id)
    follows = [follow_pb(f) for f in got]
    return paged(svc.ListGithubFollowsResponse(follows=follows, linked=linked(x, *follows)), nxt)


def CreateGithubFollow(req: svc.CreateGithubFollowRequest, x: Call) -> svc.CreateGithubFollowResponse:
    f = v1_github.add_follow(body(FollowIn, repo=req.follow.repo, channel=req.follow.channel.value), w=x.w, p=x.p, c=x.c)
    follow = follow_pb(f)
    return svc.CreateGithubFollowResponse(follow=follow, linked=linked(x, follow))


def DeleteGithubFollow(req: svc.DeleteGithubFollowRequest, x: Call) -> svc.DeleteGithubFollowResponse:
    v1_github.remove_follow(req.github_follow.value, w=x.w, p=x.p, c=x.c)
    return svc.DeleteGithubFollowResponse()


def ListGithubRepos(req: svc.ListGithubReposRequest, x: Call) -> svc.ListGithubReposResponse:
    got, nxt = page(v1_github.list_repos(w=x.w, c=x.c), req.page, key=lambda r: r.repo)
    out = svc.ListGithubReposResponse()
    for r in got:
        out.repos.add(repo=r.repo, private=r.private, account=r.account,
                      followed_in=[ids_pb2.ChannelId(value=ch) for ch in r.followed_in])
    out.linked.CopyFrom(linked(x, *out.repos))
    return paged(out, nxt)


def RenameGithubRepo(req: svc.RenameGithubRepoRequest, x: Call) -> svc.RenameGithubRepoResponse:
    moved = v1_github.rename_repo(body(RepoRenameIn, **{"from": req.from_repo, "to": req.to_repo}), w=x.w, p=x.p, c=x.c)
    return svc.RenameGithubRepoResponse(moved=moved)


def ConnectGithubInstallations(req: svc.ConnectGithubInstallationsRequest,
                               x: Call) -> svc.ConnectGithubInstallationsResponse:
    got = v1_github.install_links(AtCore(x.request), w=x.w, p=x.p, c=x.c)
    return svc.ConnectGithubInstallationsResponse(
        links=github_pb2.GithubConnectLinks(install_url=got.url, connect_url=got.connect_url))


def installation_pb(i) -> github_pb2.GithubInstallation:
    G = github_pb2.GithubInstallation
    out = G(id=ids_pb2.GithubInstallationId(value=i.id), account=i.account, account_kind=enum(G.AccountKind, i.account_type),
            repos=enum(G.Repos, i.repos), suspended=i.suspended)
    put(out, "created_at", stamp(i.created_at))
    return out


def ListGithubInstallations(req: svc.ListGithubInstallationsRequest, x: Call) -> svc.ListGithubInstallationsResponse:
    got, nxt = page(v1_github.list_installations(w=x.w, c=x.c), req.page, key=lambda i: i.id)
    return paged(svc.ListGithubInstallationsResponse(installations=[installation_pb(i) for i in got]), nxt)


def DeleteGithubInstallation(req: svc.DeleteGithubInstallationRequest, x: Call) -> svc.DeleteGithubInstallationResponse:
    v1_github.remove_installation(req.github_installation.value, w=x.w, p=x.p, c=x.c)
    return svc.DeleteGithubInstallationResponse()


IMPLS = {f"{service}.{fn.__name__}": fn for service, fns in (
    ("GithubService", (GetGithub, OfferGithubApp, GetGithubLink, CreateGithubIssue)),
    ("GithubFollowService", (ListGithubFollows, CreateGithubFollow, DeleteGithubFollow)),
    ("GithubRepoService", (ListGithubRepos, RenameGithubRepo)),
    ("GithubInstallationService", (ConnectGithubInstallations, ListGithubInstallations, DeleteGithubInstallation)))
    for fn in fns}
