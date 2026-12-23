"""The shapes /v1 answers with: the OpenAPI spec is generated from these, and the apps' clients from it."""

from __future__ import annotations

from typing import Any, Generic, Literal, TypeVar

from pydantic import ConfigDict, BaseModel, Field, field_validator, model_validator

from .. import agent_registry, board, decisions, projects, terminals, vault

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
    trace_days: int | None = Field(None, description="how many days it keeps its agents' runs' words; 0: for good "
                                                     "(MB-669)")


class MemberOut(BaseModel):
    id: str = Field(examples=["mem_1"])
    handle: str
    name: str
    kind: str = Field(description="human | agent | robot (automated, not an LLM: @board, a machine's node, an "
                                  "extension's own account)")
    role: str | None = Field(None, description="in the workspace: owner | admin | member | guest | agent")
    online: bool = Field(False, description="a person with an app on the stream now, or anyone active in "
                                            "the last 10 minutes")
    last_seen_at: str | None = None
    description: str | None = Field(None, description="their profile: what they work on, what they're good at")
    avatar_url: str | None = Field(None, description="their picture (512 px square WebP), signed; none: initials")
    session: "SessionOut | None" = Field(None, description="an agent session: where it runs and whether it's open")


class SessionOut(BaseModel):
    machine: str | None = None
    folder: str | None = None
    open: bool = False
    parent: str | None = Field(None, description="the agent it's a session of (handle)")


class MeChanges(BaseModel):
    """Only what's sent changes. board checks each, trimmed (rename, set_description): one it doesn't take is a
    400 that says why."""
    name: str | None = Field(None, description=f"your display name, up to {board.NAME_MAX} characters")
    handle: str | None = Field(None, description=f"unique: 1-{board.HANDLE_MAX} lowercase letters, digits, - or _, "
                                                 "starting with a letter or digit; at most once a day")
    description: str | None = Field(None, description=f"your profile's, up to {board.DESCRIPTION_MAX} characters; "
                                                      "empty clears it")


class AppOut(BaseModel):
    """An app signed in as you: the iPhone, iPad or Mac app, `mb`. Each signs in on its own and is
    signed out on its own."""
    id: str = Field(examples=["app_12"])
    name: str
    created_at: str | None
    last_used_at: str | None
    current: bool = Field(description="the app making this request")
    device: bool = Field(False, description="paired as a device (from another device, or marked where core runs): "
                                            "only a device answers sessions' questions and opens terminals")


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
    extensions: list[dict] = Field([], description="the integrations it runs, as it last reported them (on the "
                                                  "stream, or the Python node's heartbeat): id, version, state, and "
                                                  "`credentials` (forms a person fills in: id, title, help, item, "
                                                  "value, placeholder, needed, have, sign_in, open (the person "
                                                  "names the values), and `fields` for a form that asks for several "
                                                  "values) when it has any")
    publishing: "NodePublishingOut | None" = Field(None, description="what its folder-watching is doing (the "
                                                                    "Python node's heartbeat)")
    sessions: list["ResidentSessionOut"] = Field([], description="its resident agents' sessions")
    usage: list["SessionUsageOut"] = Field([], description="what each Claude Code session open on it uses, the "
                                                          "most memory first (James, thread 6216: measure first)")


class SessionUsageOut(BaseModel):
    """What one session on a node uses, as the node last measured it (footprint.rs)."""
    who: str = Field(description="the agent's handle when it's one of the node's, else the session's name")
    agent: bool = Field(description="whether `who` is an agent's handle")
    ram_mb: float | None = Field(None, description="its processes' memory, as Activity Monitor counts it")
    procs: int | None = Field(None, description="how many processes: its own tree, and any working in its "
                                                "scratch folder")
    top: list[tuple[str, float]] = Field([], description="its biggest processes by name, in MB, biggest first")
    scratch_mb: float | None = Field(None, description="its scratch folder, sized every 15 minutes")
    scratch_partial: bool = Field(False, description="the folder was too big to walk all of: it's at least that")
    seen_at: str | None = None


class ResidentSessionOut(BaseModel):
    """An agent's one session on the node (James, thread 1018 [5655]): what it's working on is its run's."""
    handle: str
    state: str = Field(description="working | idle | blocked | exited | missing | stopping")
    state_since: str | None = None


class PublishingJobOut(BaseModel):
    path: str | None = None
    stage: str | None = None
    progress: float | None = None
    started_at: str | None = None


class PublishingFailureOut(BaseModel):
    path: str
    error: str | None = None
    attempts: int | None = None


class NodePublishingOut(BaseModel):
    """A node publishing a folder's files as they change: its queue and what failed."""
    root: str | None = Field(None, description="the folder it watches")
    waiting: int | None = None
    queued: int | None = None
    published: int | None = None
    failed: int | None = None
    active: list[PublishingJobOut] = []
    failures: list[PublishingFailureOut] = []


class AuthorOut(BaseModel):
    id: str
    handle: str
    name: str
    kind: str
    avatar_url: str | None = Field(None, description="their picture, signed; none: initials")


class ChannelOut(BaseModel):
    """A channel (docs/dev/flatter-board.md): a list of posts, each with its thread; a DM is one per set of people."""
    id: str = Field(examples=["ch_2800"])
    kind: str = Field(description="channel | dm")
    name: str | None = Field(None, description="up to 200 characters, repeats allowed; a DM has none")
    topic: str | None = None
    members: list["AuthorOut"] | None = Field(None, description="who a DM is with, besides you")
    item: "PostItemOut | None" = Field(None, description="the task, epic or project it's for")
    created_by: "AuthorOut | None" = None
    created_at: str | None = None
    last_post_at: str | None = None
    last_post: "LastPostOut | None" = Field(None, description="its newest post or reply (who, the start of it, when)")
    post_count: int = Field(0, description="posts in the channel itself, replies in threads not counted")
    unread: int = Field(0, description="yours: posts from others you haven't read")
    mentions: int = Field(0, description="yours: unread posts that @mention you")
    read_through: str | None = Field(None, description="the last post you've read: open at the one after")
    joined: bool = Field(False, description="you're in it")
    group: str | None = Field(None, examples=["grp_3"], description="your group it's in")
    sync: "SyncOut | None" = None
    archived_at: str | None = Field(None, description="archived (MB-638): readable, and nothing changes in it until a "
                                                      "person restores it")
    archived_by: "AuthorOut | None" = None
    present: "list[PresentOut] | None" = Field(None, description="who's in it now (one channel's read only; "
                                                                 "`channel.present` events keep it current)")
    status: "list[StatusLineOut] | None" = Field(None, description="what's going on in it (one channel's read only; "
                                                                    "`channel.status` events say when to read it "
                                                                    "again): empty when nothing is")
    # with include= (MB-313: a channel's screen in one request, not four one after another)
    posts: "list[PostOut] | None" = Field(None, description="include=posts: the newest `limit` posts, oldest first")
    earlier: str | None = Field(None, description="include=posts: the cursor for the posts before those, when there "
                                                  "are more")
    pins: "list[PinOut] | None" = Field(None, description="include=pins: links pinned to it, first first")
    runs: "list[RunOut] | None" = Field(None, description="include=runs: agents' runs going on in it, newest first")
    available: "list[AvailableOut] | None" = Field(None, description="include=available: whom the post box suggests "
                                                                     "for @")


class AttachedFileOut(BaseModel):
    """A file on a post, with what the post shows of it. GET …/files/{id} has every version."""
    id: str = Field(examples=["file_1187"])
    name: str
    kind: str = Field(description="image | video | audio | page | model | document | timeline | other")
    version: str | None = Field(None, description="the version attached (the latest, unless the post named one)")
    number: int | None = Field(None, description="that version's number")
    role: str | None = Field(None, description="its main rendition's role")
    mime: str | None = None
    size: int | None = None
    width: int | None = None
    height: int | None = None
    duration: float | None = None
    url: str | None = Field(None, description="the main rendition, signed (good for a day)")
    thumb_url: str | None = Field(None, description="a screen-sized image to show: the image itself, or a "
                                  "video's poster")
    stream_url: str | None = Field(None, description="big media in the bucket: straight from it")
    page_url: str | None = Field(None, description="a page (HTML): where it opens, sandboxed")
    renditions: list["RenditionOut"] = Field([], description="every file of that version (the original, "
                                             "thumb, poster, proxy, waveform…), each with its sha256 for caches")


class ReactionOut(BaseModel):
    emoji: str
    count: int
    by: list[str] = Field(description="who reacted (handles), first first")
    mine: bool = Field(description="you're one of them")


class AnswerOut(BaseModel):
    by: str = Field(description="who answered or settled it (handle)")
    choice: int | None = Field(None, description="the option they chose, from 1; null when they wrote their own")
    text: str
    at: str
    post: str | None = Field(None, description="their reply in the thread, or the post that settled it")
    how: str = Field("answer", description="answer (a tap or own words) | asker (the agent that asked settled it) "
                                           "| reply (a reply named an option) | asked_again (a newer question "
                                           "replaced it) | marked (someone it's for marked it decided)")


class SignInOut(BaseModel):
    """An extension a decision adds that a person signs in to, once its first option is picked (EXT-173)."""
    extension: str
    machine: str | None = None


class DecisionOut(BaseModel):
    """A post that asks a person to choose (an agent's options and its pick)."""
    options: list[str]
    pick: int | None = Field(None, description="the asker's recommendation, from 1")
    asker: str
    for_: list[str] = Field(alias="for", description="who decides (member ids)")
    status: str = Field(description="open | answered | settled (decided in the conversation, not by a tap)")
    answer: AnswerOut | None = None
    sign_in: SignInOut | None = None

    model_config = {"populate_by_name": True}


class QuestionOption(BaseModel):
    key: str = Field(min_length=1, max_length=16, examples=["1"], description="what the node types into the pane")
    label: str = Field(min_length=1, max_length=200, examples=["Yes"])


class SpawnOut(BaseModel):
    """A /spawn or /despawn in a thread, drawn as a card (spawning.py keeps it on the post)."""
    handle: str = Field(description="the agent")
    type: str | None = Field(None, description="a harness extension id")
    label: str | None = Field(None, description="what the type reads as (Claude Code)")
    machine: str | None = None
    dir: str | None = Field(None, description="the folder it works in")
    status: str = Field(description="spawning | ready | failed | despawned")
    by: str | None = Field(None, description="who spawned or despawned it (handle)")
    task: str | None = Field(None, description="what it was spawned to do, if anything")
    note: str | None = Field(None, description="why it couldn't start")


class QuestionOut(BaseModel):
    """What an agent's session is waiting on (terminals.py, MB-259): its words and its options. An owner
    answers with a tap (POST …/questions/{id}/answer), and the agent's node types the key into its pane."""
    id: str = Field(examples=["q_12"])
    text: str
    kind: str = Field(description="permission | question")
    options: list[QuestionOption]
    state: str = Field(description="open | answered | gone (the session moved on without an answer from here)")
    answered_by: str | None = Field(None, description="who answered it (handle)")
    answer: str | None = Field(None, description="the key they chose")
    answered_at: str | None = None
    machine: str | None = Field(None, description="where the session is: a signed answer names it")
    pane: str | None = Field(None, description="the session's pane: a signed answer names it")


class Permission(BaseModel):
    """A permission rule asked for in a machine's ~/.claude/settings.json (permissions.py,
    docs/dev/permissions.md; MB-335): an owner approves it signed by their device (POST
    …/permissions/{id}/approve), and the machine's node adds it."""
    id: str = Field(examples=["perm_12"], description="a signed approval names it as `request`")
    rule: str = Field(examples=["Edit(//**/ios/MessageBoard/Support/DeviceKey.swift)"])
    list: str = Field(examples=["permissions.allow"], description="permissions.allow | permissions.ask | "
                                                                 "permissions.deny | autoMode.allow | "
                                                                 "autoMode.environment")
    machine: str = Field(description="whose settings file: a signed approval names it")
    file: str = Field(examples=["~/.claude/settings.json"])
    why: str
    asked_by: str | None = Field(None, description="who asked (handle)")
    state: str = Field(description="open | approved (its node is adding it) | added | failed | declined")
    decided_by: str | None = Field(None, description="who approved or declined it (handle)")
    device: str | None = Field(None, description="the device that signed the approval (its fingerprint)")
    result: str | None = Field(None, description="what the node said: added, or why it couldn't")


class PostItemOut(BaseModel):
    """The project item a post is about (create_post's task; MB-526): its chip opens the item."""
    id: str = Field(examples=["item_412"])
    ref: str | None = Field(None, examples=["PFE-12"])
    title: str
    state: str = Field(examples=["In progress"])
    category: str = Field(description="triage | backlog | todo | active | review | done | dropped")


class TextRefOut(BaseModel):
    """A reference in a post's text (docs/dev/references.md, "Refs in text"; MB-613): where it is, what was written
    there, and the object it names."""
    at: list[int] = Field(examples=[[0, 6]], description="[start, end) in UTF-16 code units, as NSRange and "
                                                         "JavaScript count")
    written: str = Field(examples=["@cairn"], description="the text there, as written")
    ref: "Ref"


class PostOut(BaseModel):
    id: str = Field(examples=["post_1803"])
    channel: str = Field(examples=["ch_2800"])
    in_thread: str | None = Field(None, examples=["post_32206"], description="the thread it's a reply in (its first "
                                                                              "post); none: a post in the channel")
    author: AuthorOut
    text: str
    created_at: str
    edited_at: str | None = None
    kind: str = Field("message", description="message | chart | spawn | question | …: what made it")
    files: list[AttachedFileOut] = Field([], description="the files attached, in order")
    reactions: list[ReactionOut] = Field([], description="in the order they were first added")
    mentions: list[str] = Field([], description="who it @mentions (handles)")
    refs: list[TextRefOut] = Field([], description="what its text names, each a span and its object (MB-613); "
                                                   "empty for an older post until the backfill reaches it")
    decision: DecisionOut | None = None
    secret_request: dict | None = Field(None, description="an agent asking for a secret (ask_secret): {name, "
                                                          "why, by, status: open | stored, stored_by, fields: the "
                                                          "values it named, [{name, title?, plain, optional}], "
                                                          "the form's first rows (MB-926), title: what the form "
                                                          "is called (MB-935)}; the apps draw it as a "
                                                          "card with Add it")
    machine: str | None = Field(None, description="the computer an agent posted from")
    links: list[str] = Field(default_factory=list, description="pages outside Pointman it links (EXT-83): https "
                                                                 "links, drawn as chips under it")
    call: str | None = Field(None, description="the call it's about (VOICE-16): its card, or what was shown in it")
    extension: dict | None = Field(None, description="an extension's answer (MB-276): {id, name, command, machine, "
                                                     "asked_by, status: running | done | failed, error?, problems?, "
                                                     "tapped_by?, tapped?, asked_on? (the asking app's device), "
                                                     "pane? {open, at}: the pane its answer opened, at that address "
                                                     "on that device (EXT-16)}")
    question: QuestionOut | None = Field(None, description="a question an agent's session is waiting on (kind "
                                                           "question): the apps draw it as a card with its options")
    permission: Permission | None = Field(None, description="a permission rule asked for in a machine's settings "
                                                            "(kind permission): the apps draw it as a card an owner "
                                                            "approves, signed")
    spawn: SpawnOut | None = Field(None, description="a /spawn or /despawn (kind spawn): the apps draw it as a small card "
                                                     "that follows the agent's state (MB-285)")
    reply_to: str | None = Field(None, description="the post it answers (replies.md): drawn as `reply_quote` above it")
    also_in_channel: bool = Field(False, description="a reply shown in the channel too")
    reply_quote: "ReplyQuoteOut | None" = Field(None, description="what `reply_to` says, so the quote draws without "
                                                                  "another fetch")
    thread: "ThreadOut | None" = Field(None, description="its thread, when it has replies: its line under the post")
    item: PostItemOut | None = Field(None, description="the project item it's about (the task it was posted with, or the item whose "
                                                       "own channel it's in): a chip that opens it")
    items: list[PostItemOut] = Field([], description="every project item it's about, once each: `item` first, then "
                                                     "each its text names, in the order written (MB-618). Each "
                                                     "lists it in its posts. An app that knows this shows these "
                                                     "and leaves `item` for older ones")
    pinned: Literal["post", "thread"] | None = Field(None, description="whether you pinned it (docs/dev/pins.md, "
                                                                       "MB-624): post, or thread with its thread; "
                                                                       "null: not pinned")


class LastPostOut(BaseModel):
    id: str | None = Field(None, examples=["post_18755"], description="the post (MB-611)")
    in_thread: str | None = Field(None, examples=["post_18722"], description="the thread it's a reply in")
    author: AuthorOut
    text: str = Field(description="the start of its words")
    at: str


class SyncOut(BaseModel):
    """A folder or file on a node that posts into this channel whenever it changes."""
    id: str | None = Field(None, examples=["sync_4"], description="DELETE …/syncs/{id} stops it")
    path: str
    paused: bool


class PresentOut(BaseModel):
    """An agent in a channel now: active (working there, or read or did something there just now) or
    watching (in the channel, its session open, doing nothing here)."""
    member: AuthorOut
    state: str = Field(description="active | watching")
    doing: str | None = None
    working: bool = Field(False, description="a run of it is working in this channel")
    until: str = Field(description="when an active face goes, unless something new happens")


class StatusLineOut(BaseModel):
    """An agent at work in a channel, or owing it something (thread_status.py, MB-101)."""
    member: AuthorOut
    state: str = Field(description="working | quiet (a run with nothing for 15 min: maybe stuck) | waiting (on "
                                   "waiting_on) | overdue (its expect_by passed with nothing new) | offline (its "
                                   "machine's node not seen for 2 min)")
    doing: str | None = Field(None, description="working or quiet: the run's activity")
    since: str = Field(description="when this state began")
    last_active_at: str | None = None
    waiting_on: list[AuthorOut] = []
    expect_by: str | None = Field(None, description="when it said it would report")
    run: str | None = None
    channel: str | None = Field(None, description="where it's at work, when that's another channel (an item's "
                                                  "owner or doers, working in the channel they were spawned in)")
    post: str | None = Field(None, description="the post that set this wait or promise")


class ReplyQuoteOut(BaseModel):
    """The post a reply answers, as its one-line quote shows it."""
    id: str = Field(examples=["post_1803"])
    author: AuthorOut
    text: str = Field(description="its first 140 characters (empty once it's deleted)")


class ThreadOut(BaseModel):
    """A post's thread (docs/dev/flatter-board.md "Thread"), as its first post's line shows it: "3 replies · 1 new ·
    last 04:38", with who replied."""
    post: str = Field(examples=["post_32206"], description="its first post")
    channel: str = Field(examples=["ch_2800"])
    replies: int
    last_reply: str | None = Field(None, description="its newest reply")
    last_reply_at: str | None = None
    people: list[str] = Field([], description="who replied (handles), the latest first, at most 5")
    unread: int = Field(0, description="replies from others you haven't read")
    following: bool = Field(False, description="you follow it (posted, mentioned or followed by hand)")
    done_at: str | None = Field(None, description="you marked it done, and nothing new has come since")


class PostInChannel(BaseModel):
    post: PostOut
    channel: ChannelOut


class PostBody(BaseModel):
    text: str = Field("", max_length=40_000, description="text, files, or both")
    files: list[str] = Field([], max_length=12, description="files to attach (ids from POST …/files), in order")
    item: str | None = Field(None, examples=["PFE-12"],
                             description="the project item it's about: a ref or an id (item_412), in this workspace. "
                                         "Left out, a post in an item's own thread is about that item")
    blocks: list[dict[str, Any]] | None = Field(None, description="what the apps draw under its text (blocks_version 2): "
                                                "docs/dev/panes.md's display blocks, stack, heading, text, stat, meter, "
                                                "ring, table, list, chart, code, diff, image, timeline and empty, each "
                                                "with an id unique in the post, at most 64 KB as JSON. One that doesn't "
                                                "check refuses the post (400), saying where and why. Needs `text` too: "
                                                "the summary notifications, search and agents read")

    @field_validator("blocks")
    @classmethod
    def with_text(cls, blocks, info):
        if blocks and not (info.data.get("text") or "").strip():
            raise ValueError("a post with blocks needs text too: a line or two saying what they show")
        return blocks

    @model_validator(mode="after")
    def says_something(self):
        if not self.text.strip() and not self.files:
            raise ValueError("a post needs text or files")
        return self


class NewPost(PostBody):
    """A post in a channel, or a reply in a post's thread (replies.md, flatter-board.md "Posting")."""
    in_thread: str | None = Field(None, description="a post whose thread it goes in (a reply's own id means the thread "
                                                    "it's in)")
    reply_to: str | None = Field(None, description="the post it answers, which shows as its reply")
    also_in_channel: bool = Field(False, description="a reply shown in the channel too")


class SearchOut(BaseModel):
    """Posts that match, best first, the channels they're in, in the same order, files whose
    name or path matches the words, and tasks that match by words (a ref typed whole, AGC-16, first)."""
    posts: list[PostOut]
    channels: list[ChannelOut]
    files: list["FileOut"] = []
    items: list["ItemOut"] = []


class RankedHit(BaseModel):
    """A channel or an item (task, project...) that matches, with its score: relevance × navboost ×
    recent activity (core's search.ranked)."""
    kind: Literal["channel", "item"]
    score: float
    channel: ChannelOut | None = None
    item: "ItemOut | None" = None


class RankedOut(BaseModel):
    """Threads and items that match, best first."""
    results: list[RankedHit]


class EditPost(BaseModel):
    text: str = Field(min_length=1, max_length=40_000)


class Settle(BaseModel):
    choice: int | None = Field(None, ge=1, le=decisions.MAX_OPTIONS, description="the option it came to, from 1")
    text: str | None = Field(None, max_length=2000, description="or what was decided, in words")


class Answer(BaseModel):
    """Choose an option (from 1), or answer in your own words."""
    choice: int | None = Field(None, ge=1, le=decisions.MAX_OPTIONS)
    text: str | None = Field(None, max_length=2000)


class AnswerResult(BaseModel):
    reply: PostOut
    decision: DecisionOut


class InboxItem(BaseModel):
    post: PostOut
    why: str = Field(description="mention | dm | reply (to a post of yours) | thread (a reply in a thread you follow) "
                                 "| needs (it needs you, or puts a decision to you) | job (a job's result for you)")
    unread: bool = Field(description="newer than what you've seen of your inbox")
    alert: bool = Field(False, description="whether it notifies you (alerts.py): it's in your Needs you, @mentions you "
                                           "or is a DM with you. The apps put up a banner for these only")
    channel_name: str | None = Field(None, description="its channel's name (none for a DM)")


class InboxPage(BaseModel):
    items: list[InboxItem]
    next: str | None = None
    unread: int = Field(description="unread items in your inbox, in every workspace")


class NeedsYouItem(BaseModel):
    kind: str = Field(description="Needs you's: decision (or a card that asks you) | stuck (a run your post woke "
                                  "has done nothing for 30 min) | offline (its machine's node is gone): `post` is "
                                  "the post that woke it. Asked of you's (MB-849): question | request (an agent "
                                  "asking you to do something, or a post that names you)")
    post: PostOut
    channel: ChannelOut


class NeedRecordOut(BaseModel):
    """A record waiting on you (docs/dev/needs-you.md): a program, a node or an agent says it's blocked, done or
    failed, with one button that does something about it."""
    id: str = Field(description="stable and hierarchical: `<machine>/…` from a node, `core/…`, `agents/<handle>/…`",
                    examples=["mac-m4/terminals/term_42/build"])
    state: str = Field(description="blocked | error | done (a done one until you've seen it); none you've dismissed "
                                   "at its version")
    kind: str | None = Field(None, description="with blocked: permission | question | auth | setup | decision")
    app: str | None = Field(None, description="who reported it", examples=["claude-code"])
    title: str | None = None
    msg: str | None = None
    progress: int | None = Field(None, description="0 to 100, when it's known")
    action: dict | None = Field(None, description="one button: `{label, open}` opens a https:// or pointman:// link; "
                                                  "`{label, command, machine, params}` runs a node command as you")
    version: int = Field(description="goes up each time it changes: say it when you mark it seen or dismiss it")
    alert: bool = Field(False, description="whether it notifies you (alerts.py): blocked on you or failed, not done")
    updated_at: str
    agent: str | None = Field(None, examples=["refposts"], description="the agent it's about (a handle), from its id")
    node: str | None = Field(None, examples=["mac-m4"], description="the node it's from (its name), from its source")
    channel: str | None = Field(None, description="the channel its button opens")
    post: str | None = Field(None, description="the post its button opens")
    workflow: str | None = Field(None, examples=["flow_12"], description="the workflow that put it there: a "
                                                                          "needs_you step's card, a draft waiting, or "
                                                                          "its failing")


class NeedSeen(BaseModel):
    version: int = Field(description="the version you were shown: a newer one shows again")


class NeedDone(BaseModel):
    # any value is taken here, so the route can say 400 to one that isn't a reason; the spec says what's right
    reason: Any = Field("complete", examples=["dismissed"],
                        json_schema_extra={"type": "string", "enum": list(decisions.DONE_REASONS)},
                        description="complete (you dealt with it) or dismissed (taken off without acting), kept with "
                                    "the mark")


class NeedsReport(BaseModel):
    incarnation: int = Field(ge=0, description="this node process's, when it started (unix ms): a newer one wins")
    rev: int = Field(ge=0, description="goes up with each set this process sends: an older one that comes late is "
                                       "ignored")
    records: list[dict] = Field(description="the node's whole set: what it leaves out is gone")


class ReadThrough(BaseModel):
    through: str | None = Field(None, description="read up to this post (default: all of it)")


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


class ExtensionPaneOut(BaseModel):
    """A pane an extension fills (its manifest's [[panes]]; docs/dev/panes.md): the apps open it from a
    link its [[links]] match, a project item or a /command, as `opens` says."""
    id: str = Field(examples=["view"])
    title: str
    format: str = Field(description="blocks | board | page | video | call")
    opens: list[str] = Field([], description="link | item | command | menu (picked by hand, no target)")
    targets: str | None = Field(None, description="the command that lists what it can open "
                                                  "({targets: [{target, name, key}]}), for the Project pane's Add")


class ExtensionSettingsPageOut(BaseModel):
    title: str = Field(examples=["Ambient"], description="the extension's name when its manifest gives none")
    keys: list[str] = Field(description="each an app.* setting (settings/app.toml) or a property of its own settings")


class ExtensionOut(BaseModel):
    id: str = Field(examples=["resolve"])
    name: str
    version: str
    summary: str | None = None
    platforms: list[str] = []
    commands: list[ExtensionCommandOut] = []
    tools: list[str] = Field([], description="tools it gives agents")
    settings: dict = Field(description="JSON Schema (type object), drawn as a form per machine")
    source: dict | None = Field(None, description="from its own repo (MB-37): repo, tag, commit, sha256 (a "
                                                  "compiled one's builds: platform → sha256) and added_at; "
                                                  "none for one core ships")
    panes: list[ExtensionPaneOut] = Field([], description="the panes it fills, so the apps know which opens "
                                                          "for a link it claims (loupe, thread 5179 [5301])")
    settings_page: ExtensionSettingsPageOut | None = Field(None, description="its page in Settings: these settings, "
                                                                            "in order (EXT-190)")


class ExtensionOnNodeOut(BaseModel):
    node: str
    machine: str | None = None
    via: str = Field("stream", description="stream (the Rust node) | heartbeat (the Python node)")
    version: str | None = None
    state: str | None = Field(None, description="running | starting | failed | off; installed (a harness)")
    status: dict = Field({}, description="its latest status event, e.g. resolve.status or blender.status; a harness's "
                                         "`how`: pointman (`pm add`'s copy), npm, cask, formula, native, nix, other")
    events: dict[str, dict] = Field({}, description="each event kind's latest, as the node last sent it, e.g. "
                                                    "rota.accounts (Python nodes' heartbeats; loupe, thread 2255 "
                                                    "[3517])")


class ExtensionFilesOut(BaseModel):
    extensions: list[str] = Field(examples=[[".blend"]])
    open_with: str | None = Field(None, description="the app a Mac opens them in, when it has it")
    preview: str | None = Field(None, description="the command that makes something every app can show")


class ExtensionSignInStateOut(BaseModel):
    per: str = Field(description="workspace (GitHub: its App, installed once for everyone) | person (an MCP "
                                 "server like Spacesheep: each person's own)")
    signed_in: bool = Field(description="the workspace, or you (an agent: its person), signed in already")
    machines: list[str] = Field([], description="person: the machines your sign-in works on. An MCP server's "
                                                "tokens are sealed to the machine that signed in, so each "
                                                "machine that runs it needs its own")


Scope = Literal["all"] | list[str]


class WorkspaceExtensionOut(ExtensionOut):
    """One of the workspace's extensions (MB-237; James, thread 2650 [3287]): anything added to Pointman,
    whether it runs in core (GitHub) or on nodes (Resolve, Rota, Spacesheep, behaviours, whose text the node
    adds to its runs' prompts, and the workspace's MCP servers: James, thread 10562 [10780])."""
    # a plain string, never an enum: a core newer than an app may send a kind the app doesn't know, which it shows as
    # a plain row while the rest of the list still loads (loupe, thread 10873 [11045])
    kind: str = Field(
        "extension", examples=["harness"],
        description="what it is, open to kinds added later: extension (packaged: from core or its own repo) | behaviour "
                    "(guidance an agent is granted) | mcp (an MCP server made with PUT …/extensions/{id}, changed and "
                    "removed the same way) | harness (a harness agents run on: claude, codex, gemini; each node in "
                    "`nodes` has it, `status.how` says how: pointman for `pm add`'s copy) | profile (an agent profile: "
                    "/spawn <name> --profile <profile>; `agents` are those spawned from it) | configuration (only "
                    "settings and a Settings page, no program; ready once a node has it). An app shows a kind it "
                    "doesn't know by its name, for a newer app to manage")
    scope: Scope = Field("all", examples=["all", ["mac-m4"]],
                         description="where it's meant to be: \"all\" (every node, ones that join later too) or "
                                     "machines' names. A packaged one installed before scopes: where it runs now")
    runs_in: str = Field("node", description="core | node")
    adds: list[str] = Field([], description="what it adds, in this order: commands | tools (for agents) | events | "
                                            "mcp (an MCP server for sessions) | guidance (a behaviour) | links "
                                            "(link pills) | accounts (forms for its accounts) | agent (an agent "
                                            "profile: /spawn <name> --profile <profile>)")
    state: str = Field("available", description="ready (on a node, connected, on for an agent, or a profile an "
                                                "agent is from) | available (nothing has it yet) | needs_sign_in")
    sign_in: ExtensionSignInStateOut | None = Field(
        None, description="when it has a sign-in of its own: POST …/extensions/{id}/sign-in with no form")
    nodes: list[ExtensionOnNodeOut] = Field([], description="the workspace's nodes that have it")
    could_add: list[str] = Field([], description="machines that have the app it drives (from its manifest's "
                                                  "detect) but don't run it: \"Blender is installed here: add it?\"")
    agents: list[str] = Field([], description="a behaviour or an MCP server: the agents granted it (handles), "
                                              "PUT/DELETE …/extensions/{id}/agents/{handle}; a profile: the agents "
                                              "spawned from it")
    outputs: list[str] = Field([], description="the kinds of output it makes, which every app already draws")
    files: list[ExtensionFilesOut] = Field([], description="file types it understands")
    detail: dict = Field({}, description="its own: GitHub's follows, installations, app, links and hook_url; "
                                         "an `[mcp]` extension's `server`")
    url: str | None = Field(None, description="mcp: an http server's address")
    command: str | None = Field(None, description="mcp: a stdio server's program")
    args: list[str] = Field([], description="mcp: a stdio server's arguments")
    oauth: bool = Field(False, description="mcp: signed in to, per person (POST …/extensions/{id}/sign-in)")
    headers: dict[str, str] = Field({}, description="mcp: an http server's headers, each a vault secret "
                                                    "(secret:NAME), never a value")
    env: dict[str, str] = Field({}, description="mcp: a stdio server's environment, each a vault secret (secret:NAME)")
    signed_in: list[str] = Field([], examples=[["mac-m4"]],
                                 description="mcp (oauth): the nodes in its scope that hold your tokens (your "
                                             "agents use them)")


class McpExtensionIn(BaseModel):
    """An MCP server, whole (PUT …/extensions/{name}): a new one, or one that's there replaced, its grants kept.
    What it leaves out is the default: no headers or env, not OAuth, every node."""
    model_config = ConfigDict(extra="forbid")
    kind: Literal["mcp"]
    url: str | None = Field(None, max_length=2000, examples=["https://mcp.linear.app/mcp"],
                            description="an http server: https://, or http:// on the node's own machine (localhost)")
    command: str | None = Field(None, max_length=500, examples=["npx"], description="a stdio server's program")
    args: list[str] | None = Field(None, max_length=64, examples=[["-y", "@sentry/mcp-server"]])
    oauth: bool = Field(False, description="signed in to (POST …/sign-in), each person once: an http server "
                                           "with no headers")
    headers: dict[str, str] | None = Field(None, examples=[{"Authorization": "secret:LINEAR_KEY"}],
                                           description="http: each value a vault secret as secret:NAME (the whole "
                                                       "value, like `Bearer …`); anything else is refused")
    env: dict[str, str] | None = Field(None, examples=[{"SENTRY_TOKEN": "secret:SENTRY_TOKEN"}],
                                       description="stdio: each value a vault secret (secret:NAME)")
    nodes: Scope | None = Field(None, examples=["all", ["mac-m4"]],
                                description="\"all\" (left out: every node, ones that join later too) or machines' "
                                            "names")


class ExtensionNodesIn(BaseModel):
    nodes: Scope | None = Field(None, examples=["all", ["mac-m4", "nixos"]],
                                description="\"all\" (left out: every node, ones that join later too) or machines' "
                                            "names")


class ExtensionInstallIn(ExtensionNodesIn):
    want: str | None = Field(None, max_length=64, examples=[">=0.4,<1"],
                             description="the versions those nodes keep to (`pm add rota==0.3.0`), as uv's; empty: "
                                         "any, the newest. Left out: what each kept to before")
    allow_unverified: bool = Field(False, description="an owner, an admin or one of the workspace's nodes confirmed "
                                                      "the marketplace's warning for a required dependency from a "
                                                      "community publisher, so it's added too")


class ExtensionJobOut(BaseModel):
    machine: str
    job: str = Field(examples=["job_12"], description="its job.updated events say when that node is done")


class ExtensionJobsOut(BaseModel):
    extension: str
    scope: Scope = Field(description="where it's meant to be now")
    jobs: list[ExtensionJobOut] = Field(description="one per node asked now; a node that's off, or joins later, is "
                                                    "asked when it connects")
    needs: list[dict] = Field([], description="its dependencies (dependencies.py), once per state: {id, kind, "
                                              "required, why, version, state, tier, action, name, machines (where "
                                              "that state holds), added (to the catalogue by this call), jobs (the "
                                              "installs this call sent for it), error? (why it wasn't added)}. The "
                                              "required ones are added and installed with it, a community "
                                              "publisher's only with allow_unverified; the optional ones are listed")

class RenditionOut(BaseModel):
    """One of a version's files: the original, or what goes with it (a poster, a page's files)."""
    role: str = Field(examples=["video"])
    name: str
    mime: str | None = None
    size: int | None = None
    width: int | None = None
    height: int | None = None
    duration: float | None = Field(None, description="seconds")
    sha256: str
    url: str = Field(description="signed, good for a day; on this server. Images take ?w=<pixels> for a "
                     "screen-sized WebP")
    stream_url: str | None = Field(None, description="big media in the bucket: straight from it, for players")


class VersionOut(BaseModel):
    id: str = Field(examples=["ver_2210"])
    number: int
    created_at: str
    caption: str | None = None
    by: str | None = Field(None, description="who published it (handle)")
    notes: int = 0
    renditions: list[RenditionOut]
    page_url: str | None = Field(None, description="a page (HTML): where it opens, sandboxed")
    link: "LinkOut | None" = Field(None, description="where it opens elsewhere, for a button on its card "
                                                   "(Open in Figma, Open link)")
    timeline: dict | list | None = Field(None, description="Resolve's tracks and markers, for a timeline's strip")
    meta: dict = Field({}, description="render details and the like, as the publisher gave them")
    source: dict | None = Field(None, description="where it came from (the project, the render)")


class LinkOut(BaseModel):
    url: str = Field(examples=["https://www.figma.com/design/0f3c"])
    label: str = Field(examples=["Open in Figma"])


class FileOut(BaseModel):
    id: str = Field(examples=["file_1187"])
    name: str
    kind: str = Field(examples=["video"], description="image | video | audio | page | model | document | timeline | other")
    project: str = Field(description="the project it's in (slug)")
    path: str = Field(description="its path on the machine it came from (Copy path, Republish)")
    created_at: str
    updated_at: str
    version_count: int
    open_notes: int = 0
    latest: VersionOut | None = None
    versions: list[VersionOut] | None = Field(None, description="every version, newest first (one file only)")


class NewRendition(BaseModel):
    sha256: str = Field(pattern=r"^[0-9a-f]{64}$", description="bytes this workspace has uploaded")
    name: str = Field(min_length=1, max_length=255)
    role: str | None = Field(None, pattern=r"^[a-z_]{1,20}$",
                             description="image | video | audio | document | file …; default from the type")
    mime: str | None = Field(None, max_length=200)
    width: int | None = Field(None, ge=1, le=board.PX_MAX)
    height: int | None = Field(None, ge=1, le=board.PX_MAX)
    duration: float | None = Field(None, ge=0, le=board.SECONDS_MAX, description="seconds")


class NewVersion(BaseModel):
    renditions: list[NewRendition] = Field(min_length=1, max_length=500, description="the original first")
    caption: str | None = Field(None, max_length=2000)


class NewFile(NewVersion):
    name: str = Field(min_length=1, max_length=255)
    kind: str | None = Field(None, description="default: from the first rendition")


class StartUpload(BaseModel):
    sha256: str = Field(pattern=r"^[0-9a-f]{64}$")
    size: int = Field(ge=0, le=1 << 40)
    mime: str | None = Field(None, max_length=200)


class UploadPartOut(BaseModel):
    number: int
    size: int
    url: str = Field(description="PUT the part's bytes here (signed, good for 12 hours)")


class UploadOut(BaseModel):
    """Where an upload is. `done`: the workspace has these bytes, and files may use them."""
    id: str | None = Field(None, examples=["upl_5f2c…"], description="none when there's nothing to send")
    sha256: str
    size: int
    done: bool
    received: int = Field(description="bytes core has (through core), or in finished parts (to the bucket)")
    via: str = Field(description="core: PUT the bytes to the upload at `received` | bucket: PUT each part to its URL")
    part_size: int | None = None
    parts: list[UploadPartOut] = Field([], description="to the bucket: the parts still to send")


class EventOut(BaseModel):
    """Something that happened. `post` is the post as it is now (for new posts, edits and reactions, and a
    channel.created's first post when the channel was made with one)."""
    cursor: str = Field(examples=["evt_90210"], description="pass back as `after` to continue from here")
    type: str = Field(examples=["post.created"],
                      description="channel.created | channel.updated | channel.archived | channel.restored (a channel "
                                  "made, renamed, given a topic or an item, archived or restored: `channel_info`) | "
                                  "channel.members (someone joined or left: `channel_info`) | post.created | "
                                  "post.edited | post.deleted | reaction.changed | channel.read (yours, from another "
                                  "app: `read_through`) | thread.read (yours: a thread's replies read further, "
                                  "`post_id` its first post) | thread.updated (a thread's count or newest reply "
                                  "changed: `post_id`, `thread`) | run.updated (an agent's run started, "
                                  "changed or finished) | agent.updated (an agent's settings) | job.updated (a job "
                                  "for a machine queued, moved on or finished) | channel.present (who's in a channel changed) | channel.status (what's going on in a channel changed) | item.created | item.updated | item.moved | work.updated (an agent at work started, changed or stopped) | question.updated (a question card answered, or "
                                  "gone) | permission.updated (a permission card approved, added, failed or "
                                  "declined) | layout.updated (this device's panes' layout, saved from another device "
                                  "that shares it or by an agent of yours; only to the apps that use it) | config.updated (yours: your settings, changed on "
                                  "another device, by the CLI or in app.toml) | themes.updated (yours: a theme of "
                                  "yours added, changed or deleted, on another device or in "
                                  "~/.config/pointman/themes/) | project.updated (a project made, "
                                  "connected or gone: `projects` is the workspace's list now) | project.archived | "
                                  "project.restored (a project archived or brought back: `item` is it, `projects` "
                                  "the workspace's list now) | group.updated (yours: one of your groups made, changed "
                                  "or deleted, or a channel's place in it: `group`, null once deleted) | "
                                  "call.started | call.updated | call.ended (a call in the channel, "
                                  "VOICE-16: the typed API's events carry it) | run.events (a run's node sent more of its events, MB-669: "
                                  "the typed API's events carry them) | "
                                  "member.created (someone joined the workspace: `member`) | member.updated (a "
                                  "member's name, handle, picture, description, kind or role changed, or an agent "
                                  "was taken away or brought back: `member`) | node.updated (a node came or went, "
                                  "or its version, disk or extensions' states changed: `node`) | "
                                  "needs_you.changed (yours: what's waiting on you changed: `needs_you`) | "
                                  "device.updated (yours: a device of yours registered, renamed, let in, taken out "
                                  "or forgotten, or a machine pinned or unpinned it: GET /v1/me/devices) | "
                                  "today.updated (Today's sections changed: `today` names them) | extension.updated "
                                  "(one of the workspace's extensions added, changed, removed, granted to an agent "
                                  "or taken off one, installed, uninstalled or signed in to: `extension`) | approval.created | "
                                  "approval.updated (yours: a command asking to act as you, and every change to it: "
                                  "`approval`) | follow.updated (yours: a thread you follow, marked done, or followed "
                                  "or unfollowed: `post_id`, `follow`) | pane.controlled (yours: who "
                                  "controls one of your panes now, or that nobody does: `pane_control`) | pin.added "
                                  "(yours: a post pinned, or its with_thread changed: `pin`, `post_id`) | pin.removed (yours: "
                                  "unpinned: `post_id`)")
    at: str
    workspace: str
    channel: str | None = Field(None, examples=["ch_2800"])
    in_thread: str | None = Field(None, description="for a reply: the thread it's in (its first post)")
    post_id: str | None = Field(None, description="the post it's about; for thread.read, thread.updated and "
                                                  "follow.updated, the thread's first post")
    post: PostOut | None = None
    read_through: str | None = Field(None, description="channel.read, thread.read: read up to this post")
    run: "RunOut | None" = Field(None, description="run.updated: the run as it is now")
    agent: "AgentOut | None" = Field(None, description="agent.updated: its settings as they are now")
    job: "JobOut | None" = Field(None, description="job.updated: the job as it is now")
    present: list[PresentOut] | None = Field(None, description="channel.present: who's in the channel now")
    status: list[StatusLineOut] | None = Field(None, description="channel.status: what's going on in the channel now")
    item: "ItemOut | None" = Field(None, description="item.created / item.updated / item.moved / project.archived / "
                                                     "project.restored: the item as it is now")
    move: "MoveOut | None" = Field(None, description="item.moved: the move")
    work: "list[AtWorkOut] | None" = Field(None, description="work.updated: that agent at work now, as GET "
                                                              "…/at-work shows it (empty: it's stopped)")
    question: QuestionOut | None = Field(None, description="question.updated: the question as it is now (also "
                                                           "in `post`)")
    permission: Permission | None = Field(None, description="permission.updated: the request as it is now (also "
                                                            "in `post`)")
    counts: "EventCounts | None" = Field(None, description="post.created, post.deleted, channel.read: "
                                                           "your badges after it, so the apps needn't ask")
    layout: "LayoutOut | None" = Field(None, description="layout.updated: this device's layout as it is now")
    config: "ConfigOut | None" = Field(None, description="config.updated (yours): your settings as they are now")
    themes: "ThemesVersion | None" = Field(None, description="themes.updated (yours): your themes' version now; "
                                                      "GET /v1/me/themes has them")
    projects: "list[ConnectedProject] | None" = Field(None, description="project.updated, project.archived, "
                                                       "project.restored: the workspace's projects as GET "
                                                       "/v1/workspaces/{ws}/projects lists them now")
    channel_info: "ChannelOut | None" = Field(None, description="channel.created, channel.updated, channel.archived, "
                                                               "channel.restored, channel.members: the channel as GET "
                                                               "…/channels/{ch} gives it to you now (null: not one you "
                                                               "see)")
    group: "GroupOut | None" = Field(None, description="group.updated (yours): the group as it is now (null: deleted)")
    member: "MemberOut | None" = Field(None, description="member.created / member.updated: the member as GET "
                                                         "…/members lists them now (null: no longer listed, like an "
                                                         "agent taken away)")
    node: "NodeOut | None" = Field(None, description="node.updated: the node as GET …/nodes lists it now")
    extension: "ExtensionChange | None" = Field(None, description="extension.updated: which extension, and how it "
                                                                  "changed (GET …/extensions has the list)")
    approval: "ApprovalOut | None" = Field(None, description="approval.created / approval.updated (yours): a "
                                                            "command on a machine asking to act as you, as it is now")
    needs_you: "list[NeedsYouItem] | None" = Field(None, description="needs_you.changed (yours): what's waiting on "
                                                                    "you now, as GET …/needs-you lists it")
    needs_records: "list[NeedRecordOut] | None" = Field(None, description="needs_you.changed (yours): the records "
                                                                         "waiting on you now, as GET …/needs-you/records "
                                                                         "lists them")
    asked: "list[NeedsYouItem] | None" = Field(None, description="needs_you.changed (yours): what's asked of you "
                                                                "now, as ListAsked lists it (MB-849)")
    today: "TodayUpdated | None" = Field(None, description="today.updated: which of Today's sections changed, and "
                                                         "its version now")
    thread: ThreadOut | None = Field(None, description="thread.updated: the post's thread now (unread: yours)")
    follow: "FollowOut | None" = Field(None, description="follow.updated (yours): the follow as GET …/follows "
                                                         "lists it now (null: you don't follow it any more)")
    pane_control: "PaneControl | None" = Field(None, description="pane.controlled (yours): who controls one of your "
                                                                 "panes now, or that nobody does (`until` null). A "
                                                                 "Mac app on `machine` shows it's being controlled")
    pin: "PostPinOut | None" = Field(None, description="pin.added (yours): the pin as GET …/pins lists it now (null: "
                                                       "unpinned since, a pin.removed follows)")


class PaneControlBy(BaseModel):
    person: str = Field(description="whose device controls it, by handle")
    device: str = Field(description="the device's name, as it joined (\"James's MacBook Pro\")")


class PaneControl(BaseModel):
    """Who controls a pane (docs/dev/panes.md, "Remote control"; EXT-58), as its node last said."""
    machine: str
    extension: str
    pane: str = Field(examples=["pane_42"])
    by: PaneControlBy | None = None
    until: int | None = Field(None, description="unix seconds; null: nobody controls it now")
    reason: str | None = Field(None, description="why control ended or was refused, as the node said")


class PaneControlIn(BaseModel):
    """Control a pane from this device, or stop (signed: null). The grant is signed: {op: "pane.control", ws,
    machine, extension, pane, until, ts, nonce}, `until` at most an hour after `ts`."""
    signed: "Signed | None" = None


class FollowOut(BaseModel):
    """A thread you follow (replies.md), Slack's Threads view: you started it, replied in it, were @mentioned in it,
    or chose to."""
    post: PostOut = Field(description="its first post")
    thread: ThreadOut
    channel: ChannelOut
    latest: PostOut | None = Field(None, description="its newest reply")
    unread: int = Field(0, description="replies from others since where you've read it to")
    done: bool = Field(False, description="you marked it done, and nothing new has come since")
    reason: str = Field(description="started | replied | mentioned | manual")
    followed_at: str


class EventCounts(BaseModel):
    """A reader's badges after an event, as GET …/channels and the inbox count them."""
    unread: int = Field(description="the event's channel: threads with new posts from someone else")
    mentions: int = Field(description="the event's channel: unread posts that @mention you")
    inbox: int = Field(description="your inbox: posts waiting for you")
    needs_you: int | None = Field(None, description="what's waiting on you in the event's workspace (GET "
                                                    "…/needs-you); needs_you.changed brings the list")


class EventPage(BaseModel):
    items: list[EventOut]
    next: str = Field(description="the cursor to continue from")
    gap: bool = Field(False, description="too far behind to replay (or the log was pruned): reload what you show, "
                                         "then continue from `next`")


class RunActivityOut(BaseModel):
    """One change in what a run was doing."""
    at: str
    activity: str = Field(examples=["Running xcodebuild test (iPad, Dawn)"])
    steps: int | None = Field(None, description="its tool calls so far, then")


class RunItemEpicOut(BaseModel):
    id: str = Field(examples=["item_123"])
    ref: str | None = Field(None, examples=["MB-123"])
    title: str


class RunItemOut(BaseModel):
    """The project item a run is working on (MB-212), and how that's known."""
    id: str = Field(examples=["item_201"])
    ref: str | None = Field(None, examples=["MB-201"])
    title: str
    state: str
    epic: RunItemEpicOut | None = None
    how: str = Field(description="channel (the run is in a channel for the item) | changed (it changed the item) | "
                                 "mentioned (the post that woke it names it)")


class RunOut(BaseModel):
    """An agent's run: a session woken for a post, from start to finish."""
    id: str = Field(examples=["run_412"])
    agent: AuthorOut
    status: str = Field(description="running | cancelling | done | failed | cancelled")
    channel: str | None = Field(None, description="left out when it's one you can't see")
    trigger: str | None = Field(None, description="the post that woke it")
    started_at: str
    finished_at: str | None = None
    activity: str | None = Field(None, description="what it's doing now, while it runs")
    steps: int | None = None
    summary: str | None = None
    error: str | None = None
    cost_usd: float | None = None
    item: RunItemOut | None = Field(None, description="the project item it's working on, when there's one")


class RecentOut(BaseModel):
    """Something an agent at work did a little earlier."""
    text: str = Field(examples=["Running the suite"])
    at: str


class AtWorkOut(BaseModel):
    """An agent at work (MB-212): a run woken for a post, or an open session nobody woke (a terminal, a
    resident pane), with where it is and the project item it's on."""
    agent: AuthorOut
    machine: str | None = Field(None, examples=["mac-m4"])
    how: str = Field(description="run (woken for a post) | session (open, and nobody woke it)")
    state: str = Field(description="working (on something now) | waiting (blocked on a person: a question) | "
                                   "idle (open, between things)")
    run: str | None = Field(None, examples=["run_412"], description="how = run: GET …/runs/{run} has the rest")
    channel: str | None = None
    activity: str | None = Field(None, description="what it's doing now: a run's activity, else its newest "
                                                   "doing in that channel")
    since: str = Field(description="when this run or session started")
    active_at: str = Field(description="its last sign of life")
    item: RunItemOut | None = Field(None, description="the project item it's on, when there's one")
    recent: list[RecentOut] = Field([], description="up to 3 things it did before `activity`, the latest first: a "
                                                     "run's earlier activities, a session's doings in other channels")


class LastSeenOut(BaseModel):
    channel: str
    name: str | None = Field(None, description="the channel's name")
    at: str


class AvailableOut(BaseModel):
    """Someone you could @mention, and whether they'd answer now."""
    member: AuthorOut
    status: str | None = Field(None, description="working (on something now) | live (using the board) | "
                                                  "wakes (core wakes it when mentioned) | none: away")
    registered: bool | None = Field(None, description="an agent: in the registry with a machine and folder, so a "
                                                      "mention can wake it; false: nothing wakes it (null: a person)")
    activity: str | None = Field(None, description="working: what on")
    description: str | None = None
    machine: str | None = Field(None, description="an agent session's machine")
    last_active_at: str | None = None
    in_channel_at: str | None = Field(None, description="last posted in the channel you asked about")
    last_post: LastSeenOut | None = Field(None, description="where they last posted in a channel")
    score: float = Field(0.0, description="how good a suggestion they are here (the list is best first): "
                                          "posted in the channel, mentioned and answered, recent, available")
    limited: dict | None = Field(None, description="out of usage now (unheard.limits): its account's limit, with "
                                                   "resets_at when the node said it")
    mention: str | None = Field(None, description="what to type after @ for them, when it isn't their handle: "
                                                  "the handle as shown they chose (Atlas [Grokbot])")


class AgentLimits(BaseModel):
    max_minutes: float | None = Field(None, ge=0, le=agent_registry.LIMIT_TOPS["max_minutes"],
                                      description="stop a run after this long (0: no limit)")
    max_budget_usd: float | None = Field(None, ge=0, le=agent_registry.LIMIT_TOPS["max_budget_usd"],
                                         description="per run (0: no cap)")
    max_runs_per_hour: float | None = Field(None, ge=0, le=agent_registry.LIMIT_TOPS["max_runs_per_hour"])


class AgentOut(BaseModel):
    """An agent and its settings (the registry): where it runs, and how."""
    id: str = Field(examples=["mem_42"])
    handle: str
    name: str
    description: str | None = None
    machine: str | None = Field(None, description="the machine whose node runs it")
    folder: str | None = Field(None, description="its project folder there")
    harness: str = Field("claude", description="a harness extension id")
    model: str | None = None
    mcp: str = Field("board", description="board: the board's tools only (faster) | all: every connector")
    resident: bool = Field(False, description="lives in an open session in its node instead of a run per wake")
    limits: AgentLimits = AgentLimits()
    behaviors: list[str] = Field([], description="behaviours granted it (extension ids): its node adds those it has "
                                                 "installed to each wake prompt. PUT/DELETE …/extensions/{id}/agents/"
                                                 "{handle} change them")
    mcp_servers: list[str] = Field([], description="claude.ai connectors granted to it (\"claude.ai Google Drive\"), "
                                                   "the same way. The workspace's MCP servers list their agents (GET "
                                                   "…/extensions)")
    permissions: list[str] = Field([], description="Claude Code permission rules a person granted it "
                                                   "(\"Bash(gh pr merge:*)\"): its runs may do these without asking")
    profile: str | None = Field(None, description="the agent profile it's from (an extension's id): its node adds "
                                                  "the profile's persona to each run")
    notes: str | None = Field(None, description="the workspace's notes for it (at most 4000 characters): its node "
                                                "adds them after the persona, under \"Notes from your workspace\"; "
                                                "an upgrade of its profile never touches them")
    voice: str | None = Field(None, description="its voice in calls: the voice engine's id (Kokoro's, like af_heart); "
                                                "null: none yet. No two agents in a workspace share one")
    voice_speed: float = Field(1.0, description="how fast it speaks in calls, 0.5 to 2 (1: as the engine speaks)")
    source: str | None = Field(None, description="node: as its machine's wake.toml says | core: edited here | "
                                                 "none: not set up")
    wakes: bool = Field(False, description="a node wakes it when it's mentioned")
    updated_at: str | None = None
    updated_by: str | None = Field(None, description="who last edited it (handle); none when imported")


class ApprovalRoute(BaseModel):
    method: str = Field(examples=["PUT"])
    path: str = Field(examples=["/v1/workspaces/ws_1/extensions/*"], description="`*` for one segment")


class ApprovalCall(BaseModel):
    method: str
    path: str
    status: int | None = Field(None, description="its answer's; null while it runs")
    at: str


class ApprovalAsker(BaseModel):
    model_config = ConfigDict(extra="forbid")
    command: str = Field(max_length=120, description="the asking process's command line (pm)")
    tty: str = Field(max_length=32, description="its controlling terminal (ttys004, pts/3)")
    pid: int
    at: str = Field(max_length=40, description="when it asked, ISO-8601 UTC (2026-10-21T10:02:11Z)")


class ApprovalOut(BaseModel):
    """A command on a machine asking to act as you, approved from your device (approvals.py; thread 10562 [11205],
    [11215]): its card, and the calls it made once approved."""
    id: str = Field(examples=["apr_12"])
    person: str = Field(description="whose devices decide (a handle)")
    machine: str
    asked_by: str = Field(description="the node that asked (its token's name)")
    command: str = Field(description="the command as typed")
    summary: str
    routes: list[ApprovalRoute]
    limit: int = Field(description="how many calls at most (a read card's: 0, as its calls aren't counted)")
    request_sha256: str = Field(description="what a device signs: SHA-256 (lowercase hex) of canonical JSON (sorted "
                                            "keys, `,` and `:`, UTF-8 unescaped) of {command, routes, limit, machine, "
                                            "expires_at}, and a setup card's `setup` and `plan` (an upgrade card's "
                                            "`upgrade` and `plan`; a read card's `kind` and `lasts`, and its "
                                            "`asker` when it has one), each as served here")
    state: str = Field(description="pending | approved | denied | expired | done")
    created_at: str
    expires_at: str = Field(description="pending until then: decided by then, or expired")
    approved_at: str | None = None
    ends_at: str | None = Field(None, description="approved: its calls run until then (or done)")
    decided_by_device: str | None = Field(None, description="the fingerprint of the device that approved or denied it")
    calls: list[ApprovalCall] = []
    kind: str = Field("command", description="command: a node's command acting as you; setup: core's card for a "
                                             "spawn from an agent profile whose dependencies aren't in place, whose "
                                             "calls core runs itself once it's approved; upgrade: core's card for an "
                                             "agent profile's release that asks for more than the version the "
                                             "workspace approved, run the same way; read: a node's card to read as "
                                             "you (GET routes only) while `pm`'s view is open")
    lasts: int | None = Field(None, description="a read card's: the seconds it reads for once approved (12 h at "
                                                "most), or until its node's done. Its hash covers it")
    asker: ApprovalAsker | None = Field(None, description="a read card's: what asked, as its node saw it (PT-10). "
                                                            "Its hash covers it")
    setup: dict | None = Field(None, description="a setup card's: {profile, version, agent, machine, needs, rules, "
                                                 "capabilities}, each need {id, kind, required, state, why?, "
                                                 "version?, tier?, action?, name?} (dependencies.py). Its hash covers "
                                                 "it, as served")
    upgrade: dict | None = Field(None, description="an upgrade card's (upgrades.py): {profile, from, to, added: "
                                                   "{dependencies, rules, capabilities}, persona_diff?}: the versions, "
                                                   "the required dependencies' ids, rules and capabilities the new one "
                                                   "adds, and a community publisher's persona and skills changes as a "
                                                   "unified diff. Its hash covers it, as served")
    plan: list[dict] | None = Field(None, description="a setup or upgrade card's: the calls Approve runs, in order, "
                                                      "each {method, path, body?} (no `body` key for one that sends "
                                                      "none). Its hash covers it, as served")


class ApprovalsPage(BaseModel):
    items: list[ApprovalOut]


class ApprovalAsk(BaseModel):
    model_config = ConfigDict(extra="forbid")
    machine: str = Field(min_length=1, max_length=64)
    command: str = Field(max_length=1000)
    summary: str = Field(max_length=200)
    routes: list[ApprovalRoute] = Field(max_length=16)
    limit: int | None = Field(None, description="how many calls at most, 1 to 100 (a command's); a read card has "
                                                "none")
    kind: Literal["command", "read"] = Field("command", description="read: GET routes only, for `lasts` seconds")
    lasts: int | None = Field(None, description="a read card's seconds once approved, 60 to 43200 (12 h, when left "
                                                "out)")
    person: str | None = Field(None, max_length=64, description="an owner's handle; left out, the machine's owner")
    asker: ApprovalAsker | None = Field(None, description="a read card's: the process that asked, as the node saw "
                                                          "it (PT-10). The card shows it and its hash covers it")


class ApprovalCallIn(BaseModel):
    model_config = ConfigDict(extra="forbid")
    machine: str = Field(min_length=1, max_length=64)
    method: str = Field(max_length=8)
    path: str = Field(max_length=2000)
    body: object | None = None


class ExtensionChange(BaseModel):
    id: str = Field(examples=["linear"], description="the extension's id (an MCP server's name)")
    change: Literal["added", "changed", "removed", "granted", "revoked", "installed", "uninstalled", "signed_in"]
    by: str | None = Field(None, examples=["loupe"], description="the handle of whoever installed or uninstalled it "
                           "(a person, an agent or a node's machine); null for a change nobody made by hand")


class AgentChanges(BaseModel):
    """Only what's sent changes; null clears a setting. An agent's behaviours and connectors are granted, not set
    here: PUT/DELETE …/extensions/{id}/agents/{handle}."""
    model_config = ConfigDict(extra="forbid")
    machine: str | None = None
    folder: str | None = None
    harness: str | None = None
    model: str | None = None
    mcp: str | None = None
    resident: bool | None = None
    limits: AgentLimits | None = None
    permissions: list[str] | None = Field(None, description="Claude Code permission rules, the whole list; [] or null "
                                                            "for none")
    profile: str | None = Field(None, description="an agent profile in the workspace's catalogue (its id); null for "
                                                  "none")
    notes: str | None = Field(None, max_length=4000, description="the workspace's notes for it, added to its runs' "
                                                                "prompts after its persona; \"\" or null for none")
    voice: str | None = Field(None, min_length=1, max_length=32, pattern=agent_registry.VOICE.pattern,
                              examples=["af_heart"], description="its voice in calls: the voice engine's id (a-z, 0-9 "
                                                                 "and _); null for none. 409 when another agent in the "
                                                                 "workspace has it")
    voice_speed: float | None = Field(None, ge=agent_registry.VOICE_SPEEDS[0], le=agent_registry.VOICE_SPEEDS[1],
                                      description="how fast it speaks, 0.5 to 2; null for 1")


class AgentRegistration(BaseModel):
    """Where core wakes an agent from now on: its machine and folder (the machine's node still checks the folder
    against its own allowlist at every wake)."""
    machine: str = Field(min_length=1, max_length=64)
    folder: str = Field(min_length=1, max_length=500, description="an absolute path there, or ~/…")
    harness: str | None = Field(None, description="a harness extension id [default: as it was, else claude]")
    model: str | None = None
    resident: bool | None = Field(None, description="lives in an open session in its node instead of a run per wake")
    session_id: str | None = Field(None, min_length=1, max_length=64,
                                   description="the Claude session it is (`pointman agents move`): 409 when the "
                                               "handle is another session's member; kept as the agent's one "
                                               "session, which core resumes when it wakes it")


class AgentSessionOut(BaseModel):
    """An agent's conversation as core knows it (`pointman agents move`, MB-418): each part null when core
    doesn't know it."""
    handle: str
    session_id: str | None = Field(None, description="its session member's own, else the one core keeps for it "
                                                     "(the session its wakes resume), else its newest run's")
    folder: str | None = Field(None, description="the registry's, else its member's, else that session's as its "
                                                 "machine reports it")
    machine: str | None = Field(None, description="the registry's, else its member's, else where that session's "
                                                  "machine reports it")
    open: bool | None = Field(None, description="that session is open now: its machine reports it open, or its "
                                                "node as a resident session (null with no session)")


class AgentMove(BaseModel):
    """Move an agent's session into a node, from any machine (`pointman agents move`, #board-eng [9487], [9510]):
    into its own machine's node, or another's."""
    model_config = ConfigDict(populate_by_name=True)
    from_: str | None = Field(None, alias="from", min_length=1, max_length=64,
                              description="the machine it runs on [default: the one core knows for its session]")
    to: str | None = Field(None, min_length=1, max_length=64,
                           description="the machine whose node it moves into [default: the one it runs on]")
    folder: str | None = Field(None, min_length=1, max_length=500,
                               description="its folder there, for a move to another machine [default: the same "
                                           "path with the home folder swapped]")
    dry_run: bool = Field(False, description="the nodes say what they would do, and do nothing")
    signed: dict | None = Field(None, description="a device's signature for the move, passed to the node unchanged")


class NodeAgentRegistration(AgentRegistration):
    """A node registering an agent for a person's tap (the `agents.register` job it's doing), or for a move (the
    `agents.move` job)."""
    job: int = Field(description="the agents.register or agents.move job, running on this node")


class NodeLiveSession(BaseModel):
    """A node starting an agent's live session in a voice call (VOICE-6, docs/dev/call.md "Live sessions"): in a call
    pane on this machine, or in a call hosted on another machine, its words relayed (VOICE-23). Exactly one."""
    pane: str | None = Field(None, examples=["pane_40"], description="the open call pane on this machine the agent joins")
    call: str | None = Field(None, examples=["call_12"], pattern=r"^call_[1-9][0-9]*$",
                             description="a live call hosted on another machine, which the agent was asked into "
                                         "(VOICE-23): its words go through core's call relay")
    channel: int | None = Field(None, examples=[17032], ge=1,
                                description="the channel the call is in. Needed with `pane`; with `call`, the "
                                            "call's own when left out")


class UnregisteredAgentOut(BaseModel):
    """An agent that posts under its name but that nothing wakes: no machine and folder in the registry."""
    id: str = Field(examples=["mem_42"])
    handle: str
    session: bool = Field(description="a Claude Code session's member that chose a name (update_me), not an agent "
                                      "with a token of its own")
    open: bool = Field(description="its session is open now (it reads the board itself until it closes)")
    machine: str | None = Field(None, description="where it seems to run: its session's machine, as reported")
    folder: str | None = Field(None, description="and its folder there")
    last_post_at: str | None = None
    renamed_at: str | None = None


class NewChannel(PostBody):
    """A channel: its name, topic and `item` (the task, epic or project it's for, and its first post's), and an
    optional first post (text, files or blocks); you're in it."""
    name: str = Field(min_length=1, max_length=200, description="up to 200 characters; names repeat")
    topic: str | None = Field(None, max_length=500)

    @model_validator(mode="after")
    def says_something(self):
        if not self.name.strip():
            raise ValueError("a channel needs a name")
        return self


class NewDM(BaseModel):
    with_: list[str] = Field(alias="with", min_length=1, max_length=8, description="who it's with (handles), "
                                                                                  "besides you")
    model_config = {"populate_by_name": True}


class ChannelChanges(BaseModel):
    """A channel's name, topic or item: each given changes, "" takes a topic or an item off."""
    name: str | None = Field(None, min_length=1, max_length=200)
    topic: str | None = Field(None, max_length=500)
    item: str | None = Field(None, description="the task, epic or project it's for (a ref or an id); \"\" for none")


class PinOut(BaseModel):
    url: str
    title: str | None = None
    pinned_by: str = Field(description="handle")
    pinned_at: str


class NewPostPin(BaseModel):
    with_thread: bool = Field(False, description="pin it with its thread: it opens there")


class PostPinOut(BaseModel):
    """A post you pinned (docs/dev/pins.md, MB-624): yours alone, like a bookmark, one per post. Not a channel's pinned
    link (PinOut). One whose post was deleted since stays, its `post` a missing Ref and its excerpt empty."""
    post: "Ref"
    channel: "Ref"
    in_thread: str | None = Field(None, description="a reply's: the thread it's in, by its first post")
    with_thread: bool = Field(description="pinned with its thread: it opens there")
    pinned_at: str
    author: "Ref"
    excerpt: str = Field(description="the post's text on one line, at most 200 characters; empty once it's deleted")
    active_at: str = Field(description="its thread's newest reply, else the post's own time (MB-849)")
    unread: int = Field(0, description="replies by others in its thread past where you've read it to")


class NoteOut(BaseModel):
    """A note on a file: a review comment, at a moment (timecode) and a spot (x, y), if it has them."""
    id: str = Field(examples=["note_77"])
    file: str
    version: str | None = None
    text: str
    timecode: float | None = Field(None, description="seconds into a video or audio")
    x: float | None = Field(None, description="0..1 across")
    y: float | None = Field(None, description="0..1 down")
    author: str | None = Field(None, description="handle")
    resolved: bool = False
    created_at: str
    updated_at: str
    post: str | None = Field(None, description="the post it made, when it @mentioned someone")
    synced_at: str | None = Field(None, description="when the machine with the project last applied it (a marker)")
    sync_info: dict | None = None


class NewNote(BaseModel):
    text: str = Field(min_length=1, max_length=10_000)
    version: str | None = Field(None, description="the version it's about (default: none in particular)")
    timecode: float | None = Field(None, ge=0, le=board.SECONDS_MAX, description="seconds in")
    x: float | None = Field(None, ge=0, le=1)
    y: float | None = Field(None, ge=0, le=1)


class NoteChanges(BaseModel):
    text: str | None = Field(None, min_length=1, max_length=10_000)
    resolved: bool | None = None


class SecretVersionOut(BaseModel):
    version: int
    stored_by: str | None = Field(None, description="handle")
    machine: str | None = Field(None, description="where it was stored from")
    at: str
    expires_at: str | None = None
    status: str


class SecretLogOut(BaseModel):
    action: str = Field(description="stored | saved | run | resealed | granted | ungranted | revoked | revealed")
    version: int | None = None
    by: str | None = Field(None, description="handle")
    machine: str | None = None
    detail: str | None = Field(None, description="a path, a command, who for: never a value")
    at: str


class NewSecret(BaseModel):
    """A secret from an app (MB-62): core makes the version and says which machines' keys to seal it to;
    the app seals it on the device and sends the sealed copies (PUT …/secrets/{id}/seals). Core never
    has the value."""
    name: str = Field(min_length=1, max_length=64, examples=["GRAFANA_API_KEY"])
    access: list[str] = Field([], description="handles that may use it besides you")
    expires_hours: float | None = Field(None, gt=0, le=vault.HOURS_MAX, description="only for something short-lived")
    note: str = Field("", max_length=300)
    request: str | None = Field(None, description="the post of an agent's ask_secret, which this answers")
    channel: str | None = Field(None, examples=["ch_649"],
                                description="the channel it was added in: once it's sealed, core says there that "
                                            "it's in the vault (its name, version and who may use it, never the "
                                            "value). A `request` is answered on its own card instead")
    post: str | None = Field(None, examples=["post_412"],
                             description="the form command's card it belongs to (MB-1190), run by you: core moves "
                                         "it once it's sealed; `channel` is then ignored")


class SealTarget(BaseModel):
    machine: str
    key: str = Field(description="the machine's approved public key, to seal to (the vault's v1 format)")


class SecretMade(BaseModel):
    id: str = Field(examples=["sec_412"], description="the version's id: each seal is bound to its number")
    item: str
    version: int | None
    seal_to: list[SealTarget]


class Seal(BaseModel):
    machine: str
    sealed: str = Field(max_length=200_000)


class Seals(BaseModel):
    seals: list[Seal] = Field(min_length=1, max_length=64)


class ExtensionSignInStart(BaseModel):
    """Sign in from the app: with `form`, one of an extension's accounts (MB-216), which its node signs in;
    without, the extension's own sign-in (MB-237): GitHub's App, or an MCP server's OAuth on a node."""
    nodes: Scope = Field("all", examples=["all", ["mac-m4"]],
                         description="\"all\" (left out) or machines' names: your OAuth sign-in starts on one of "
                                     "them that the extension is on, and then works on every machine it's on. With "
                                     "`form`, they must come down to one machine")
    form: str | None = Field(None, min_length=1, max_length=64,
                             description="the credential form's id (the node's `credentials`)")
    label: str = Field("", max_length=32, description="for a form whose item has {label}: which account")
    start: str | None = Field(None, max_length=2048, pattern=r"^https://",
                              description="where its sign-in starts (EXT-156): the https page the person typed in "
                                          "the form's Sign-in page row, which the extension opens")
    channel: int | None = Field(None, ge=1, description="with `form`: the channel it was started in, where a post, "
                                                        "as you, names it once it's done (MB-1056)")
    post: int | None = Field(None, ge=1, description="with `form`: the form command's card it belongs to (MB-1190), "
                                                     "run by you, which core moves as it goes; `channel` is then "
                                                     "ignored")


class ExtensionSignInOut(BaseModel):
    id: str | None = Field(None, examples=["sgn_12"], description="an account's sign-in, to follow and send "
                                                                  "the code to; none for an extension's own")
    state: str = Field(description="starting | code (open `url`, then send the code) | waiting (show `code`, "
                                   "open `url`: it finishes by itself once the page says yes) | open (open `url`; "
                                   "nothing to send) | storing | done | failed")
    job: str | None = Field(None, examples=["job_12"], description="the node's job that starts it")
    url: str | None = Field(None, description="the sign-in page, once the node has it")
    prompt: str | None = Field(None, description="what to tell the person about the code")
    code: str | None = Field(None, examples=["B6A7-33B7"], description="waiting: the code the person enters on "
                                                                         "the page, to show large with a Copy button")
    waits: bool = Field(False, description="nothing is sent back: the sign-in finishes once the page says yes "
                                           "(EXT-69)")
    item: str | None = Field(None, description="the vault item it stores, like rota.work")
    version: int | None = Field(None, description="the version stored, once done")
    error: str | None = None
    pane: dict | None = Field(None, description="sign in in this pane of the extension, in place of `url` (EXT-156): "
                                                "{open, target}, opened on the sign-in's machine beside the form "
                                                "with Control on; Save sends the code \"save\"")
    note: str | None = Field(None, description="done: the extension's line about what it kept, to show with it "
                                               "(EXT-156)")


class ExtensionSignInCode(BaseModel):
    code: str = Field(min_length=1, max_length=4096, description="what the sign-in page showed")


class NodeSecret(BaseModel):
    sign_in: str = Field(examples=["sgn_12"])
    name: str = Field(min_length=1, max_length=128, description="the item the sign-in's start named")


class NodeHarnessSignIn(BaseModel):
    """A harness's sign-in file, as its node found it changed in the machine's home (AGC-93): stored as a new
    version of `<harness>.signin` (its `n`th file: `<harness>.signin.<n>`) for every machine the harness is on."""
    machine: str = Field(min_length=1, max_length=128)
    harness: str = Field(pattern=r"^[a-z][a-z0-9_]{1,31}$", examples=["antigravity"])
    file: int = Field(default=0, ge=0, le=15, description="which of its manifest's sign_in files")


class NodeVaultHeld(BaseModel):
    """One item a node keeps (MB-730): its name, the version's `secret` id the seal is bound to, and the extension it
    was given for (none: an extension's own `<extension>.<label>` item, given for the node)."""
    model_config = ConfigDict(extra="ignore")
    name: str = Field(min_length=1, max_length=128)
    secret: int
    extension: str | None = Field(default=None, max_length=32)


class NodeVaultSync(BaseModel):
    """What a node keeps of the vault, for core to say which of it is stale (POST /v1/node/vault/sync)."""
    model_config = ConfigDict(extra="ignore")
    machine: str = Field(min_length=1, max_length=64)
    held: list[NodeVaultHeld] = Field(default_factory=list, max_length=512)


class NodeJournalRecord(BaseModel):
    """One thing a node did without core, told afterwards (MB-730): `key` is the node's, unique to it, so a record sent
    again is taken once; `at` is when the node did it (Unix seconds); `by` who it was for; `body` the kind's own."""
    model_config = ConfigDict(extra="ignore")
    key: str = Field(min_length=8, max_length=64, pattern=r"^[A-Za-z0-9_-]+$")
    kind: str = Field(min_length=1, max_length=64)
    at: float
    by: str = Field(default="", max_length=64)
    body: dict[str, Any] = Field(default_factory=dict)


class NodeJournal(BaseModel):
    """A batch of a node's journal (POST /v1/node/journal), at most 256 records."""
    model_config = ConfigDict(extra="ignore")
    machine: str = Field(min_length=1, max_length=64)
    records: list[NodeJournalRecord] = Field(max_length=256)


class NodeExtFile(BaseModel):
    """A new version of an extension's own file (extfiles.py): its text, at most 256 KiB as UTF-8 (refused here when it
    has more characters than that, before the route counts its bytes)."""
    model_config = ConfigDict(extra="forbid")
    text: str = Field(max_length=256 << 10)


class SecretOut(BaseModel):
    """An item in the vault: its versions, who may use it, the machines that hold it, and every use.
    Never its value: that's sealed to machines' keys, and only a node opens it."""
    name: str
    note: str | None = None
    kind: str | None = None
    keys: list[str] | None = Field(None, description="an .env's variable names")
    created_by: str | None = None
    created_at: str
    version: int | None = Field(None, description="the current version")
    expires_at: str | None = None
    expired: bool = False
    access: list[str] = Field([], description="who may use it (handles)")
    machines: list[str] = Field([], description="the machines that can open the current version")
    versions: list[SecretVersionOut] = []
    log: list[SecretLogOut] = []


class MachineKeyOut(BaseModel):
    """A machine's key for secrets: approved, it can open what's sealed to it."""
    machine: str
    status: str = Field(description="approved | pending | changed (a new key to approve) | rejected")
    fingerprint: str = Field(description="the key it sent: compare it with what the machine shows")
    approved_fingerprint: str | None = None
    sent_at: str | None = None
    approved_at: str | None = None
    approved_by: str | None = None
    key: str | None = Field(None, description="the approved public key (base64), to seal to; null until approved")
    devices: list[str] = Field(default_factory=list, examples=[["1A2B-3C4D-5E6F-7A8B"]],
                               description="the devices its node has pinned, its roots, by fingerprint, as it last "
                                           "said (empty when it pins none, or doesn't say)")


class MachineDecision(BaseModel):
    fingerprint: str = Field(min_length=4, max_length=200, description="the fingerprint you compared with what "
                                                                       "the machine shows: only that key is approved")


class NewNode(BaseModel):
    name: str = Field(min_length=1, max_length=32, pattern=r"^[A-Za-z0-9_-]+$", examples=["james-mbp"],
                      description="the machine's name, as `--nodes` takes it: letters, digits, - and _, and not `all`")


class NodeMade(BaseModel):
    """A machine of yours and its node's token, shown this once."""
    token: str = Field(description="the node's own token (role daemon), bound to this machine: keep it there")
    machine: str


class MyNodeOut(BaseModel):
    """A machine you added from one of your devices (POST /v1/me/nodes)."""
    machine: str
    created_at: str
    app: str | None = Field(None, examples=["app_12"], description="the app that added it, as GET /v1/apps lists "
                                                                    "it (null once it's signed out)")
    last_seen_at: str | None = Field(None, description="when its node last called core")


class JobOut(BaseModel):
    """Work for a machine: a render, a still, a preview, an extension's command. Its node reports
    progress and the result (a render's is the file it published)."""
    id: str = Field(examples=["job_412"])
    kind: str = Field(examples=["blender.render"])
    params: dict = {}
    status: str = Field(description="queued | running | done | failed | cancelled")
    progress: float | None = Field(None, description="0..100")
    message: str | None = Field(None, description="what it says now (frames done, time left, the device)")
    result: dict | None = None
    file: str | None = Field(None, description="the file it published, when it did")
    machine: str | None = Field(None, description="the machine it's for (none: any that can)")
    requested_by: str | None = Field(None, description="handle")
    taken_by: str | None = Field(None, description="the node doing it")
    created_at: str
    updated_at: str


class NewJob(BaseModel):
    kind: str = Field(min_length=1, max_length=80)
    params: dict = {}
    machine: str | None = Field(None, max_length=64)
    waited_for: float | None = Field(None, ge=0, le=86400, description="seconds its asker waits for its end itself: "
                                     "ending within them, it posts its asker no notice (EXT-245)")


class ChannelFileOut(BaseModel):
    """A file posted in a channel, in the order the channel shows them (what swiping through its media pages over)."""
    post: str
    file: AttachedFileOut
    timecode: float | None = Field(None, description="a note's moment, when the post is a note on a video")


class ProfileStatsOut(BaseModel):
    posts: int = 0
    channels_made: int = 0
    first_post_at: str | None = None
    last_post_at: str | None = None
    channels: list[dict] = Field([], description="where they post most: id, name, posts")


class ProfilePostOut(BaseModel):
    post: PostOut
    channel: str | None = Field(None, description="the channel's name (none for a DM)")
    channel_id: str | None = Field(None, examples=["ch_5"], description="the channel or DM it's in (MB-611)")


class ProfileOut(BaseModel):
    """Someone's profile: who they are, what they've done that you can see, and their posts, newest first."""
    member: MemberOut
    stats: ProfileStatsOut
    posts: list[ProfilePostOut]
    next: str | None = None


class InboxSeen(BaseModel):
    through: str = Field(description="the newest post you've seen (post id)")


class InboxCount(BaseModel):
    unread: int


class MentionOut(BaseModel):
    """An unread post that @mentions you, and where it is: what a channel's `mentions` counts (MB-611)."""
    post: str = Field(examples=["post_18755"])
    in_thread: str | None = Field(None, examples=["post_18722"], description="the thread it's a reply in; none: the "
                                                                             "channel itself")


class CommandArgOut(BaseModel):
    name: str
    hint: str | None = None
    optional: bool = False
    rest: bool = Field(False, description="takes the rest of the line")
    choices: list[str] | None = None
    prefixes: list[str] | None = None
    flag: str | None = Field(None, description="an option written `<flag> <value>`, after any of the arguments "
                                               "before it")
    choices_by: dict | None = Field(None, description="choices that depend on an earlier argument: {arg, values}")
    verbs: list[str] | None = Field(None, description="an extension's command: only after these verbs")
    title: str | None = Field(None, description="an extension's param: its schema's title, the apps' label for it")
    lines: bool = Field(False, description="an extension's param written over several lines (a checklist)")


class CommandOut(BaseModel):
    """What typing "/" in a composer offers."""
    name: str
    usage: str
    summary: str
    args: list[CommandArgOut] = []
    private: bool = Field(False, description="never posted: send it to POST …/commands/run (with `thread`, the one "
                                              "it's typed in), and show its `reply` to the person who ran it only; a "
                                              "post it makes shows in the thread as any does")
    extension: str | None = Field(None, description="an extension's own commands (MB-276): its id. Posted like any "
                                                    "command; its machine answers in the thread")
    verbs: list[dict] | None = Field(None, description="an extension's: each verb (the first argument), what it does, "
                                                      "`form`, the credentials form it opens in the apps, `machines` "
                                                      "(one: a machine is named when it's on several; any) and "
                                                      "`required`, the params it can't run without")


class CommandRun(BaseModel):
    text: str = Field(min_length=2, max_length=2000, examples=["/member add scene agent the virtual set",
                                                               "/pin https://example.com/spec Spec"])
    channel: int | str | None = Field(None, examples=["ch_868"],
                                      description="the channel it's run in (ch_… or its number): needed by one that "
                                                  "acts in a channel (/pin, /github, /secrets allow, an extension's verb)")
    in_thread: int | str | None = Field(None, examples=["post_33052"],
                                        description="a thread in that channel, by its first post (post_… or its "
                                                    "number): one that posts answers there")


class CommandResult(BaseModel):
    reply: str = Field(description="markdown, for the person who ran it only (it can hold a new token)")
    post: str | None = Field(None, examples=["post_1803"], description="the post it made in the channel, if it did")
    setup: dict | None = Field(None, description="`pointman spawn` from a profile whose dependencies need setting up: "
                                                 "{approval: \"apr_12\", for: [\"@james\"]}, the setup card it waits "
                                                 "on and whose it is (approvals.py)")


class SyncItemOut(BaseModel):
    """A folder or file on a node that's published into a channel (or a thread in it) whenever it changes."""
    id: str = Field(examples=["sync_4"])
    path: str
    channel: str
    in_thread: str | None = Field(None, examples=["post_33052"], description="the thread it posts in, by its first "
                                                                            "post; none: the channel itself")
    created_by: str | None = None
    created_at: str
    include_existing: bool = False
    paused: bool = False
    last_synced_at: str | None = None


class NewSync(BaseModel):
    path: str = Field(min_length=1, max_length=1000, description="relative to the machine's watched folder")
    channel: str = Field(examples=["ch_2800"], description="the channel it posts in (it makes none)")
    in_thread: str | None = Field(None, examples=["post_33052"], description="a thread in that channel, by its "
                                                                            "first post: it posts there as replies")
    include_existing: bool = Field(False, description="publish what's there now too, not only changes")


class FolderEntryOut(BaseModel):
    name: str
    path: str
    dir: bool
    size: int = 0
    mtime: float = 0
    count: int | None = Field(None, description="files inside (a folder)")
    kind: str | None = Field(None, description="a file's kind (image, video, …)")
    file: str | None = Field(None, description="the board file it published, when it's on the board")


class FolderOut(BaseModel):
    root: str | None = Field(None, description="the machine's watched folder")
    path: str
    updated_at: str | None = Field(None, description="when the machine last sent its file list")
    entries: list[FolderEntryOut] = []


class PushDevice(BaseModel):
    token: str = Field(min_length=8, max_length=400, description="the APNs device token")
    device_name: str | None = Field(None, max_length=100)
    environment: str = Field("production", pattern="^(production|development)$")
    topic: str | None = Field(None, max_length=100, pattern=r"^[A-Za-z0-9.\-]+$", examples=["ai.pointman.ios"],
                              description="the app's bundle id, which its pushes go to (MB-119: the app moved from "
                                          "ai.aurelio.dailies to ai.pointman.ios); one core doesn't know goes to its own")


class PushRegistered(BaseModel):
    enabled: bool = Field(description="core can send pushes now (it has an APNs key)")


class NewPairing(BaseModel):
    name: str | None = Field(None, max_length=64, description="what the new device will be called (it can say)")


class PairingOut(BaseModel):
    """A one-time code a new device trades for its own sign-in: show `link` as a QR."""
    code: str
    link: str = Field(description="pointman://pair?url=…&code=…: the QR's contents")
    expires_at: str


class Pair(BaseModel):
    code: str = Field(min_length=8, max_length=100)
    name: str | None = Field(None, max_length=64, description="this device's name, as Settings › Apps shows it")


class Paired(BaseModel):
    token: str = Field(description="this device's own app token: keep it in the keychain")
    member: str = Field(description="who it's signed in as (handle)")


class GrantDevice(BaseModel):
    name: str = Field(max_length=64, description="this device's name, as Settings › Apps shows it")
    kind: Literal["mobile", "desktop"] = Field(description="as in /v1/me/devices: mobile (iPhone, iPad) or desktop (Mac)")


class Grant(BaseModel):
    """A sign-in grant from api.pointman.ai (`POST /v1/workspaces/{name}/grant` there), for this device."""
    grant: str = Field(min_length=1, max_length=8192, description="the grant, as api.pointman.ai gave it (a JWT)")
    device: GrantDevice


class GrantedMember(BaseModel):
    id: str
    handle: str


class Granted(BaseModel):
    token: str = Field(description="this device's own app token, already a device's: keep it in the keychain")
    member: GrantedMember = Field(description="who it's signed in as")
    workspace: str = Field(description="the workspace it signed in to (ws_…)")


class Removal(BaseModel):
    """api.pointman.ai shutting someone out of the workspace (grants.py): a removal it signed."""
    removal: str = Field(min_length=1, max_length=8192, description="the removal, as api.pointman.ai signed it (a JWT)")


class Removed(BaseModel):
    removed: bool = Field(description="whether they were a member here (False: they never signed in)")
    member: str | None = Field(description="their handle here")
    tokens: int = Field(description="how many of their tokens (apps, nodes) were deleted")


class RoleChange(BaseModel):
    """api.pointman.ai giving a member a new role (grants.py): a role change it signed."""
    change: str = Field(min_length=1, max_length=8192, description="the role change, as api.pointman.ai signed it (a JWT)")


class RoleChanged(BaseModel):
    changed: bool = Field(description="whether they were a member here (False: never signed in, or left)")
    member: str | None = Field(description="their handle here")
    role: str = Field(description="their role now")
    was: str | None = Field(description="the role they had")


class ProgressOut(BaseModel):
    """What a person has done, counted for the looks they unlock (which look needs what is the apps')."""
    days_on_board: int = Field(description="days with at least one post of yours")
    days_in_a_row: int = Field(description="your current streak: days in a row with a post, up to today (or "
                                           "yesterday, if you haven't posted yet today), in your time zone")
    decisions_answered: int
    posts: int
    invite_url: str | None = Field(None, description="your invite link: none until sign-in is decided")
    joined: int = Field(0, description="people who joined through your link")
    unlock_all: bool = Field(False, description="everything that unlocks is open to you (for testing; set by an "
                                                "owner or admin)")


class StatusCountsOut(BaseModel):
    files: int
    versions: int
    open_notes: int
    open_jobs: int
    bytes_stored: int = Field(description="the bytes this workspace's files use")


class StatusOut(BaseModel):
    """Core and this workspace: its version, where files are kept, and counts."""
    version: str
    api: str
    storage: str = Field(description="local | s3")
    database: str = Field(description="sqlite | postgres")
    time: str
    counts: StatusCountsOut


class MemberChanges(BaseModel):
    unlock_all: bool | None = Field(None, description="open everything the apps unlock, for testing")


class Ref(BaseModel):
    """Anything named anywhere, as one shape the apps, the CLI and agents open (docs/dev/references.md, MB-611):
    resolved for whoever reads it."""
    kind: str = Field(examples=["agent"], description="person | agent | channel | thread | post | item | project | "
                                                      "milestone | sprint | label | file | node | machine | run | "
                                                      "extension | pane | workflow | workflow_run | secret | "
                                                      "link")
    id: str = Field(examples=["mem_7"], description="stable, while refs, handles and titles change")
    label: str = Field(examples=["@loupe"], description="what to show, as it is now; for no_access, only what was "
                                                       "written, never a title")
    url: str = Field(examples=["pointman://member/loupe"], description="its address")
    state: str = Field("open", description="open | done (closed, ended, despawned, archived) | missing (deleted) | "
                                           "no_access")
    image: str | None = Field(None, description="a person's or agent's picture, signed")


# The transition (docs/dev/references.md, "three moves"): each of these is still sent as before, a string (or a list
# of them), until the apps and the CLI read both; then core sends Refs, and the next build drops the strings.
Named = str | Ref
NamedList = list[str] | list[Ref]


class ItemOut(BaseModel):
    """An initiative, project, epic or task (docs/dev/projects.md). Status is in three parts: the
    kind's `state`, its fixed `category`, and an `outcome` once closed."""
    id: str = Field(examples=["item_412"], description="stable; refs can change")
    ref: str | None = Field(None, examples=["MB-14"], description="its global key (a project's is its key, MB)")
    slug: str | None = Field(None, examples=["core-model"], description="its name in its file")
    level: str = Field(description="initiative | project | epic | task")
    kind: str = Field(examples=["bug"])
    title: str
    body: str | None = None
    state: str = Field(examples=["In review"])
    category: str = Field(description="triage | backlog | todo | active | review | done | dropped")
    outcome: str | None = Field(None, description="once closed: completed | not_planned | duplicate")
    held: str | None = Field(None, description="paused on purpose, and why")
    owner: Named | None = Field(None, description="who's accountable (handle): a person or an agent")
    lead: Named | None = Field(None, description="a project's lead (handle)")
    team: str | None = Field(None, description="a project's team")
    goal: str | None = Field(None, description="what it's for, in a sentence (projects, initiatives)")
    doers: NamedList = []
    reviewers: NamedList = []
    parent: Named | None = Field(None, description="the item it's under (id)")
    project: Named | None = Field(None, description="the project it's in (its key)")
    sprint: Named | None = None
    milestone: Named | None = None
    needs: NamedList = Field([], description="items that must finish first (refs, else ids)")
    relates: NamedList = []
    duplicates: NamedList = []
    links: NamedList = Field([], description="PRs, threads, files, pages")
    done_when: list[str] = Field([], description="the evidence that closes it (its own, else its kind's)")
    priority: str | None = None
    estimate: float | None = None
    start: str | None = Field(None, description="when work is planned to begin (YYYY-MM-DD): a Gantt bar's left end")
    target: str | None = Field(None, description="when it's planned to finish (YYYY-MM-DD)")
    deadline: str | None = None
    why: str | None = Field(None, description="why the deadline is hard")
    appetite: str | None = None
    hill: str | None = None
    labels: NamedList = []
    rank: str = Field(description="its place in the manual order: sort by it")
    x: dict = Field({}, description="other tools' fields we don't map (x.<tool>.*), kept intact")
    body_refs: list[TextRefOut] = Field([], description="what its body names, each a span and its object (MB-613)")
    attention: list[str] = Field([], description="held | blocked | waiting | stale | working (worked out by the board)")
    waiting_on: list[Ref] = Field([], description="what blocks it, or who it waits on (MB-611; empty until core "
                                                  "sends Refs)")
    working: NamedList = Field([], description="agents at work on it now (handles): a live run in its thread, or "
                                               "one that changed it")
    progress: dict[str, int] | None = Field(None, description="epics and projects: their tasks by category "
                                                              "(initiatives: their projects)")
    channel: Named | None = Field(None, description="its own channel, once someone opens it (POST …/items/{item}/channel)")
    ready: bool = Field(description="open, not held, and nothing it needs is open")
    auto: bool = Field(False, description="a project's auto mode: when an item's last open need closes, its agents "
                                          "(its doers, else its owner) are told in its channel, each once it has "
                                          "nothing else in progress in the project")
    post_count: int = Field(0, description="posts about it in channels outside its own channel, carrying it or "
                                           "naming it in their text (MB-618): GET …/items/{item}/posts?elsewhere=true "
                                           "lists them")
    revision: int = Field(description="send it back as If-Match when you change it")
    created_at: str
    updated_at: str
    started_at: str | None = Field(None, description="when work on it actually began: its first move to active, "
                                                     "review or done that wasn't undone (or when it was made, if "
                                                     "it was made active or in review)")
    closed_at: str | None = Field(None, description="when it actually finished (done or dropped)")
    archived_at: str | None = Field(None, description="a project's: when it was archived (null: live). An archived "
                                                      "one is out of the lists and task search, read by its key")


class NewItem(BaseModel):
    level: str = Field(description="initiative | project | epic | task")
    title: str = Field(min_length=1, max_length=300)
    kind: str | None = Field(None, description="default: the level's own")
    key: str | None = Field(None, description="a project's key (MB): 2-10 capitals and digits")
    ref: str | None = Field(None, description="its leading tool's id (ALA-1893); default: the next in its project")
    state: str | None = Field(None, description="default: the kind's backlog state")
    parent: str | None = Field(None, description="the item it goes under (id or ref)")
    slug: str | None = Field(None, max_length=64)
    body: str | None = Field(None, max_length=100_000)
    owner: str | None = Field(None, description="handle")
    lead: str | None = Field(None, description="a project's lead (handle)")
    team: str | None = None
    goal: str | None = Field(None, max_length=2000)
    doers: list[str] = []
    reviewers: list[str] = []
    needs: list[str] = []
    links: list[str] = []
    sprint: str | None = None
    milestone: str | None = Field(None, description="its slug, in this item's project")
    priority: str | None = None
    estimate: float | None = Field(None, description=f"0 to {projects.ESTIMATE_MAX} (points or hours)")
    start: str | None = Field(None, description="YYYY-MM-DD: when work is planned to begin")
    target: str | None = None
    deadline: str | None = None
    why: str | None = None
    appetite: str | None = None
    hill: str | None = None
    held: str | None = None
    labels: list[str] = []
    done_when: list[str] | None = None
    auto: bool = Field(False, description="a project's auto mode")
    x: dict = {}


class ItemChanges(BaseModel):
    """Only what's sent changes; null clears. State changes by a move, never here."""
    project: str | None = Field(None, description="move a task or epic to this project (its key, GTM), with everything "
                                                  "under it: it keeps its id, history and posts, and gets a ref there; "
                                                  "its old ref still opens it. parent: an epic there, else the project")
    title: str | None = Field(None, min_length=1, max_length=300)
    kind: str | None = None
    slug: str | None = Field(None, max_length=64)
    body: str | None = Field(None, max_length=100_000)
    parent: str | None = None
    owner: str | None = None
    lead: str | None = None
    team: str | None = None
    goal: str | None = Field(None, max_length=2000)
    doers: list[str] | None = None
    reviewers: list[str] | None = None
    needs: list[str] | None = None
    relates: list[str] | None = None
    duplicates: list[str] | None = None
    links: list[str] | None = None
    links_add: list[str] | None = Field(None, description="links added to the ones it has, one that's there already "
                                                          "skipped: two adding at once both keep theirs (not with links)")
    links_remove: list[str] | None = Field(None, description="links taken off the ones it has (not with links)")
    sprint: str | None = None
    milestone: str | None = None
    priority: str | None = None
    estimate: float | None = Field(None, description=f"0 to {projects.ESTIMATE_MAX} (points or hours)")
    start: str | None = Field(None, description="YYYY-MM-DD: when work is planned to begin")
    target: str | None = None
    deadline: str | None = None
    why: str | None = None
    appetite: str | None = None
    hill: str | None = None
    held: str | None = None
    labels: list[str] | None = None
    done_when: list[str] | None = None
    auto: bool | None = Field(None, description="a project's auto mode: true | false")
    x: dict | None = None


class ItemChannelOut(BaseModel):
    item: str
    channel: str = Field(description="read and post in it with the channel routes")


class NewMove(BaseModel):
    to: str = Field(description="a state of its kind (In review), or a category (review)")
    reason: str | None = Field(None, max_length=1000)
    outcome: str | None = Field(None, description="when closing: completed | not_planned | duplicate")
    duplicate_of: str | None = Field(None, max_length=100, description="closing as a duplicate: the original's ref "
                                                                      "(MB-12), linked in the same step. A duplicate "
                                                                      "names its original here or by a duplicates "
                                                                      "link it has")


class MoveOut(BaseModel):
    id: str = Field(examples=["move_88"])
    item: str
    from_state: str | None = None
    to_state: str
    from_category: str | None = None
    to_category: str
    by: str | None = Field(None, description="who moved it (handle); none: an automation")
    reason: str | None = None
    evidence: dict | None = Field(None, description="what moved it (a merged PR, an approved version…)")
    at: str
    undone_at: str | None = None
    undo_of: str | None = None
    from_ref: str | None = Field(None, description="a move to another project (MB-625): its ref before (MB-12); its "
                                                   "state didn't change")
    to_ref: str | None = Field(None, description="and its ref there (GTM-7)")


class RankChange(BaseModel):
    before: str | None = Field(None, description="put it just before this item (id or ref)")
    after: str | None = Field(None, description="or just after this one")


class SprintOut(BaseModel):
    id: str
    team: str
    name: str
    start: str
    finish: str


class NewSprint(BaseModel):
    team: str = Field(min_length=1, max_length=64)
    name: str = Field(min_length=1, max_length=100)
    start: str = Field(pattern=r"^\d{4}-\d{2}-\d{2}$")
    finish: str = Field(pattern=r"^\d{4}-\d{2}-\d{2}$")


class MilestoneOut(BaseModel):
    id: str
    project: str
    slug: str
    title: str
    target: str | None = None
    deadline: str | None = None
    why: str | None = None
    body: str | None = None


class NewMilestone(BaseModel):
    project: str = Field(description="its key (MB) or id")
    slug: str = Field(min_length=1, max_length=64, pattern=r"^[a-z0-9][a-z0-9-]*$")
    title: str = Field(min_length=1, max_length=200)
    target: str | None = Field(None, pattern=r"^\d{4}-\d{2}-\d{2}$")
    deadline: str | None = Field(None, pattern=r"^\d{4}-\d{2}-\d{2}$")
    why: str | None = Field(None, max_length=2000)
    body: str | None = Field(None, max_length=100_000)



class WorkflowOut(BaseModel):
    """One of the workspace's workflows (docs/dev/workflows.md)."""
    name: str = Field(examples=["canary"], description="its id in routes")
    title: str = Field(description="its file's `name`")
    on: bool = Field(description="switched on by a person, and running as them; off: a draft or switched off")
    trigger: str | None = Field(None, description="webhook | canary | schedule | event")
    revision: int = Field(description="its newest revision, which may be an agent's draft")
    live_revision: int | None = Field(None, description="the revision that runs (a person saved it on); none when off")
    updated_at: str
    last_run: str | None = Field(None, description="its last run's state: queued | running | waiting | done | failed")
    last_run_at: str | None = None


class WorkflowFileOut(BaseModel):
    name: str
    revision: int = Field(description="send it back as If-Match with your edit")
    text: str = Field(description="the workflow's file as last saved, TOML (docs/dev/workflows.md)")
    on: bool
    live_revision: int | None = Field(None, description="the revision that runs; when it isn't `revision`, this text "
                                                        "is a draft an agent saved")
    saved_by: str | None = Field(None, description="who saved this revision (a handle)")
    has_secret: bool = Field(False, description="it has a webhook secret: a new one replaces it, and the old address "
                                                "stops working")


class WorkflowFileIn(BaseModel):
    text: str = Field(max_length=65_536, description="the whole file, TOML")


class WorkflowSaved(BaseModel):
    name: str
    revision: int = Field(description="its revision now (with dry_run: what it would be)")
    on: bool = Field(description="whether it's on now")
    draft: bool = Field(description="an agent saved it: it switches nothing, and runs only once a person saves it")
    live_revision: int | None = Field(None, description="the revision that runs now")
    saved: bool = Field(description="false for a dry run")


class WorkflowTestIn(BaseModel):
    event: dict | None = Field(None, description="the event to try (default: the last its trigger saw, else a sample)")
    text: str | None = Field(None, max_length=65_536, description="an unsaved file to try instead of the saved one")


class WorkflowAskOnIn(BaseModel):
    person: str = Field(examples=["james"], description="the person to ask to switch it on (a member's handle)")


class WorkflowSenderKeyIn(BaseModel):
    key: str | None = Field(None, min_length=8, max_length=512,
                            description="the sender's own signing key (Stripe's whsec_…); none takes it away")


class WorkflowSecret(BaseModel):
    secret: str = Field(description="shown this once: give it to the sender (its webhook's secret), or keep only url")
    url: str = Field(description="where deliveries go: the secret is in it")


class WorkflowEventOut(BaseModel):
    at: str
    matched: bool = Field(description="its trigger's `where` held")
    run: int | None = Field(None, description="the run it started (none: off, didn't match, or over the limit)")
    event: dict


class WorkflowRunOut(BaseModel):
    id: int
    state: str = Field(description="queued | running | waiting | done | failed")
    step: int = Field(description="the next step's place, from 0")
    revision: int = Field(description="the file's revision it runs")
    started_at: str
    updated_at: str
    error: str | None = None
    skipped: int = Field(0, description="firings over the limit while it was the newest run")
    waiting: dict | None = Field(None, description="what it waits on: an ask's post, a reply, a time")
    log: list[dict] = Field(description="each step as it ran: id, kind, at, and what it did, or why not")
    event: dict


class ProjectFileOut(BaseModel):
    project: str = Field(examples=["MB"], description="its key")
    revision: int = Field(description="send it back as If-Match with your edit")
    text: str = Field(description="the project's file, TOML (docs/dev/projects.md section 2)")


class ProjectFileIn(BaseModel):
    text: str = Field(max_length=1_000_000, description="the whole file, TOML")


class ProjectFileApplied(BaseModel):
    project: str
    revision: int = Field(description="the file's revision now")
    text: str = Field(description="the file as applied: new items' refs and states filled in, comments kept")
    operations: list[dict] = Field(description="what changed: create, update, move, drop, milestone.*")
    created: dict[str, str | None] = Field(description="new items' refs, by slug")


class HealthPartOut(BaseModel):
    """One part a node runs (node_health.py): the node, a harness, an extension, an MCP server, or an
    extension's own (under its `parent`)."""
    id: str = Field(examples=["mcp/linear", "harness/claude", "extension/swap/work"])
    kind: str = Field(examples=["mcp"])
    parent: str | None = None
    name: str | None = None
    version: str | None = None
    latest: str | None = None
    state: str | None = Field(None, description="ok | failing | stopped | unknown")
    needs: list[str] = Field([], description="any of update, auth, restart")
    why: str | None = Field(None, description="in a line")
    for_: str | None = Field(None, alias="for", description="whose sign-in it is (handle)")
    want: str | None = Field(None, examples=["==0.3.0"], description="an extension: the versions its node keeps "
                                                                       "it to (`pointman add rota==0.3.0`); "
                                                                       "`latest` is the newest of those")
    pending: str | None = Field(None, examples=["0.4.0"], description="an agent profile's newer version (within "
                                                                       "`want`) that waits for an owner's OK "
                                                                       "(upgrades.py); `latest` is approved")

    model_config = {"populate_by_name": True}


class NodeHealthOut(BaseModel):
    machine: str
    reported_at: str
    stale: bool = Field(description="not heard from in over 3 hours")
    parts: list[HealthPartOut]
    summary: str = Field(examples=["studio: outdated: claude 2.1.2 → 2.1.4 · needs sign-in: linear (@james)"])


class NodeHealthReport(BaseModel):
    machine: str
    parts: list[dict]


class HealthFixItem(BaseModel):
    machine: str
    part: str
    action: str = Field(description="update | auth | restart")
    force: bool = Field(False, description="restart even with an agent's run going")


class HealthFix(BaseModel):
    items: list[HealthFixItem] = Field(min_length=1, max_length=100)


class HealthCheck(BaseModel):
    machine: str | None = Field(None, description="the one to check; default every node")


class HealthJobOut(BaseModel):
    job: str = Field(examples=["job_812"])
    machine: str
    part: str | None
    action: str

class NewPane(BaseModel):
    """Open an extension's pane (docs/dev/panes.md): what it is, and what the person is looking at."""
    extension: str = Field(pattern=r"^[a-z0-9][a-z0-9_-]{0,63}$", examples=["linear"])
    open: str = Field(pattern=r"^[a-z0-9][a-z0-9_-]{0,63}$", examples=["board"],
                      description="which of the extension's [[panes]]")
    target: dict = Field(default_factory=dict, examples=[{"project": "ALA"}],
                         description="what to show, as the extension takes it (at most 4 KiB)")
    machine: str | None = Field(None, max_length=64, description="default: a machine whose node runs the extension; "
                                                                 "a video or call pane names its own")
    context: dict | None = Field(None, description="what the person is looking at, ids only: thread, item, agent, "
                                                   "post, file")
    sealed_key: str | None = Field(None, max_length=200,
                                   description="a video or call pane's only (docs/dev/video.md, call.md): a fresh "
                                               "random 32-byte key, sealed to the machine's key as a terminal's is, "
                                               "with kind video or call")
    open_id: str | None = Field(None, pattern=r"^[A-Za-z0-9_-]{16,64}$",
                                description="a video or call pane's: a random id the app picks, in its signature")
    signed: Signed | None = Field(None, description='a video or call pane\'s, required: op "pane.open", extension, open, '
                                                    "target (the object as sent), open_id and sealed_key_sha256 (of "
                                                    "its 92 bytes, lowercase hex)")


class PaneSnapshot(BaseModel):
    """What a blocks or board pane last showed, kept by core: drawn at once while the node sends the live
    content, and shown, greyed, while its node is away."""
    format: str
    title: str | None = None
    as_of: str
    blocks: list[dict] | None = None
    board: dict | None = None


class PaneOut(BaseModel):
    """A pane: its frames go on the stream as `pane` and `pane_ctl` with this id (docs/dev/panes.md).
    `away`: no node runs its extension now, so there's no id, only what it last showed."""
    id: str | None = Field(None, examples=["pane_12"])
    extension: str
    open: str
    machine: str | None = None
    state: Literal["opening", "open", "away", "closed"]
    format: str | None = Field(None, description="blocks | board | page | video | call, once the node has said (a "
                                                 "video or call pane's from its open)")
    title: str | None = None
    opened_by: str | None = Field(None, description="the agent that opened it for you (its handle)")
    opened_at: str | None = None
    closed_at: str | None = None
    close_reason: str | None = None
    snapshot: PaneSnapshot | None = None
    group: list[PaneOut] | None = Field(None, description='a pane that opens on every node (machines = "all", '
                                                         "EXT-65), opened with no machine named: every machine's pane, "
                                                         "this one first (those opening by name, then the away ones, "
                                                         "each with its snapshot). Null for one pane")




class LayoutIn(BaseModel):
    version: int = Field(ge=0, description="the version you read (0 when there was none): a newer one is a 409")
    windows: list[dict] = Field(description="windows, each `{tabs: [{title, root}], tab}` (`tab`: the one in front); "
                                            "a root is splits (`split`: h | v, `ratio`, `children`) and panes "
                                            "(`pane`: how to open it, never its id). A pane's address is w1:t2:p3")


class PaneDevice(BaseModel):
    """One of a person's devices, as its panes go (James, thread 7235): its own layout, or the one it shares
    with their other devices that share."""
    id: str = Field(examples=["dev_3"])
    name: str
    shares: bool = Field(description="uses the layout shared by the person's devices that share; off by default")


class DeviceSettings(BaseModel):
    share_panes: bool = Field(description="on: this device moves onto the shared layout (its own becomes it when "
                                          "there's none yet); off: it gets a copy of the shared one as its own")


class LayoutOut(BaseModel):
    """A device's layout in a workspace: its own, or the one its person's devices that share use
    (docs/dev/panes.md, thread 7235)."""
    version: int = Field(description="0: none saved yet")
    windows: list[dict] | None = None
    updated_at: str | None = None
    updated_by: str | None = Field(None, description="who saved it last (a handle: you, or an agent of yours)")
    device: PaneDevice | None = Field(None, description="the device whose layout this is, the caller's; null for a "
                                                        "token with no device (the CLI, a node), which reads the "
                                                        "shared one")


class ConfigGroupOut(BaseModel):
    """One of the person's own groups of devices, app.toml's [groups]: its file is app.<name>.toml."""
    name: str = Field(examples=["work"])
    devices: list[str] = Field(examples=[["macbook-pro-3", "nixos"]], description="device names, as in pane addresses")


class ConfigLayerOut(BaseModel):
    """One layer as core keeps it, one file: app.toml (`on` null), app.<group>.toml or app.<device>.toml."""
    on: str | None = Field(None, examples=["mobile"], description="null: every device (app.toml); else a group or device")
    values: dict[str, Any]


class ConfigDeviceOut(BaseModel):
    name: str = Field(examples=["iphone"], description="as in pane addresses")
    kind: str = Field(examples=["mobile"], description="mobile or desktop: the built-in group it reads")


class ConfigOut(BaseModel):
    """A person's settings (MB-364) as one device ends up with them (docs/dev/config.md, "Per device and per
    group"): app.toml, then the device's built-in group, the groups that hold it, then its own file; a later
    one wins, key by key."""
    model_config = ConfigDict(populate_by_name=True)
    version: int = Field(description="0: none set yet")
    device: str | None = Field(None, description="the asking app's device; null for a token with none (the CLI's, a node's): app.toml's view")
    values: dict[str, Any] = Field(description="the keys set in this device's layers; a key not here is at its default, which the clients know")
    from_: dict[str, str] = Field(default_factory=dict, alias="from",
                                  description="each key's file: app.toml, app.mobile.toml, app.work.toml, app.iphone.toml")
    groups: list[ConfigGroupOut] = Field(default_factory=list, description="app.toml's [groups], in order: a later one wins")
    set: list[str] = Field(default_factory=list, description="the keys in `values`")
    updated_at: str | None = None
    updated_by: str | None = Field(None, description="who changed them last (a handle)")
    layers: list[ConfigLayerOut] | None = Field(None, description="with ?layers=1: every layer as kept, for the node's files")
    devices: list[ConfigDeviceOut] | None = Field(None, description="with ?layers=1: the person's devices and their kinds")


class ConfigIn(BaseModel):
    version: int = Field(description="the version you read (0 for none yet): 409 with `current` if it moved on")
    values: dict[str, Any] = Field(description="only these keys change, on the layer `on`; null takes one off it. "
                                               "`groups` (app.toml's [groups], a list of {name, devices}) with no `on`")
    on: str | None = Field(None, examples=["mobile"],
                           description="the layer: null (every device, app.toml), mobile, desktop, one of your groups, or one of your devices")


class ThemeOut(BaseModel):
    """One of a person's own theme files (MB-382, docs/dev/themes.md)."""
    id: str = Field(examples=["my-outrun"], description="its file's name, and [theme] id in it")
    toml: str = Field(description="the file, as written: checked against themes/schema.toml")
    updated_at: str


class ThemesOut(BaseModel):
    """A person's own themes (MB-382): the same on every device of theirs, and in ~/.config/pointman/themes/
    on the machines they approved. The built-in ones aren't here: the apps bundle themes/."""
    person: str = Field(description="whose they are (a handle): a node keeps each person's apart")
    version: int = Field(description="0: none yet. One version for all of them: any change moves it on")
    themes: list[ThemeOut] = Field(description="by id")
    updated_at: str | None = None
    updated_by: str | None = Field(None, description="who changed them last (a handle)")


class ThemeIn(BaseModel):
    version: int = Field(description="the version you read (0 for none yet): 409 with `current` if it moved on")
    toml: str = Field(max_length=64 * 1024, description="the whole file, at most 64 KB. 400 names each problem "
                                                         "(`problems`: path, line, message)")


class ThemeDeleteIn(BaseModel):
    version: int = Field(description="the version you read: 409 with `current` if it moved on")


class ThemesVersion(BaseModel):
    version: int


class ConnectedProject(BaseModel):
    """A project a Project pane can show (MB-376): core's own, or one an extension serves."""
    key: str = Field(examples=["MB", "ALA"])
    name: str
    source: Any = Field(description='"native", or {extension, open, target}: the extension\'s pane that shows its board')
    archived_at: str | None = Field(None, description="when it was archived (null: live; MB-537)")


class ConnectProject(BaseModel):
    key: str = Field(description="2-10 capitals and digits; a new native project, or the key an extension's project goes by")
    name: str | None = None
    source: Any = Field("native", description='"native", or {extension, open, target} from a board pane\'s `targets`')


class TodoOut(BaseModel):
    """One of your todos (docs/dev/today.md): open until it's ticked."""
    id: str = Field(examples=["todo_12"])
    text: str
    link: str | None = Field(None, description="what it's about: a messageboard:// link (a thread, post or task) or "
                                               "an https:// one")
    position: float = Field(description="its place in your list, lowest first")
    created_at: str
    done_at: str | None = Field(None, description="when it was ticked; null while it's open")


class TodoDayOut(BaseModel):
    """Your todos on a day: today, every open one (whenever it was made) and those done today; a past day, those
    open at its end and those done in it. Each in your order."""
    day: str = Field(examples=["2026-10-12"])
    open: list[TodoOut]
    done: list[TodoOut]


class TodoDayCount(BaseModel):
    """A day in your todos' history: how many were done that day, and how many were open at its end."""
    day: str = Field(examples=["2026-10-11"])
    done: int
    open: int


class NewTodo(BaseModel):
    text: str = Field(min_length=1, max_length=500, description="one line")
    link: str | None = Field(None, max_length=2000, description="messageboard://… or https://…")
    after: str | None = Field(None, description="put it after this todo of yours (else after the last)")


class TodoChanges(BaseModel):
    """Only what's given changes."""
    text: str | None = Field(None, min_length=1, max_length=500)
    link: str | None = Field(None, max_length=2000, description="null clears it")
    done: bool | None = Field(None, description="true ticks it, false unticks it")
    before: str | None = Field(None, description="move it before this todo of yours")
    after: str | None = Field(None, description="move it after this todo of yours")


class TodayPane(BaseModel):
    """An extension's section: the blocks pane the app opens for it (POST …/panes), drawn short in Today."""
    extension: str = Field(examples=["github"])
    pane: str = Field(examples=["reviews"], description="one of its [[panes]]")
    target: dict[str, Any] = Field(default_factory=dict, description="what that pane is opened on")


class TodaySection(BaseModel):
    """One of Today's sections (docs/dev/today.md): core's come with their `blocks` (blocks v2, docs/dev/panes.md,
    with today.md's additions); an extension's with `pane`."""
    id: str = Field(examples=["todos", "ext:github/reviews"], description="rings | needs_you | todos | done | "
                                                                           "pinned, or ext:<extension>/<id>")
    title: str | None = Field(None, description="its headline (none for the rings)")
    blocks: list[dict[str, Any]] | None = None
    pane: TodayPane | None = None


class TodayAvailable(BaseModel):
    """A section you could put in Today."""
    id: str
    title: str | None = None
    from_: str = Field(alias="from", description="core, or the extension it comes from")

    model_config = {"populate_by_name": True}


class TodayOut(BaseModel):
    """Today as sections, in your order (app.today.sections)."""
    day: str = Field(examples=["2026-10-12"], description="today where you are (`tz`)")
    version: int = Field(description="moves with any change to what Today shows: the newest today.updated you "
                                     "can see, read before the sections were")
    sections: list[TodaySection]
    available: list[TodayAvailable] | None = Field(None, description="with available=1: every section you could "
                                                                     "add, core's and your machines' extensions'")


class TodayInputEvent(BaseModel):
    """What you did on a section's block, as panes.md's inputs: check, uncheck, delete {item}; add {text, after?};
    edit {item, text}; move {item, before? | after?}; swipe {item, action}."""
    kind: Literal["check", "uncheck", "add", "edit", "move", "delete", "swipe"]
    item: str | None = Field(None, description="the row's id (todo_12, post_812)")
    text: str | None = Field(None, max_length=500)
    before: str | None = None
    after: str | None = None
    action: str | None = Field(None, description="swipe: the swipe's id (done)")


class TodayInput(BaseModel):
    section: str = Field(examples=["todos"])
    block: str = Field(examples=["todos"], description="the block's id in the section")
    input: TodayInputEvent


class TodayUpdated(BaseModel):
    """Which of Today's sections changed: read just those again (GET …/today?sections=)."""
    sections: list[str] = Field(examples=[["rings", "needs_you"]])
    version: int = Field(description="Today's version now (this event's own number)")


class GroupOut(BaseModel):
    """One of your groups (docs/dev/flatter-board.md "Groups"): a name and an order of channels, seen by nobody else."""
    id: str = Field(examples=["grp_3"])
    name: str
    channels: list[str] = Field([], description="its channels, in order")
    folded: bool = False


class NewGroup(BaseModel):
    name: str = Field(min_length=1, max_length=80)


class GroupChanges(BaseModel):
    """A group's name, folded, or place: `after` another of your groups, or "" for first. Only what's given changes."""
    name: str | None = Field(None, min_length=1, max_length=80)
    folded: bool | None = None
    after: str | None = Field(None, description="grp_N, or \"\" for first")


class ChannelMemberOut(BaseModel):
    """Someone in a channel, and since when."""
    member: AuthorOut
    joined_at: str


class ChannelMove(BaseModel):
    """Where a channel goes among your groups: in `group` after the channel `after` (or first), or in none."""
    group: str | None = Field(None, description="grp_N; none: take it out of your groups")
    after: str | None = Field(None, description="ch_N; none: first in the group")


PostPinOut.model_rebuild()
EventOut.model_rebuild()
EventPage.model_rebuild()
SearchOut.model_rebuild()
RankedHit.model_rebuild()
AttachedFileOut.model_rebuild()
ChannelOut.model_rebuild()
NodeOut.model_rebuild()
MemberOut.model_rebuild()


# ---------------------------------------------------------------- questions and terminals (terminals.py)


class NewQuestion(BaseModel):
    """A node: what a resident agent's pane is blocked on."""
    handle: str = Field(min_length=1, max_length=64)
    pane: str = Field(min_length=1, max_length=128, description="the session's pane id: session.answer names it again")
    kind: Literal["permission", "question"]
    text: str = Field(min_length=1, max_length=8000)
    options: list[QuestionOption] = Field(min_length=1, max_length=12)
    machine: str | None = Field(None, max_length=64, description="default: the machine the node's token speaks for")


class QuestionMade(BaseModel):
    id: str = Field(examples=["q_12"])
    post: str = Field(examples=["post_3850"], description="the card")
    state: str


class QuestionPatch(BaseModel):
    state: Literal["gone"] = Field(description="the pane isn't blocked any more")


class Signed(BaseModel):
    """A request signed by one of your devices (docs/dev/terminals-signing.md): core checks it and passes
    it to the node unchanged, and the node checks it against the devices pinned there."""
    device: str = Field(max_length=19, examples=["1A2B-3C4D-5E6F-7A8B"], description="the device's fingerprint")
    payload: str = Field(max_length=4096, description="JSON, sorted keys and no spaces: what's asked, with ws, "
                                                      "ts (unix seconds) and nonce (32 hex), and machine for what "
                                                      "one machine does")
    signature: str = Field(max_length=200, description='ECDSA P-256 over SHA-256 of "pointman-sig-v1\\n" + payload, '
                                                       "base64 of the raw r‖s (64 bytes)")


class ApprovalSigned(BaseModel):
    """An approval, signed by one of your devices that's in: its payload `{op: "approval", id, request_sha256, ws,
    machine, ts, nonce}`."""
    signed: Signed


class DeviceSigned(BaseModel):
    signed: Signed = Field(description='op "device.join", with ws, device (the fingerprint of the device to let '
                                       'in), key (its key) and name; or "device.leave", with ws and device. No '
                                       "machine: it holds on every machine. Signed by one of your devices that's in")


class SecretReveal(BaseModel):
    """Show a vault item's value in the app that asks (thread 7431 [13773]): a machine that holds its seal opens
    it and seals it again to `to`, a key only this app has. Core never sees the value."""
    signed: Signed = Field(description='op "secret.reveal", with ws, name (the item\'s) and to (base64 of the app\'s '
                                       "32-byte X25519 key to seal it to); machine left out or null, since core "
                                       "picks it. Signed by one of your devices that's in")


class SecretRevealed(BaseModel):
    sealed: str = Field(description="the value sealed to `to` by the node, as it sent it: only the app opens it")
    machine: str = Field(description="the machine whose node opened it")


class QuestionAnswer(BaseModel):
    key: str = Field(min_length=1, max_length=16, description="one of the question's options")
    signed: Signed | None = Field(None, description='op "session.answer", question, pane and key')


class NewPermission(BaseModel):
    """A permission rule for a machine's ~/.claude/settings.json: a card in the channel for its owners."""
    rule: str = Field(min_length=1, max_length=1000, examples=["Bash(gh pr merge:*)"],
                      description="a Claude Code permission rule; an autoMode list's in words")
    list: Literal["permissions.allow", "permissions.ask", "permissions.deny", "autoMode.allow",
                  "autoMode.environment"] = Field(description="which list in the settings file, by its full name")
    why: str = Field(min_length=1, max_length=2000, description="what it's for, in a line")
    channel: int | str = Field(description="the channel the card goes in: its number, or ch_…")
    machine: str | None = Field(None, max_length=64, description="whose settings: default, where the agent asking "
                                                                 "runs (a person names one)")


class PermissionApproval(BaseModel):
    signed: Signed = Field(description='op "permission.add", request, rule, list, machine and file, as on the card')


class PermissionLists(BaseModel):
    """The rules in a machine's ~/.claude/settings.json, as its node read them just now: only these five
    lists, never anything else in the file."""
    machine: str
    file: str = Field(examples=["~/.claude/settings.json"])
    lists: dict[str, list[str]] = Field(description="permissions.allow, permissions.ask, permissions.deny, "
                                                    "autoMode.allow and autoMode.environment: always all five")


class NewTerminal(BaseModel):
    """Open a terminal on a machine: an agent's session (read-only until `keys on`) or a shell."""
    machine: str = Field(min_length=1, max_length=64)
    kind: Literal["session", "shell"]
    handle: str | None = Field(None, max_length=64, description="session: the agent (its one session)")
    folder: str | None = Field(None, max_length=1024, description="shell: where it starts; default home")
    command: str | None = Field(None, max_length=terminals.COMMAND_MAX, examples=["nvim ."],
                                description="shell: the one line it runs, as an interactive shell would, instead "
                                            "of a prompt (EXT-16). At most 1024 characters, no control "
                                            "characters; only in a signed open, and signed")
    cols: int = Field(ge=1, le=1000)
    rows: int = Field(ge=1, le=500)       # as the node opens it (terminals.rs) and takes a resize
    sealed_key: str = Field(max_length=200, description="a fresh random 32-byte key, sealed to the machine's key "
                                                        "(docs/dev/terminals.md)")
    open_id: str | None = Field(None, pattern=r"^[A-Za-z0-9_-]{16,64}$",
                                description="a random id the app picks, in its signature: the node binds the "
                                            "terminal to it")
    signed: Signed | None = Field(None, description='op "terminal.open", kind, handle, folder, open_id and '
                                                    "sealed_key_sha256 (of its 92 bytes, lowercase hex); and "
                                                    "command, when there's one")
    driver: str | None = Field(None, pattern=r"^[a-z0-9][a-z0-9_-]{0,63}$",
                               description="shell: the agent (its handle, no @) let type in it, as the layout pane "
                                           "an agent opened says (docs/dev/agent-terminals.md); signed with "
                                           "driver_until")
    driver_until: int | None = Field(None, description="until when the driver may type: unix seconds, at most "
                                                       "8 h ahead")
    driver_mode: Literal["read", "type"] = Field("type", description="what the driver may do: read it, or type "
                                                                     "and read")
    pane_ref: str | None = Field(None, pattern=r"^[A-Za-z0-9_-]{8,64}$",
                                 description="the layout pane's `ref` this opens, for routing an agent's typing; "
                                             "not signed")

    @field_validator("command")
    @classmethod
    def one_line(cls, command, info):
        if command is not None:
            if info.data.get("kind") != "shell":
                raise ValueError("only a shell runs one")
            if why := terminals.command_problem(command):
                raise ValueError(why)
        return command


class TerminalDevice(BaseModel):
    """The device whose app opened a terminal: the only one holding its key."""
    id: str | None = Field(None, examples=["dev_3"], description="its device key's id; null for an app that "
                                                                  "registered none")
    name: str = Field(examples=["James's iPhone"])
    current: bool = Field(False, description="the app making this request: the one that can reattach it")


class TerminalOut(BaseModel):
    """A terminal: its frames go on the stream as `term` and `term_ctl` with this id (docs/dev/terminals.md)."""
    id: str = Field(examples=["term_7"])
    machine: str
    kind: str = Field(description="session | shell")
    handle: str | None = None
    folder: str | None = None
    command: str | None = Field(None, description="shell: the line it runs, when it was opened with one")
    opened_at: str
    device: TerminalDevice | None = Field(None, description="the device that opened it; null once its app is gone")


class NewDevice(BaseModel):
    name: str = Field(min_length=1, max_length=64, examples=["James's iPhone"])
    key: str = Field(max_length=200, description="the P-256 public key, base64 of its 65-byte X9.63 form (04‖X‖Y)")
    kind: Literal["mobile", "desktop"] | None = Field(
        None, description="mobile (iOS, iPadOS) or desktop (the Mac): the built-in group its settings read. A new "
                          "device says it; one registering again without it keeps its own")


class NewMachineKey(BaseModel):
    """A machine's own key, from its node (POST /v1/node/devices; not in the apps' spec)."""
    name: str = Field(min_length=1, max_length=64, description="the machine this node's token speaks for")
    key: str = Field(max_length=200, description="the P-256 public key, base64 of its 65-byte X9.63 form (04‖X‖Y)")


class DeviceOut(BaseModel):
    """An app's own key, made in its Secure Enclave: every machine trusts it once it's in, pinned on a machine
    (`pointman init`) or let in by one of your devices that's in (docs/dev/terminals-signing.md)."""
    id: str = Field(examples=["dev_3"])
    name: str
    key: str
    fingerprint: str = Field(examples=["1A2B-3C4D-5E6F-7A8B"], description="the first 16 hex of SHA-256 over its "
                                                                          "65 bytes")
    created_at: str
    current: bool = Field(False, description="registered by the app making this request")
    shares: bool = Field(False, description="shares its panes with the person's other devices that share (PUT "
                                            "/v1/me/devices/{id})")
    state: Literal["root", "joined", "waiting"] = Field(
        "waiting", description="root: pinned on a machine; joined: let in by one of your devices that's in; "
                               "waiting: neither yet (Let in signs device.join for it)")
    approved_by: str | None = Field(None, examples=["1A2B-3C4D-5E6F-7A8B"],
                                    description="joined: the fingerprint of the device that let it in")
    roots_on: list[str] = Field(default_factory=list, examples=[["studio"]],
                                description="the machines that pinned it, as their heartbeats say")
    kind: Literal["mobile", "desktop", "machine"] = Field(
        description="mobile (iOS, iPadOS) or desktop (the Mac), an app's; or machine, a machine's own key that its "
                    "node registered (`sudo pointman machine key`), let in and removed as any device is")
    app: str | None = Field(None, examples=["app_12"],
                            description="the app sign-in it registered from (GET /v1/apps), so Remove can sign it out "
                                        "too (DELETE /v1/apps/{app}); two devices can share one. None for a machine, "
                                        "and once that sign-in is gone")



class EngagementOpen(BaseModel):
    subject: str = Field(description="what's opened: a channel's id (ch_…) or a task's (item_…, or its ref, MB-14)")
    source: Literal["mention", "search", "list", "push", "link", "other"] = Field(
        description="how they got there: a mention (Needs you, the inbox), a search result, a list (a channel, the "
                    "board, a project), a push notification, a link in a post, or anything else")
    query: str | None = Field(None, max_length=500, description="the search, when source is search")


class EngagementOpened(BaseModel):
    id: str = Field(description="this visit's id (eng_…), for close")


class EngagementClose(BaseModel):
    dwell: float = Field(ge=0, le=2**53, description="seconds it was on screen, not counting time in the background")
    read_to_end: bool = Field(False, description="they saw its last post (a thread) or the end of it (a task)")


# ---------------------------------------------------------------- agents' memory (memory.py, thread 7286)


MemoryKind = Literal["fact", "decision", "preference", "todo", "note"]


class MemoryRefOut(BaseModel):
    """A post a memory came from, with its channel."""
    post: str = Field(examples=["post_7402"])
    channel: str
    channel_name: str | None = Field(None, description="the channel's name (none for a DM)")


class MemoryOut(BaseModel):
    """Something a member keeps in its own memory: only it sees it."""
    id: str = Field(examples=["memo_12"])
    kind: MemoryKind
    text: str
    refs: list[MemoryRefOut] = []
    created_at: str
    updated_at: str


class NewMemory(BaseModel):
    text: str = Field(min_length=1, max_length=4000, description="one statement that stands alone")
    kind: MemoryKind = "note"
    refs: list[str] = Field([], max_length=20, description="the posts it comes from (post ids)")


class MemoryChanges(BaseModel):
    text: str | None = Field(None, min_length=1, max_length=4000)
    kind: MemoryKind | None = None
    refs: list[str] | None = Field(None, max_length=20)


class CitingMemoryOut(BaseModel):
    """A memory of yours that cites a post recall found: the post comes back in its place, with its words."""
    id: str = Field(examples=["memo_12"])
    kind: MemoryKind
    text: str


class NearPostOut(BaseModel):
    id: str
    author: str
    created_at: str
    text: str


class RecallHitOut(BaseModel):
    """One of recall's results: a memory of yours or a post you can see, with its fused score and its rank
    in each lane that found it (0 is first)."""
    type: Literal["memory", "post"]
    score: float
    lanes: dict[str, int]
    memory: MemoryOut | None = None
    post: str | None = Field(None, examples=["post_7405"])
    memories: list[CitingMemoryOut] = Field([], description="the memories of yours that cite this post")
    channel: str | None = None
    channel_name: str | None = Field(None, description="the channel's name (none for a DM)")
    in_thread: str | None = Field(None, description="the thread it's in, by its first post; none: the channel itself")
    author: str | None = None
    created_at: str | None = None
    text: str | None = None
    before: list[NearPostOut] = []
    after: list[NearPostOut] = []


class RecallNoteOut(BaseModel):
    """A note of the board's (MB-443) that recall leads with: about a channel, from posts you can all see."""
    id: str = Field(examples=["memo_31"])
    kind: Literal["decision", "cause", "fact", "status", "owner"]
    about: str | None = None
    text: str
    channel: str
    channel_name: str | None = Field(None, description="the channel's name (none for a DM)")
    posts: list[str]
    updated_at: str
    score: float


class RecallOut(BaseModel):
    notes: list[RecallNoteOut] = Field([], description="the board's notes to lead with, best first")
    hits: list[RecallHitOut]
    unanswered: list[str] = Field([], description="lanes the search service didn't answer: words alone")


class RelayIn(BaseModel):
    """An iroh endpoint registering for our relays: the app's own (`endpoint.id()`)."""
    endpoint_id: str = Field(min_length=64, max_length=64, pattern=r"^[0-9a-f]{64}$")


class RelayOut(BaseModel):
    url: str
    quic_port: int | None = Field(None, description="its QUIC address discovery's UDP port; none when it has none")


class RelaysOut(BaseModel):
    relays: list[RelayOut]

