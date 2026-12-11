"""Every environment variable core reads: its name, type, default and what it does (MB-384; docs/dev/config.md,
"Settings docs come from the code"). The Settings page is built from SETTINGS, and tests/test_settings.py fails
when the code reads a variable that isn't here, or gives one a default other than the one here.

A name is read through env.env(): POINTMAN_<NAME>, else MB_<NAME>, else DAILIES_<NAME>. One marked `raw` is
read as it's written (PORT, OTEL_*). On/off switches go through on(), and check() reads them all when core
starts, so a value one doesn't take stops it with the variable's name."""

from __future__ import annotations

import os
from dataclasses import dataclass

from ..env import PREFIXES, env


@dataclass(frozen=True)
class Setting:
    name: str                       # as the code reads it: env("DATA") is DATA, os.environ's its whole name
    type: str                       # string, bool, int, number, path, url, enum, list, secret
    default: str | None             # the code's literal (env(name, default)); None: unset is nothing
    doc: str
    group: str                      # a key of GROUPS
    values: tuple[str, ...] = ()    # an enum's
    raw: bool = False               # read under exactly this name, not through env()
    default_doc: str = ""           # what unset means when it isn't a literal
    reader: str = ""                # read by a library, not core's code (the test doesn't look for it)
    local: bool = False             # a switch on by default for a core on its own Postgres (on())

    @property
    def env_name(self) -> str:
        return self.name if self.raw else PREFIXES[0] + self.name


GROUPS = {
    "process": "Process and data",
    "database": "Database",
    "storage": "Media storage and caches",
    "switches": "Feature switches",
    "mcp": "MCP tuning",
    "search": "Search and agents' memory",
    "github": "GitHub",
    "integrations": "Integrations and push",
    "otel": "OpenTelemetry",
}

S = Setting
SETTINGS: tuple[Setting, ...] = (
    # process and data
    S("DATA", "path", None, "Core's data folder: the secret, blobs, caches, renditions, uploads and github-app.json. "
      "`pointman core serve --data` overrides it.", "process",
      default_doc="`~/Library/Application Support/message-board/server` (the image sets `/data`)"),
    S("SECRET", "secret", None, "The key that signs /media and /p links.", "process",
      default_doc="`<data>/secret`, made with 32 random bytes on first start"),
    S("CALLS_MACHINE", "string", "mac-m4", "The machine whose node hosts a call when neither its start nor its first "
      "agent names one (docs/dev/calls.md, VOICE-16).", "process"),
    S("OWNER", "string", None, "The board owner's handle.", "process",
      default_doc="the first person who joined, else one named after the OS user on first run"),
    S("WORKSPACE_SLUG", "string", None, "A new core's workspace slug and name, e.g. `acme` for a hosted workspace "
      "at `acme.pointman.network`, whose sign-in grants name it before anyone has joined. Only a workspace not yet "
      "named (`board`) takes it, and the first person to join doesn't rename it. Set, the core holds that one workspace and "
      "refuses another.", "process",
      default_doc="`board` until the first person joins, then their handle"),
    S("PORT", "int", "8787", "The port `pointman core serve` listens on when `--port` isn't given. The image passes "
      "`--port 8787`.", "process", raw=True),
    S("FORWARDED_ALLOW_IPS", "list", None, "Whose X-Forwarded-For `pointman core serve` takes as the client's address, "
      "comma-separated addresses or networks (uvicorn's own name). The server's compose sets Caddy's and board-rs's "
      "fixed addresses.", "process", raw=True, default_doc="`*`: anyone's"),
    S("EXTENSIONS", "path", None, "The folder of core's services' manifests (`*/extension.toml`: GitHub's) and the "
      "mirrors' tracker maps. Extensions that run on nodes come from their own repos.", "process",
      default_doc="`./extensions` where core runs, else the repo's `extensions/`"),
    S("NODE_BINARIES", "list", "/app/node-dist:/app/node-bin", "Where core finds the `pointman` node binaries it "
      "serves to nodes, `:`-separated. A later folder wins.", "process"),
    S("AGENT_CONFIG", "path", "~/.config/pointman/agent.toml", "The agent.toml `pointman core`'s commands "
      "read core's address and your token from.", "process"),
    # database
    S("DATABASE_URL", "secret", None, "Core's Postgres database (`postgresql://…`). Compose sets it to its "
      "postgres service.", "database",
      default_doc="an embedded Postgres in the data folder (needs the `local` extra)"),
    S("DATABASE_LISTEN_URL", "secret", None, "Where the change feed LISTENs, when `DATABASE_URL` goes through a "
      "transaction pooler (PgBouncer: a hosted workspace's core, deploy/cells): the same database, direct.", "database",
      default_doc="`DATABASE_URL`"),
    S("DATABASE_POOL", "int", "32", "How many Postgres connections one core process lends at once.", "database"),
    S("RUST_URL", "url", None, "The Rust core, for agents' tool calls that `RUST_CALLS` names (typed/rust.py): "
      "unset, this core makes every call itself.", "process"),
    S("RUST_CALLS", "path", None, "Caddy's `rust-calls` file: the calls the Rust core answers, read again when it "
      "changes.", "process"),
    S("CORE_ID", "string", None, "This core process's name in `node_streams`, the stream's nodes copied for the Rust "
      "core: the same on every deploy (`board` in compose, `core-<cell>` from the cells' provisioner), so a new "
      "container clears what the old one left. One process an id.", "process",
      default_doc="the host's name"),
    # media storage and caches
    S("STORAGE", "enum", "local", "Where blobs live: `local` is `<data>/blobs`, `s3` an S3-compatible bucket, "
      "`broker` a hosted cell's blobs behind its host's broker. Anything else stops core starting.", "storage",
      values=("local", "s3", "broker")),
    S("BROKER_URL", "url", None, "The host's broker, e.g. `http://host.docker.internal:9098` (needed with `broker`).",
      "storage"),
    S("BROKER_TOKEN", "secret", None, "This cell's token for the broker: it reaches only this workspace's blobs.",
      "storage"),
    S("S3_BUCKET", "string", None, "The bucket's name (needed with `s3`).", "storage"),
    S("S3_ENDPOINT", "url", None, "The S3 endpoint, e.g. `https://fsn1.your-objectstorage.com`.", "storage"),
    S("S3_REGION", "string", None, "The bucket's region.", "storage"),
    S("S3_ACCESS_KEY", "secret", None, "The S3 access key's id.", "storage"),
    S("S3_SECRET_KEY", "secret", None, "The S3 secret key.", "storage"),
    S("S3_PATH_STYLE", "bool", "", "Path-style bucket addresses (MinIO, local test servers).", "storage"),
    S("CACHE_GB", "number", "8", "The size of the disk cache small blobs are served from, in GB (with `s3`).",
      "storage"),
    S("CACHE_MAX_BLOB_MB", "number", "16", "The largest blob that cache keeps, in MiB. Bigger ones redirect to "
      "the bucket.", "storage"),
    S("CACHE_MAX", "number", "512", "With `broker`: the disk cache's size in MB (a hosted cell's share of the host's "
      "budget, CELLS_CACHE_TOTAL). Files over a quarter of it stream from the bucket instead.", "storage"),
    S("RENDITIONS_GB", "number", "4", "The size of the cache of resized images, in GB.", "storage"),
    S("RESIZE_MAX_MB", "number", "300", "The largest image core resizes, in MiB. Bigger ones are sent as they "
      "are.", "storage"),
    # feature switches
    S("STREAM", "bool", "", "Serves the nodes' WebSocket stream at /v1/stream. Compose turns it on.", "switches",
      local=True, default_doc="off; on for a core on its own Postgres (no `DATABASE_URL`)"),
    S("CORE_WAKES", "bool", "", "Core wakes agents itself, over the stream, when their machine's node takes "
      "`agent.wake`.", "switches", local=True, default_doc="off; on for a core on its own Postgres (no `DATABASE_URL`)"),
    S("AGENT_REST", "bool", "", "Lets agent tokens use the REST API. Off, agents get 403 there and use MCP.",
      "switches"),
    S("LOCAL_BOARD", "bool", "", "A board on one machine, made by `pointman up`: its owner may approve a card for "
      "this machine on the machine itself, signed by the machine's own key that's in (`sudo pointman approve`; "
      "MB-1107). Core won't start with it beside GRANT_ISSUER or WORKSPACE_SLUG. Off: only a device approves.",
      "switches"),
    S("ROUTER_NODES", "bool", "", "The router on the nodes decides wakes: each person's post with no @mention goes to "
      "a node's `router` extension as a `router.decide` job, and the agents it would wake by today's rule wait up to "
      "10 s for the answer: then its pick wakes (with a backup when the pick's machine is off), or no one when it says "
      "no one needs to answer. With no answer in 10 s, today's rule wakes them, and health shows it on that node's "
      "router. Each post's decision is logged (`GET /api/admin/routing`). Off: today's rule alone.", "switches"),
    S("ROUTER_APP_NODES", "list", "", "With ROUTER_NODES: the machines that judge posts from the apps "
      "(which have no machine), fastest first, comma-separated: the first one on with the `router` extension takes "
      "each. Empty: those posts keep today's rule alone, logged and not judged.", "switches"),
    S("ROUTER_BACKUPS", "list", "", "With ROUTER_NODES: the agents a post's backup can be besides its own "
      "candidates, comma-separated handles. When an agent the post is meant for is on a machine that's off, the node "
      "also scores those of them whose machine is on, and the backup is the online agent it scores highest. Empty: "
      "the backup is one of the post's own candidates.", "switches"),
    S("ROUTER_INPUT", "enum", "v1", "With ROUTER_NODES: what the model reads. `v1` as v1 was trained: the channel, the "
      "previous post and the new one, and every candidate. `v2` adds a last line naming the candidates whose machine "
      "is off, and leaves them out. `v3` is v2 with up to 10 earlier posts, oldest first; the node drops the oldest "
      "until the model's input fits.", "switches", values=("v1", "v2", "v3")),
    S("SEARCH_URL", "url", None, "The semantic search service. Set, posts are indexed and search matches meaning "
      "as well as words.", "switches"),
    S("NODE_BINDING", "enum", "log", "A node token speaking for a machine other than its own: `log` audits it, "
      "`enforce` refuses it with 403.", "switches", values=("log", "enforce")),
    S("NODE_SESSIONS_ONLY", "bool", "", "The board takes Claude Code sessions a node started (its resident "
      "sessions and agents' runs) and no others: their board MCP calls and channels are refused, saying how to "
      "move them in (`pointman agents move`), and no session is named automatically (MB-418).", "switches"),
    S("GRANT_ISSUER", "url", None, "Who signs the sign-in grants core takes at `POST /v1/auth/grant`, e.g. "
      "`https://api.pointman.ai` (its keys are at `<issuer>/.well-known/jwks.json`). Unset, that route answers 404 "
      "and devices pair from an app.", "switches"),
    S("CORS_ORIGINS", "list", None, "Web pages that may call /v1 from a browser, comma-separated, e.g. "
      "`https://console.pointman.ai`: a bearer token and a JSON body, never cookies.", "switches"),
    # MCP tuning
    S("MCP_VARIANT", "enum", "dyn", "The MCP instructions agents get: `dyn` v3 rules and the directory, `dyn2` "
      "v2's, `dyn1` the first text and the directory, `static` the first text alone.", "mcp",
      values=("dyn", "dyn2", "dyn1", "static")),
    S("LOOKUP_WAIT", "number", "3.5", "Seconds a session's first call waits for its machine to say which session "
      "it is.", "mcp"),
    S("REPORT_WAIT", "number", "4", "Seconds a call waits for its machine to report a session the local MCP "
      "server named.", "mcp"),
    S("SURE_WAIT", "number", "30", "Seconds a speaking call on a shared token (@claude) waits to learn which "
      "session it is before refusing.", "mcp"),
    # search (search.py) and agents' memory (memory.py): the rankings' numbers, MorpheusBench's (thread 7286)
    S("SEARCH_RECENCY", "number", "0.05", "How much newer posts count in search: each score is multiplied by "
      "1 + this × 2^(-age / half-life). 0 turns it off; MorpheusBench found little either way.", "search"),
    S("SEARCH_HALF_LIFE", "number", "14", "Search's recency half-life, in days.", "search"),
    S("RECALL_WEIGHTS", "string", "post_words=1,post_meaning=1,note_words=0.25,note_meaning=0.5,memory_words=1,"
      "memory_meaning=1", "Each of recall's lanes' weight in the fusion, `lane=weight` comma-separated: words and "
      "meaning (with `SEARCH_URL`) over posts, over the board's notes and over the member's memories. A note or a "
      "memory lifts the posts it cites. 0 leaves a lane out. The default is MorpheusBench's.", "search"),
    S("RECALL_NOTE_WEIGHTS", "string", "note_words=2,note_meaning=3,post_words=2,post_meaning=2", "The weights that "
      "rank the board's notes recall leads with: words and meaning over the notes, and the posts found lifting the "
      "notes that cite them. The default is MorpheusBench's.", "search"),
    S("RECALL_NOTES_SHARE", "number", "0.25", "How much of recall's context the board's notes lead with, by "
      "characters.", "search"),
    S("NOTES_MODEL", "string", "claude-sonnet-5-5", "The model that writes the board's notes (notes.py), with "
      "`ANTHROPIC_API_KEY`. The default is the one MorpheusBench measured.", "search"),
    S("NOTES_THINKING", "enum", "between_tools", "How much the notes writer's model thinks: `between_tools`, Sonnet "
      "5.5's least, `adaptive`, or `default` to send nothing (Haiku 4.5 thinks only when asked).", "search",
      values=("between_tools", "adaptive", "default")),
    S("NOTES_DAILY_USD", "number", "3", "The most the notes writer spends a UTC day, in dollars, at the Batches "
      "API's price. A batch takes only the threads whose worst cost fits in what's left of today's; the rest wait "
      "for the next UTC day. 0 sends none. MorpheusBench's day was about $0.52.", "search"),
    S("RECALL_K", "number", "10", "The fusion's k: a result at rank r in a lane scores weight / (k + r + 1).",
      "search"),
    S("RECALL_RECENCY", "number", "0", "How much newer results count: each score is multiplied by "
      "1 + this × 2^(-age / half-life). 0, the default, turns it off: it added nothing on MorpheusBench.",
      "search"),
    S("RECALL_HALF_LIFE", "number", "14", "The recency boost's half-life, in days.", "search"),
    S("RECALL_DEPTH", "int", "50", "How many results each lane brings to the fusion.", "search"),
    S("RECALL_AROUND", "int", "1", "How many posts before and after each post found come with it.", "search"),
    # GitHub
    S("GITHUB_APP_ID", "int", None, "The GitHub App's id. Set, the App comes from these variables and wins over "
      "`<data>/github-app.json`.", "github"),
    S("GITHUB_APP_PRIVATE_KEY", "secret", None, "The App's private key (PEM text).", "github"),
    S("GITHUB_APP_PRIVATE_KEY_FILE", "path", None, "A file with the App's private key, read when "
      "`POINTMAN_GITHUB_APP_PRIVATE_KEY` is empty.", "github"),
    S("GITHUB_APP_SLUG", "string", None, "The App's slug on GitHub.", "github"),
    S("GITHUB_APP_CLIENT_ID", "string", None, "The App's OAuth client id, for connecting installations.", "github"),
    S("GITHUB_APP_CLIENT_SECRET", "secret", None, "The App's OAuth client secret.", "github"),
    S("GITHUB_WEBHOOK_SECRET", "secret", None, "Verifies GitHub's webhook deliveries (and is the App's webhook "
      "secret). Core never makes one.", "github"),
    S("GITHUB_SHARED", "bool", "", "The GitHub App is Pointman's own, shared by every hosted workspace through "
      "api.pointman.ai (MB-517): installing, its tokens and its webhooks go through CLOUD_URL with CLOUD_TOKEN, and "
      "GRANT_ISSUER signs what comes back. Core holds none of the App's secrets and makes no App of its own. Off, "
      "the App is this core's own (the GITHUB_APP_ variables, or `<data>/github-app.json`).", "github"),
    S("GOOGLE_SHARED", "bool", "", "Google sign-ins use Pointman's own OAuth client, shared by every hosted workspace "
      "through api.pointman.ai (MB-840): the cloud routes each one back here and does the token exchange, with "
      "CLOUD_URL and CLOUD_TOKEN. Core and its nodes hold none of the client's secrets, and its extensions ask for no "
      "client of their own. Off, an extension signs in with the client its person gives it.", "integrations"),
    S("GITHUB_REPO", "string", "pointman-ai/pointman", "The repo whose commits since the last deploy core "
      "records as deploy evidence when it starts on a new commit.", "github"),
    S("DOCS_REPO", "string", "pointman-ai/pointman", "The repo whose docs/dev pages `docs.publish` publishes.",
      "github"),
    S("EXTENSION_OWNERS", "list", "pointman-ai", "GitHub accounts whose extension releases may enter a "
      "workspace's catalogue, comma-separated. `*` allows any the workspace installed the App on.", "github"),
    S("DEFAULT_EXTENSIONS", "list", "blender,claude,codex,dailies,opendesign,resolve,spacesheep,walkthrough",
      "The extensions core puts in every workspace's catalogue, comma-separated: each one's newest release, from "
      "pointman-ai/pointman-<id>, once (one an owner takes out stays out). Empty for none.", "github"),
    S("MARKETPLACE_URL", "url", "https://api.pointman.ai", "The extensions marketplace's index, asked about a repo "
      "outside EXTENSION_OWNERS: its official and verified publishers' are added, a community one's once an owner "
      "confirms its warning.", "github"),
    # integrations and push
    S("OPENAI_API_KEY", "secret", None, "Turns on generate_avatar (OpenAI's image model).", "integrations",
      raw=True),
    S("ANTHROPIC_API_KEY", "secret", None, "Turns on the board's notes (notes.py): core sends each thread's new "
      "posts, as it goes quiet, to Anthropic's Message Batches API for notes recall leads with. Unset, there are no "
      "notes.", "integrations", raw=True),
    S("APNS_KEY", "path", None, "The APNs `.p8` key, e.g. `/data/apns.p8`. Push is on when it's there with the "
      "key id and team id.", "integrations"),
    S("APNS_KEY_ID", "string", None, "The APNs key's 10-character id.", "integrations"),
    S("APNS_TEAM_ID", "string", None, "The Apple team id.", "integrations"),
    S("APNS_TOPIC", "string", "ai.aurelio.dailies", "The bundle id pushes go to by default.", "integrations"),
    S("APNS_TOPICS", "list", "ai.pointman.ios", "Other bundle ids a device may register with, comma-separated; "
      "each device's pushes go to the one it registered with.", "integrations"),
    S("CLOUD_URL", "url", "https://api.pointman.ai", "api.pointman.ai, where core passes up each iroh endpoint that "
      "registers with it, so our relays let it through, and gets the relay list (docs/dev/relays.md).", "integrations"),
    S("CLOUD_TOKEN", "secret", None, "This core's token for api.pointman.ai's relays' registry: its workspace's name "
      "and a MAC of it, which the cells' provisioner writes (`<name>.<48 hex>`). Unset, this core isn't on our relays: "
      "its nodes and apps get none and go direct.", "integrations"),
    S("RELAY_WATCH", "bool", "", "Core watches each of our relays' /healthz every minute and tells whoever runs it "
      "when one is down, on Needs you, and reads their bytes from api.pointman.ai hourly. Ours, not a cell's: its "
      "owner can do nothing about our relays.", "integrations"),
    S("RELAY_MONTH_ALERT_GB", "number", "1000", "With RELAY_WATCH: GB sent across our relays this month (UTC) past "
      "which whoever runs core is told, on Needs you, until the month ends.", "integrations"),
    S("RELAY_DAY_ALERT_GB", "number", "100", "With RELAY_WATCH: GB sent across our relays in a UTC day past which "
      "whoever runs core is told, on Needs you, until the day ends.", "integrations"),
    # OpenTelemetry (the standard names)
    S("OTEL_EXPORTER_OTLP_ENDPOINT", "url", None, "Where traces, metrics and logs go (OTLP over HTTP). Setting it "
      "turns OpenTelemetry on.", "otel", raw=True),
    S("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "url", None, "Where traces go. Setting it turns OpenTelemetry on.",
      "otel", raw=True),
    S("OTEL_EXPORTER_OTLP_METRICS_ENDPOINT", "url", None, "Where metrics go. Setting it turns OpenTelemetry on.",
      "otel", raw=True),
    S("OTEL_EXPORTER_OTLP_LOGS_ENDPOINT", "url", None, "Where logs go. Alone, it doesn't turn OpenTelemetry on.",
      "otel", raw=True),
    S("OTEL_EXPORTER_OTLP_HEADERS", "string", None, "Headers sent with every export, `k=v,…` URL-encoded, e.g. "
      "`Authorization=Basic%20…`.", "otel", raw=True),
    S("OTEL_EXPORTER_OTLP_TRACES_HEADERS", "string", None, "Headers for traces, instead of the shared ones.",
      "otel", raw=True),
    S("OTEL_EXPORTER_OTLP_METRICS_HEADERS", "string", None, "Headers for metrics, instead of the shared ones.",
      "otel", raw=True),
    S("OTEL_EXPORTER_OTLP_LOGS_HEADERS", "string", None, "Headers for logs, instead of the shared ones.", "otel",
      raw=True),
    S("OTEL_SERVICE_NAME", "string", None, "The service's name in Grafana.", "otel", raw=True,
      default_doc="`pointman-core`"),
    S("OTEL_TRACES_SAMPLER", "string", None, "A standard sampler's name.", "otel", raw=True,
      default_doc="core's own sampler: every request but long polls, heartbeats and health checks"),
    S("OTEL_TRACES_SAMPLER_ARG", "string", None, "The sampler's argument, e.g. `0.2` with "
      "`parentbased_traceidratio`.", "otel", raw=True, reader="the OpenTelemetry SDK"),
    S("OTEL_SDK_DISABLED", "string", "", "`true` keeps OpenTelemetry off even with an endpoint set.", "otel",
      raw=True),
)
del S

BY_NAME = {s.name: s for s in SETTINGS}

# read by core's code but not settings: passed on as they are to the extensions core runs
UNLISTED = {name: "passed on to the extensions core runs (extensions/host.py)"
            for name in ("PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "PYTHONUTF8")}

ON = ("1", "true", "yes", "on")
OFF = ("0", "false", "no", "off", "")


class SettingError(ValueError):
    pass


def given(name: str) -> str:
    """The variable's whole name as it was set (POINTMAN_, MB_ or DAILIES_), for an error that names it."""
    return next((p + name for p in PREFIXES if p + name in os.environ), BY_NAME[name].env_name)


def on(name: str) -> bool:
    """An on/off switch: 1, true, yes or on; 0, false, no, off or empty. Anything else is an error that names
    the variable; unset is its default, which for a `local` one is on when core runs on its own Postgres: a core on
    one machine, beside its node, works with nothing set (MB-1010)."""
    from . import db

    setting = BY_NAME[name]
    value = env(name)
    if value is None:
        value = "1" if setting.local and db.embedded() else setting.default or ""
    if value.strip().lower() in ON:
        return True
    if value.strip().lower() in OFF:
        return False
    raise SettingError(f"{given(name)}={value!r}: it's on or off, so 1, true, yes, on or 0, false, no, off (or empty)")


def check() -> None:
    """Every on/off switch read once, so core doesn't start on a value one doesn't take."""
    for s in SETTINGS:
        if s.type == "bool":
            on(s.name)
    if on("LOCAL_BOARD") and (env("GRANT_ISSUER") or env("WORKSPACE_SLUG")):
        raise SettingError(f"{given('LOCAL_BOARD')} is for a board on one machine (`pointman up`), not one that takes "
                           "grants or is a hosted workspace (GRANT_ISSUER, WORKSPACE_SLUG)")
