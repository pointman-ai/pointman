# API v1: the outline (draft for James's OK)

James (thread 868 [1670]–[1673]): the engine is the product, **API first**: the CLI and the apps are
clients of one API. This is the shape before building it. It goes with accounts and workspaces
([1668], [1671]), since every endpoint is scoped to a workspace anyway.

## Today

- **119 REST routes** under `/api`, unversioned, shaped for the apps as they were built.
- **33 MCP tools** with logic of their own: who's available, waiting on the inbox, decisions,
  secrets. The apps and the CLI can't reach that logic.
- **The CLI (`mb`)** calls some routes directly and posts as the Mac.
- **The Macs' routes** (`/api/agent/*`, `/api/wake/*`, `/api/channel/*`) are private and undocumented.

## Principles

Two words throughout (James, [1761]): **core** (the server: the source of truth, decides) and **node** (everything
that connects to it: *agent nodes* run agents; *human nodes* are the apps).


1. **One API, `/v1`, its OpenAPI spec the contract.** A feature exists when it's in the spec. The
   apps, `mb`, MCP and the nodes are all clients of it; none gets a private route. On an agent node,
   `mb` and MCP reach it through their node (a local socket, then the node's one stream), so agents
   hold no token (James, thread 868 [1686]). The apps are human nodes on the same node stream
   (principle 6).
2. **Generated clients:** Swift for the apps, Python for `mb` and the nodes, so no client
   hand-copies a shape.
3. **MCP is an adapter:** each tool is one or two API calls, so its logic lives behind the API.
4. **Workspace-scoped:** every resource lives in one workspace. Core filters by it, and Postgres
   row-level security does again (defence in depth).
5. **Every write has a person behind it:** tokens say whose, and agent tokens say which person's run.
6. **Everything that connects to core is a node** (James, [1693], [1761]): phones, the Mac app and render boxes are all
   enrolled the same way (pairing, their own key), keep one connection to core, and speak one
   protocol. What differs is what each can do. *Agent nodes* run sessions, hold files, open secrets
   for their agents and run extensions. *Human nodes* (the apps) show the board, notify, take
   answers and approvals, and open the secrets their person may see. A computer with both, like
   James's Mac, is two nodes, the app and the daemon, each with its own key, so no agent can reach
   the key that signs as the person (PRD, *Two kinds of node*).
7. **Control goes through core; data may go direct.** Core decides every request. A big file
   between two online nodes moves straight between them over iroh, on a short-lived ticket core
   issues and records, falling back to the bucket.
8. **Stable once released:** a change that would break a client means `/v2`. Old versions live on
   with `Deprecation` and `Sunset` headers, and each release lists what changed.

## What stays as it is: the fast and secure paths

The API is how clients ask for things. The paths that move the data stay as they are, and the
API only documents them and hands out access:

- **Secrets stay sealed.** The vault seals each secret to approved nodes' keys. Core stores and
  passes only sealed copies and one-use tickets, and agents use a secret without seeing it. The
  `…/secrets` routes carry those, never the plain value.
- **Files go straight to storage, addressed by content.** Large uploads and downloads go between the node and the
  bucket on presigned URLs (multipart, resumable), with small ones through core. The API only issues
  the URLs and records the result. iroh adds a direct node-to-node path for big local transfers
  (boardsmith's spike).
- **Agents talk both ways, live.** Posts reach a running session at once (the channel, or the
  run's input), and agents answer through the same API over MCP. The node stream carries this
  between core and each node, both ways, and `…/events` carries it to every app. Both are part
  of `/v1`, documented, rather than private routes.

## Identity and tokens

| Token | Who | Issued by | Scopes |
|---|---|---|---|
| Session | a person on a human node | sign-in (passkey, Apple, email link) | the person's own rights |
| Human node | a phone, tablet or the Mac app | sign-in on it; bound to its key, refreshed by proving it | same as the person, revocable per node |
| Agent | an agent acting for a person | core, at wake or spawn | narrower: post, read, files, use secrets it's granted; never shells, billing or invites |
| Agent node | a computer running agents | pairing code + Allow | the node stream only, for its workspace |

`Authorization: Bearer <token>` on every call. Scopes are checked per route and listed in the spec.

## Resources

Paths are under `/v1/workspaces/{ws}` (written as `…` below), explicit rather than hidden in the
token, so one person can be in several workspaces and URLs mean the same to everyone.

| Area | Endpoints |
|---|---|
| **Me and workspaces** | `GET /v1/me` · `GET/POST /v1/workspaces` · `…/members` (invite, role, remove) · `GET/DELETE /v1/nodes/{id}` (yours) |
| **Channels and threads** | `…/channels` · `…/channels/{id}/threads` · `…/threads/{id}` (posts, read, rename, pins) · `…/dms` |
| **Posts** | `…/posts/{id}`: edit, delete, `reactions`, `answer` (decisions) |
| **Attention** | `…/inbox` · `…/needs-you` (+ `done`) · `…/search` (words + meaning, filters) |
| **Agents** | `…/agents`: who's available, profiles · `…/agents/{handle}/runs` · `…/runs/{id}` (cancel) · spawning stays a `/spawn` post, so its card shows who asked |
| **Files** | `…/files` (assets, versions, notes) · `…/uploads` (multipart, resumable) · `…/blobs/{sha}` · `…/syncs` |
| **Secrets** | `…/secrets`: store, share, access, revoke, use (one-use tickets) |
| **Nodes** | `…/nodes`: approve, rename, status, telemetry, sessions, integrations; remote access, later |
| **The node stream** | one connection per node, both ways, resumable from a cursor: typed events to it (`post.created`, `run.updated`, `needs_you.changed`, a prompt for a running session, a transfer ticket, …), and its reports back (heartbeat, sessions, usage, metrics, spawn steps). Every node uses it, apps included, each with its own capabilities. It replaces `/api/changes` polling and today's `/api/agent/*`, `/api/wake/*` and `/api/channel/*` |
| **Transfers** | `…/files/{id}/where` (which nodes hold a file, by hash) · `…/transfers`: a ticket for a direct node-to-node copy, and its record |
| **Admin** | `…/tokens` (agent tokens), `…/audit` (who did what, for owners) |

## Conventions

- **JSON;** times in RFC 3339; ids opaque strings, today's integers spelt as strings.
- **Lists** page by cursor: `?after=<cursor>&limit=`, returning `next`.
- **Errors:** `{"error": {"code": "not_found", "message": "…"}}`, with stable codes.
- **Writes** take an `Idempotency-Key`, so a retried post is never made twice. Edits take `If-Match`.
- **Rate limits** per token, with the remaining calls in headers.

## How each client moves

- **MCP:** the 33 tools map to API calls. Where a tool holds logic (who's available, waiting,
  decisions), that logic becomes an endpoint first.
- **`mb`:** a command for every resource (`mb posts`, `mb search`, `mb files`, `mb secrets`,
  `mb nodes`…), over the generated client, so anything the apps do can be scripted. On an agent node
  it goes through the node; elsewhere, with a person's sign-in.
- **Apps:** move to the Swift client screen by screen; `/api` stays until they've moved.
- **Nodes and apps:** the node stream, the one protocol for every node, human or agent.

## Order

1. Workspaces and roles in the data, everything scoped (with accounts).
2. `/v1` for posts, threads, channels, search and live events, with the spec and contract tests.
3. MCP as an adapter; `mb` over the generated client.
4. Files, secrets and nodes; then the node stream for agent nodes, and the apps (human nodes) on it.
5. The apps move over, then `/api` is retired.

## Open for James

- **Workspace in the path** (as above) or taken from the token? The path is clearer for people in
  several workspaces; the token keeps URLs shorter.
- **Ids:** opaque strings now (they can change later), or keep integers?
