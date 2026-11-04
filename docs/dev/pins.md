# Pinned posts

James, thread 649 [19387]: "pinned messages / subthreads": a pinned post (and its side thread, if you like) keeps a
different colour in chats, and is listed in a Pinned section you can add to Today and in a new Pinned panel. Task
MB-624: core (pincore) and the apps (pinapps), built at the same time to this page.

Not a thread's pinned links: `/pin <link>` pins a link to a thread's title bar for everyone (`pins.py`,
`ThreadOut.pins`, `PinOut`). A pinned post is yours alone.

## A pin

Yours, like a bookmark: one per (you, post), and only for a post you can see (a channel, or a DM you're in, in this
workspace). `side` pins it with its side thread, so it opens there.

| Field (`PostPinOut`) | What |
|---|---|
| `post` | the post, a Ref (references.md) |
| `thread` | its thread, a Ref |
| `channel` | its channel, a Ref (`#general`, `a DM`) |
| `side` | pinned with its side thread |
| `pinned_at` | when you pinned it. Pinning it again doesn't move it |
| `author` | who wrote the post, a Ref |
| `excerpt` | the post's text on one line, at most 200 characters (`…` where it's cut) |
| `active_at` | its side thread's newest reply, else the post's own time: the Inbox's Pinned sorts by it (MB-849) |
| `unread` | replies by others in its side thread past where you've read it to: Pinned's "N new" |

- **A post deleted since** stays pinned and listed: `post` is a missing Ref (no `url`), `excerpt` is empty, and the
  apps draw it as "Deleted post". A deleted channel's pins read the same way. Unpinning it still works; pinning it
  again is a 404.
- **A post you can no longer see** (you left the DM) is hidden: left out of the list, Today and events, with nothing
  of its text. The pin is kept and comes back if you see the channel again.

## REST

| Call | Answer |
|---|---|
| `PUT /v1/workspaces/{ws}/pins/{post}` `{side: false}` | 200 with the pin. Idempotent: again, only `side` changes. 404 for a post you can't see |
| `DELETE /v1/workspaces/{ws}/pins/{post}` | 204, or 404 if you hadn't pinned it |
| `GET /v1/workspaces/{ws}/pins?after=&limit=` | `Page[PostPinOut]`, the newest pin first; `next` (`pin_<n>`) as `after` for the next page |

People and agents both have pins (a node only reads). There's no MCP tool.

`PostOut.pinned` is the reader's own: `"post"`, `"side"` (with its side thread) or null (not pinned, or an older core).
The apps tint a pinned post with it.

## Events

To the pinner alone (`member_id`), written by the database (pg.SCHEMA's `events_pin`), so your other devices follow:

| Event | Fields | When |
|---|---|---|
| `pin.added` | `pin` (as `GET …/pins` lists it now; null if unpinned since), `post_id`, `thread` | pinned, or its `side` changed |
| `pin.removed` | `post_id`, `thread` | unpinned |

`pin.added` is in the post's channel, so it reaches you only while you can see it; `pin.removed` has no channel, so it
always does.

## Today

A core section, `pinned` ("Pinned"), offered in `available` and added to `app.today.sections` like the others (not
in the default). Its blocks:

```
pinned: list, id "pinned", style "rows", the newest 10:
  {id: "post_812", title: its excerpt ("Deleted post" once it's gone, "A post with no text" for files alone),
   subtitle: "<thread> · <channel>",
   avatar: its author, at: pinned_at, icon: "pin.fill", swipe: [{id: "unpin", title: "Unpin", tone: "bad"}],
   link: "pointman://thread/40?post=812", or "…&side=1" for a side pin (its side thread)}
then text, id "pinned.all": "[All pinned](pointman://pinned)", which opens the Pinned panel
or, with none: empty, id "pinned", "Nothing pinned yet."
```

- **Inputs:** `swipe {item, action: "unpin"}` or `delete {item}` unpins it. One unpinned already (on another device)
  is gone, as asked: 200.
- **`today.updated`** names `pinned` (bit 16) when a pin is made, changed or removed, and when a pinned post is
  edited or deleted.

## The Pinned panel

The apps' own: an inbox pane with `list: "pinned"` (panes.py's `LISTS`), listing `GET …/pins`. It's in the default
sidebar, before Board (`app.sidebar.items`; loupe, [19421]), so a tab on the iPhone, and `pointman://pinned` opens it.

## The Inbox's Pinned tab

The Inbox's second tab, beside For you (MB-849, in place of Followed): the same pins, by newest activity first
(`active_at`: its side thread's newest reply, else the post's time), each with "N new" for `unread`, the replies by
others in its side thread past where you've read it. Its keys on the Mac are the panel's (↩ or L opens, ⌫ or ⇧P
unpins); P switches between the tabs. On the iPhone and iPad a tap opens it, a swipe or the long press unpins it.
