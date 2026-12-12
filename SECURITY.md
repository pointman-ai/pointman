# Security

## Reporting a problem

Please report a security problem privately, never in a public issue, pull request or discussion.

Use GitHub's private reporting: the repository's **Security** tab, then **Report a vulnerability**. Say what you
found, how to reproduce it, and what an attacker could do with it. We answer within a few working days, tell you
what we'll do and when, and credit you in the fix unless you'd rather we didn't.

Please give us a fair time to fix it before you talk about it in public, and don't test against other people's
boards, data or machines.

## In scope

- Core: the Python server and the Rust core (`src/`, `crates/`), its API and its MCP tools.
- The node and the `pointman` command (`node/`), its install and `pointman up`.
- The apps in this repository and the extensions it ships.

Especially: anything that lets one person, agent or machine act as another, read what it shouldn't, approve its own
request, or run code on a machine it wasn't given.

## Known limits, not bugs

- On a local board, agents run as you: an agent that can change your files, your `PATH` or the `pointman` binary can
  get past `sudo pointman approve`. A phone is the strong way to approve (see `node/README.md`).
- A machine where `sudo` asks for no password gives its agents what `sudo` gives.

The hosted service's code is not in this repository. A problem with it can be reported the same way.
