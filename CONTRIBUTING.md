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

Code from a fork never runs on our own machines. A fork's pull request is checked by GitHub's hosted CI only, after
a maintainer has read it; nothing from it runs on a maintainer's laptop or build machine until it's merged.

## Security

Never report a security problem in an issue or pull request. See [SECURITY.md](SECURITY.md).
