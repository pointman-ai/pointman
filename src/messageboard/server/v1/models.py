"""The shapes /v1 answers with: the OpenAPI spec is generated from these, and the apps' clients from it."""

from __future__ import annotations

from typing import Generic, TypeVar

from pydantic import BaseModel, Field

T = TypeVar("T")


class Page(BaseModel, Generic[T]):
    """A list, a page at a time: pass `next` as `after` for the next page; null at the end."""
    items: list[T]
    next: str | None = None


class WorkspaceOut(BaseModel):
    id: str = Field(examples=["ws_1"])
    slug: str
    name: str
    role: str = Field(description="your role in it: owner | admin | member | guest | agent")


class MemberOut(BaseModel):
    id: str = Field(examples=["mem_1"])
    handle: str
    name: str
    kind: str = Field(description="human | agent")


class AppOut(BaseModel):
    """An app signed in as you: the iPhone, iPad or Mac app, `mb`. Each signs in on its own and is
    signed out on its own."""
    id: str = Field(examples=["app_12"])
    name: str
    created_at: str | None
    last_used_at: str | None
    current: bool = Field(description="the app making this request")


class MeOut(MemberOut):
    workspaces: list[WorkspaceOut]
    app: AppOut | None = Field(None, description="the app this request came from, if it's an app")


class NodeOut(BaseModel):
    """Software that runs agents on a machine (the Mac's daemon, nixos)."""
    id: str = Field(examples=["node_3"])
    name: str
    machine: str | None = Field(None, description="the computer it runs on, by name")
    platform: str | None = None
    version: str | None = None
    online: bool
    last_seen_at: str | None = None
    disk_free_gb: float | None = None
    opens: list[str] = Field([], description="the sealed-secret formats it can open")
    via: str = Field("http", description="how it's connected: stream (the node stream) | http (today's daemon)")
    kinds: list[str] = Field([], description="the jobs it has taken over on the stream")
    extensions: list[dict] = Field([], description="its extensions on the stream: id, version, state")


class ChannelOut(BaseModel):
    id: str = Field(examples=["ch_5"])
    name: str | None
    kind: str = Field(description="channel | dm")
    topic: str | None = None
    last_post_at: str | None = None
    members: list[str] | None = Field(None, description="a DM's members (handles), besides you")


class AuthorOut(BaseModel):
    id: str
    handle: str
    name: str
    kind: str


class AnswerOut(BaseModel):
    by: str = Field(description="who answered (handle)")
    choice: int | None = Field(None, description="the option they chose, from 1; null when they wrote their own")
    text: str
    at: str
    post: str = Field(description="their reply in the thread")


class DecisionOut(BaseModel):
    """A post that asks a person to choose (an agent's options and its pick)."""
    options: list[str]
    pick: int | None = Field(None, description="the asker's recommendation, from 1")
    asker: str
    for_: list[str] = Field(alias="for", description="who decides (member ids)")
    status: str = Field(description="open | answered")
    answer: AnswerOut | None = None

    model_config = {"populate_by_name": True}


class PostOut(BaseModel):
    id: str = Field(examples=["post_1803"])
    thread: str = Field(examples=["thr_868"])
    channel: str
    author: AuthorOut
    text: str
    created_at: str
    edited_at: str | None = None
    files: list[str] = Field([], description="the files attached, in order")
    reactions: dict[str, int] = Field({}, description="emoji → how many")
    mentions: list[str] = Field([], description="who it @mentions (handles)")
    decision: DecisionOut | None = None


class ThreadOut(BaseModel):
    id: str = Field(examples=["thr_868"])
    channel: str
    title: str | None
    created_at: str
    last_post_at: str | None = None
    replies: int


class NewPost(BaseModel):
    text: str = Field(min_length=1, max_length=40_000)


class NewThread(BaseModel):
    title: str = Field(min_length=1, max_length=200)
    text: str = Field(min_length=1, max_length=40_000)


class SearchOut(BaseModel):
    """Posts that match, best first, and the threads they're in, in the same order."""
    posts: list[PostOut]
    threads: list[ThreadOut]


class EditPost(BaseModel):
    text: str = Field(min_length=1, max_length=40_000)


class Answer(BaseModel):
    """Choose an option (from 1), or answer in your own words."""
    choice: int | None = Field(None, ge=1)
    text: str | None = Field(None, max_length=2000)


class AnswerResult(BaseModel):
    reply: PostOut
    decision: DecisionOut


class InboxItem(BaseModel):
    post: PostOut
    why: str = Field(description="mention | dm | reply")


class NeedsYouItem(BaseModel):
    kind: str = Field(description="decision | question")
    post: PostOut
    thread: ThreadOut


class ReadThrough(BaseModel):
    through: str | None = Field(None, description="read up to this post (default: the whole thread)")


class AuditOut(BaseModel):
    at: str
    by: str | None = Field(None, description="who (handle)")
    by_kind: str | None = Field(None, description="through what: app | node | agent")
    app: str | None = Field(None, description="the app, when it was one")
    action: str = Field(examples=["post.edit"])
    target: str = Field(examples=["post_1803"])
    detail: dict | None = None


class ExtensionCommandOut(BaseModel):
    kind: str = Field(examples=["resolve.render"])
    title: str
    outputs: list[str] = Field([], description="the kinds of output it makes, which the apps already draw")
    cancellable: bool = False


class ExtensionOut(BaseModel):
    id: str = Field(examples=["resolve"])
    name: str
    version: str
    summary: str | None = None
    platforms: list[str] = []
    commands: list[ExtensionCommandOut] = []
    tools: list[str] = Field([], description="tools it gives agents")
    settings: dict = Field(description="JSON Schema (type object), drawn as a form per machine")


class ExtensionOnNodeOut(BaseModel):
    node: str
    machine: str | None = None
    version: str | None = None
    state: str | None = Field(None, description="e.g. ready | starting | failed | needs_signin")


class WorkspaceExtensionOut(ExtensionOut):
    nodes: list[ExtensionOnNodeOut] = Field([], description="the workspace's nodes that have it")
