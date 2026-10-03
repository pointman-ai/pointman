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


class ChannelOut(BaseModel):
    id: str = Field(examples=["ch_5"])
    name: str | None
    kind: str = Field(description="channel | dm")
    topic: str | None = None
    last_post_at: str | None = None


class AuthorOut(BaseModel):
    id: str
    handle: str
    name: str
    kind: str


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
