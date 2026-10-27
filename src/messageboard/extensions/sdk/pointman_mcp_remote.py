"""An `mcp` extension (extension.toml's [mcp] table): one remote MCP server, signed in with OAuth
once per person, and called for that person's sessions through the node (docs/dev/extensions.md,
"MCP servers through the node").

- **Tokens** are the node's to keep, sealed in the vault, one item per person (`oauth.load`,
  `oauth.save`). This process holds them in memory only, and never sees a board token.
- **One refresher per token** (thread 10562 [10805]): providers rotate refresh tokens, so only the
  machine core names (`oauth.load`'s `refresh`) refreshes a person's, ahead of expiry, whether or not
  anyone calls (`Remote.keep_fresh`), and core reseals each new version to the other machines. They
  get the tokens without the refresh token, and load them again when they run out.
- **Sign-in:** `oauth.start` makes the authorization link. PKCE's verifier never leaves this
  process; core's /oauth/callback passes the code back through the node as `oauth.callback`.
- **Calls:** `mcp.list_tools` and `mcp.call_tool`, each for one person, over a connection of its
  own (the SDK's OAuth provider refreshes the token when it's due, on the refresher).

Needs the `mcp` package (the node's own Python has it). An extension's __main__ is just:

    from pointman_mcp_remote import main
    main()
"""

from __future__ import annotations

import asyncio
import os
import threading
import time
from dataclasses import dataclass
from urllib.parse import parse_qs, urlparse

import httpx2
from mcp import Client
from mcp.client.auth import OAuthClientProvider
from mcp.client.streamable_http import streamable_http_client
from mcp.shared.auth import (AuthorizationCodeResult, OAuthClientInformationFull, OAuthClientMetadata, OAuthMetadata,
                             OAuthToken)
from mcp.types import LATEST_PROTOCOL_VERSION, Implementation

import pointman_extension_types as types
from pointman_extension import Extension

SIGN_IN_SECONDS = 900          # how long a sign-in link stays good
TOOLS_SECONDS = 300            # a person's tool list is asked for again after this
# and their tokens read from the vault again, so a revoke takes effect
RELOAD_SECONDS = float(os.environ.get("POINTMAN_MCP_RELOAD_SECONDS") or os.environ.get("MB_MCP_RELOAD_SECONDS")
                       or 600)
CALL_SECONDS = 600
# the refresher looks this often at the sign-ins it refreshes, and refreshes one with less than AHEAD left
CHECK_SECONDS = float(os.environ.get("POINTMAN_MCP_REFRESH_EVERY") or 180)
AHEAD_SECONDS = float(os.environ.get("POINTMAN_MCP_REFRESH_AHEAD") or 600)
TOOL_KEYS = {"name", "title", "description", "inputSchema", "outputSchema", "annotations", "icons", "_meta"}
RESULT_KEYS = {"content", "structuredContent", "isError", "_meta"}


class NotSignedIn(Exception):
    pass


class Storage:
    """The SDK's TokenStorage for one person: the node keeps it in the vault. Registration alone is
    held until tokens come, so a half-done sign-in never replaces a working one. A sign-in's (`state`)
    says so when it saves, so core takes it from any machine; other saves are refreshes, which only the
    refresher may make. Loaded on a machine that doesn't refresh them, the tokens have no refresh
    token, so the SDK can't refresh them here."""

    def __init__(self, ext: Extension, person: str, *, fresh: bool = False):
        self.ext, self.person = ext, person
        self.data: dict | None = {} if fresh else None
        self.state: str | None = None  # a sign-in's, once its link is made
        self.refresh = True            # whether this machine refreshes them (older cores don't say: yes)
        self.context = None            # the provider's, so tokens are kept with the server's metadata

    async def load(self) -> dict:
        if self.data is None:
            got = await asyncio.to_thread(self.ext.request, types.OauthLoadRequest(person=_ref(self.person)))
            self.data = got.data or {}
            self.refresh = got.refresh
            if not self.refresh:
                (self.data.get("tokens") or {}).pop("refresh_token", None)
        return self.data

    async def _save(self) -> None:
        ask = types.OauthSaveRequest(person=_ref(self.person), data=self.data, state=self.state or None)
        await asyncio.to_thread(self.ext.request, ask)

    @property
    def expires_at(self) -> float | None:
        return (self.data or {}).get("expires_at")

    def lapsed(self) -> bool:
        """Its tokens have run out on a machine that doesn't refresh them: load them again, for the
        refresher's newer version."""
        return self.data is not None and not self.refresh and bool(self.expires_at) and \
            self.expires_at <= time.time()

    def due(self) -> bool:
        """This machine refreshes them, and they have less than AHEAD_SECONDS left."""
        tokens = (self.data or {}).get("tokens") or {}
        return self.refresh and bool(tokens.get("refresh_token")) and bool(self.expires_at) and \
            self.expires_at - time.time() < AHEAD_SECONDS

    async def get_tokens(self) -> OAuthToken | None:
        t = (await self.load()).get("tokens")
        return OAuthToken.model_validate(t) if t else None

    async def set_tokens(self, tokens: OAuthToken) -> None:
        d = await self.load()
        d["tokens"] = tokens.model_dump(mode="json", exclude_none=True)
        d["expires_at"] = time.time() + tokens.expires_in if tokens.expires_in else None
        meta = getattr(self.context, "oauth_metadata", None)
        if meta is not None:            # where to refresh it, without discovering it again
            d["oauth_metadata"] = meta.model_dump(mode="json", exclude_none=True)
        await self._save()

    async def get_client_info(self) -> OAuthClientInformationFull | None:
        c = (await self.load()).get("client_info")
        return OAuthClientInformationFull.model_validate(c) if c else None

    async def set_client_info(self, client_info: OAuthClientInformationFull) -> None:
        d = await self.load()
        d["client_info"] = client_info.model_dump(mode="json", exclude_none=True)
        if d.get("tokens"):
            await self._save()


class Provider(OAuthClientProvider):
    """The SDK's provider, told when a stored token expires and where its token endpoint is (it
    only knows both for tokens it got itself), so a token from the vault is refreshed instead of
    asking the person to sign in again."""

    def __init__(self, *args, **kw):
        super().__init__(*args, **kw)
        if isinstance(self.context.storage, Storage):
            self.context.storage.context = self.context

    async def _initialize(self) -> None:
        await super()._initialize()
        storage = self.context.storage
        if not isinstance(storage, Storage):
            return
        if storage.expires_at:
            self.context.token_expiry_time = storage.expires_at
        meta = (storage.data or {}).get("oauth_metadata")
        if meta and self.context.oauth_metadata is None:
            self.context.oauth_metadata = OAuthMetadata.model_validate(meta)

    async def refresh_now(self) -> None:
        """A refresh ahead of expiry, with no call to carry it (Remote.keep_fresh): the SDK's own, saved
        as a call's would be. A refusal keeps the tokens, so a call can still use them until they run out."""
        async with self.context.lock:
            if not self._initialized:
                await self._initialize()
            if not self.context.can_refresh_token():
                return
            self.context.protocol_version = self.context.protocol_version or LATEST_PROTOCOL_VERSION
            async with httpx2.AsyncClient(timeout=30) as http:
                response = await http.send(await self._refresh_token())
            if response.status_code != 200:
                raise RuntimeError(f"its token endpoint answered {response.status_code}")
            await self._handle_refresh_response(response)


@dataclass
class Flow:
    person: str
    code: asyncio.Future
    task: asyncio.Task
    started: float


class Remote:
    def __init__(self, ext: Extension):
        self.ext = ext
        mcp = ext.manifest.get("mcp") or {}
        self.url: str = mcp["url"]
        self.scopes: list[str] = list(mcp.get("scopes") or [])
        self.instructions: str | None = mcp.get("instructions")
        self.version = ext.manifest["extension"]["version"]
        self.loop = asyncio.new_event_loop()
        threading.Thread(target=self.loop.run_forever, name="mcp-remote", daemon=True).start()
        self.providers: dict[str, tuple[float, Provider]] = {}
        self.tools: dict[str, tuple[float, list[dict]]] = {}
        self.flows: dict[str, Flow] = {}

    def run(self, coro, timeout: float):
        return asyncio.run_coroutine_threadsafe(coro, self.loop).result(timeout)

    # ------------------------------------------------------------ connecting

    def _metadata(self, redirect_uri: str) -> OAuthClientMetadata:
        return OAuthClientMetadata(
            client_name=f"Message Board ({self.ext.node.get('machine') or 'node'})", redirect_uris=[redirect_uri],
            grant_types=["authorization_code", "refresh_token"], response_types=["code"],
            token_endpoint_auth_method="none", application_type="web",
            scope=" ".join(self.scopes) or None, software_id="message-board", software_version=self.version)

    def _provider(self, person: str) -> Provider:
        kept = self.providers.get(person)
        fresh = kept and time.monotonic() - kept[0] < RELOAD_SECONDS and not kept[1].context.storage.lapsed()
        p = kept[1] if fresh else None
        if p is None:
            async def needs_sign_in(_url: str) -> None:
                raise NotSignedIn(f"@{person} isn't signed in to {self.ext.manifest['extension']['name']}")

            async def no_callback() -> AuthorizationCodeResult:
                raise NotSignedIn(f"@{person} isn't signed in")

            # the redirect URI only matters at sign-in; a refresh never sends it
            p = Provider(self.url, self._metadata("https://invalid/oauth/callback"), Storage(self.ext, person),
                         needs_sign_in, no_callback)
            self.providers[person] = (time.monotonic(), p)
        return p

    async def _session(self, provider: Provider, fn):
        timeout = httpx2.Timeout(30, read=CALL_SECONDS)
        async with httpx2.AsyncClient(auth=provider, timeout=timeout) as http:
            transport = streamable_http_client(self.url, http_client=http)
            info = Implementation(name="message-board", version=self.version)
            async with Client(transport, client_info=info, read_timeout_seconds=CALL_SECONDS) as client:
                return await fn(client)

    async def _signed_in(self, person: str) -> bool:
        storage = self._provider(person).context.storage
        return bool((await storage.load()).get("tokens"))

    async def _call(self, person: str, fn):
        if not await self._signed_in(person):
            raise NotSignedIn(f"@{person} isn't signed in")
        provider = self._provider(person)
        try:
            return await self._session(provider, fn)
        except Exception as e:
            # tokens core turned down, or that stopped working: the next call loads them again
            self._forget(person, provider)
            cause = _cause(e)
            if isinstance(cause, NotSignedIn):
                raise cause from None
            raise RuntimeError(f"{self.url}: {cause}") from None

    def _forget(self, person: str, provider: Provider) -> None:
        if self.providers.get(person, (0, None))[1] is provider:
            self.providers.pop(person, None)

    # ------------------------------------------------------------ refreshing ahead

    async def keep_fresh(self) -> None:
        """Every CHECK_SECONDS, the sign-ins this machine refreshes (the node's `oauth.people`, from
        core), each refreshed once it has less than AHEAD_SECONDS left, with or without calls."""
        while True:
            await asyncio.sleep(CHECK_SECONDS)
            try:
                got = await asyncio.to_thread(self.ext.request, types.OauthPeopleRequest())
            except Exception as e:  # noqa: BLE001 - said, and asked again next time
                self.ext.log(f"which sign-ins this machine refreshes: {e}")
                continue
            for person in [h for h in (_handle(x) for x in got.people) if h]:
                try:
                    await self.refresh_ahead(person)
                except Exception as e:  # noqa: BLE001 - one person's failure isn't the others'
                    self.ext.log(f"refreshing @{person}'s sign-in to {self.url}: {_cause(e)}")

    async def refresh_ahead(self, person: str) -> bool:
        """Refreshes a person's tokens if they're due: loaded again first, so it's still this machine's
        to refresh and still the newest version. A save core turns down (another machine refreshes
        them now) isn't tried again: the next call loads theirs. Whether it refreshed."""
        provider = self._provider(person)
        if not (await provider.context.storage.load()).get("tokens") or not provider.context.storage.due():
            return False
        self.providers.pop(person, None)
        provider = self._provider(person)
        await provider.context.storage.load()
        if not provider.context.storage.due():
            return False
        try:
            await provider.refresh_now()
        except Exception:
            self._forget(person, provider)
            raise
        return True

    # ------------------------------------------------------------ sign-in

    async def start(self, person: str, redirect_uri: str) -> dict:
        self._forget_old_flows()
        loop = asyncio.get_running_loop()
        link: asyncio.Future = loop.create_future()
        code: asyncio.Future = loop.create_future()

        async def redirect(url: str) -> None:
            if not link.done():
                link.set_result(url)

        async def callback() -> AuthorizationCodeResult:
            return await code

        storage = Storage(self.ext, person, fresh=True)
        provider = Provider(self.url, self._metadata(redirect_uri), storage, redirect, callback)
        task = asyncio.ensure_future(self._session(provider, _count_tools))
        await asyncio.wait({link, task}, timeout=60, return_when=asyncio.FIRST_COMPLETED)
        if not link.done():
            if task.done():
                if task.exception() is None:
                    # it already had a token (the server let it in): nothing to sign in to
                    return {"signed_in": True}
                raise RuntimeError(f"couldn't start signing in: {_cause(task.exception())}")
            task.cancel()
            raise RuntimeError(f"{self.url} didn't give a sign-in link in time")
        url = link.result()
        state = (parse_qs(urlparse(url).query).get("state") or [""])[0]
        if not state:
            task.cancel()
            raise RuntimeError("the sign-in link has no state")
        storage.state = state          # its save says which sign-in it is
        self.flows[state] = Flow(person, code, task, time.monotonic())
        return {"url": url, "state": state, "expires_in": SIGN_IN_SECONDS}

    async def finish(self, state: str, code: str, iss: str | None) -> dict:
        flow = self.flows.pop(state, None)
        if flow is None:
            raise RuntimeError("no sign-in is waiting for that (it took too long, or was already finished)")
        flow.code.set_result(AuthorizationCodeResult(code=code, state=state, iss=iss))
        try:
            tools = await asyncio.wait_for(flow.task, 90)
        except Exception as e:
            raise RuntimeError(f"signing in failed: {_cause(e)}") from None
        # the next call reads the new token from the vault
        self.providers.pop(flow.person, None)
        self.tools.pop(flow.person, None)
        return {"signed_in": True, "person": flow.person, "tools": tools}

    def _forget_old_flows(self) -> None:
        for state, flow in list(self.flows.items()):
            if time.monotonic() - flow.started > SIGN_IN_SECONDS:
                flow.task.cancel()
                self.flows.pop(state, None)

    # ------------------------------------------------------------ calls

    async def list_tools(self, person: str, fresh: bool = False) -> dict:
        if not await self._signed_in(person):
            return {"signed_in": False, "tools": []}
        kept = self.tools.get(person)
        if kept and not fresh and time.monotonic() - kept[0] < TOOLS_SECONDS:
            return {"signed_in": True, "tools": kept[1]}

        async def listing(client: Client) -> list[dict]:
            out, cursor = [], None
            while True:
                page = await client.list_tools(cursor=cursor)
                out += [_dump(t, TOOL_KEYS) for t in page.tools]
                cursor = page.next_cursor
                if not cursor:
                    return out

        tools = await self._call(person, listing)
        self.tools[person] = (time.monotonic(), tools)
        return {"signed_in": True, "tools": tools}

    async def health(self, people: list[str]) -> list[types.Health.Part]:
        """Whether each person's sign-in still works (node health's `health.check`), one part each, its id and
        `person` their handle: connecting refreshes an expired token, and one that can't be refreshed any more
        needs a new sign-in."""
        State, auth = types.Health.Part.State, [types.Health.Action.ACTION_AUTH]
        out = []
        for person in people:
            p = types.Health.Part(id=person, kind="sign-in", person=_ref(person), state=State.STATE_OK)
            try:
                got = await asyncio.wait_for(self.list_tools(person, fresh=True), 45)
                if not got["signed_in"]:
                    p.state, p.needs, p.why = State.STATE_STOPPED, auth, f"@{person} isn't signed in any more"
            except NotSignedIn:
                p.state, p.needs, p.why = State.STATE_FAILING, auth, f"@{person}'s sign-in has lapsed"
            except Exception as e:  # noqa: BLE001 - the server's down or slow: say so, not "sign in"
                p.state, p.why = State.STATE_FAILING, str(_cause(e))[:200] or type(e).__name__
            out.append(p)
        return out

    async def call_tool(self, person: str, name: str, arguments: dict | None) -> dict:
        async def call(client: Client) -> dict:
            return _dump(await client.call_tool(name, arguments or {}), RESULT_KEYS)

        return await self._call(person, call)

    async def status(self, person: str) -> dict:
        return {"signed_in": await self._signed_in(person), "url": self.url}


async def _count_tools(client: Client) -> int:
    return len((await client.list_tools()).tools)


def _dump(model, keys: set[str]) -> dict:
    """In the shape every protocol revision reads: the newest's extra fields (result_type…) left out."""
    return {k: v for k, v in model.model_dump(mode="json", by_alias=True, exclude_none=True).items() if k in keys}


def _cause(e: BaseException) -> BaseException:
    """The error inside the task groups and wrappers the SDK raises."""
    while True:
        if isinstance(e, BaseExceptionGroup) and e.exceptions:
            e = e.exceptions[0]
        elif e.__cause__ is not None and not isinstance(e, NotSignedIn):
            e = e.__cause__
        else:
            return e


def _handle(ref: types.MemberRef | None) -> str:
    """A person by their handle, as the node names them: a MemberRef's name (one by id only has none here)."""
    return (ref.name or "").removeprefix("@") if ref is not None else ""


def _ref(person: str) -> types.MemberRef:
    return types.MemberRef(name=person)


def _person(ref: types.MemberRef | None) -> str:
    person = _handle(ref)
    if not person:
        raise ValueError("which person? (the node says, by handle, for each call)")
    return person


def main() -> None:
    ext = Extension()
    remote = Remote(ext)
    ext.on_start(lambda: asyncio.run_coroutine_threadsafe(remote.keep_fresh(), remote.loop))

    @ext.method("oauth.start")
    def oauth_start(req: types.OauthStartRequest) -> types.OauthStartResponse:
        got = remote.run(remote.start(_person(req.person), req.redirect_uri), 90)
        return types.OauthStartResponse(signed_in=bool(got.get("signed_in")), url=got.get("url"),
                                        state=got.get("state"), expires_in=got.get("expires_in"))

    @ext.method("oauth.callback")
    def oauth_callback(req: types.OauthCallbackRequest) -> types.OauthCallbackResponse:
        got = remote.run(remote.finish(req.state, req.code, req.iss), 120)
        return types.OauthCallbackResponse(signed_in=True, person=_ref(got["person"]), tools=int(got["tools"]))

    @ext.method("mcp.status")
    def status(req: types.McpStatusRequest) -> types.McpStatusResponse:
        got = remote.run(remote.status(_person(req.person)), 60)
        return types.McpStatusResponse(signed_in=got["signed_in"], url=got["url"])

    @ext.method("mcp.info")
    def info(req: types.McpInfoRequest) -> types.McpInfoResponse:
        return types.McpInfoResponse(name=ext.manifest["extension"]["name"], instructions=remote.instructions)

    @ext.method("mcp.list_tools")
    def list_tools(req: types.McpListToolsRequest) -> types.McpListToolsResponse:
        got = remote.run(remote.list_tools(_person(req.person), req.fresh), 120)
        return types.McpListToolsResponse(signed_in=got["signed_in"], tools=got["tools"])

    @ext.method("health.check")
    def health_check(req: types.HealthCheckRequest) -> types.HealthCheckResponse:
        people = [h for h in (_handle(x) for x in req.people) if h]
        return types.HealthCheckResponse(parts=remote.run(remote.health(people), 50 * max(1, len(people))))

    @ext.method("mcp.call_tool")
    def call_tool(req: types.McpCallToolRequest) -> types.McpCallToolResponse:
        got = remote.run(remote.call_tool(_person(req.person), req.name, req.arguments), CALL_SECONDS + 30)
        return types.McpCallToolResponse(result=got)

    ext.run()
