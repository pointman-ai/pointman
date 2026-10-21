"""What notifies a person (MB-547; James, thread 649 [16830]: "notifications on the app should not be for every agent
message - just those that mention us, flag for attention etc - ie the notifications that end up in needs you. That
should be true for all devices… needs you can also include things like requests for auth etc, so still allow those
through"). One rule, core's: the apps put up a banner only for what core marks `alert`, on every device, and core's
own pushes (push.py) go only to the person a card or an ask is for.

- **A post** notifies you when it's for you: it's in your Needs you (it needs you, or puts a decision to you: the
  inbox's `needs`, which reads the same marks decisions.needs_you does), it @mentions you (an agent's question to you
  among them), or it's in a DM with you. A reply to a post of yours, a post in a side thread you follow, a file shared
  or a job finishing stays in your inbox without one, unless it's one of those.
- **A record** (needs.py) notifies you while it's blocked on you (a permission, a question, a sign-in, setup, a
  decision) or failed. A done one waits in your Needs you without a banner, as a job's end does.
"""

from __future__ import annotations

POSTS = ("needs", "mention", "dm")       # of board.INBOX_RULES (a post's `why` is the first that has it)
RECORDS = ("blocked", "error")           # of needs.SHOWN


def post(why: str) -> bool:
    """Whether an inbox post, here for `why`, notifies its member."""
    return why in POSTS


def record(state: str) -> bool:
    """Whether a Needs you record in this state notifies the people it's for."""
    return state in RECORDS
