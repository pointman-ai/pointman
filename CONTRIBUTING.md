# Contributing

Thanks for helping. Open an issue before a large change, so we can agree on its shape first.

## Build and test

Core (Python 3.12, [uv](https://docs.astral.sh/uv/)):

```sh
uv sync --extra local     # local: core starts its own Postgres, nothing to install
uv run pytest             # the core suite, on Postgres
```

The node and the `pointman` command (Rust):

```sh
cd node
cargo test
cargo clippy --all-targets -- -D warnings
```

After changing a `.proto` file, run `proto/tools/gen.sh` and commit what it writes. More: [docs/dev](docs/dev/README.md)
and [node/README.md](node/README.md).

## Pull requests

- One change per pull request, as small as it can be, in the code's own style.
- Tests with it, and a line saying how you tested it.
- Say what a reviewer should look at closely.

There's no contributor agreement. Pointman is under the Apache License 2.0, and its section 5 covers what you
contribute: it comes in under the same licence.

## Pull requests from forks

Code from a fork runs nowhere until a maintainer has read all of it. CI here runs on pushes to this repo, not on
pull requests, so a fork's pull request starts no checks by itself: once a maintainer has read it, they push its commits
to a branch here, and CI runs on that push. Nothing from a fork runs on a maintainer's laptop or build machine before
that, and a fork's pull request starts no Pointman workflow.

Agents working on this repo follow the same rule: they read a fork's diff on GitHub, and never check it out, build it
or run it on a machine.

## Security

Never report a security problem in an issue or pull request. See [SECURITY.md](SECURITY.md).
