# Public repo settings

The settings `pointman-ai/pointman` needs on GitHub the day it goes public. Each is a setting, not code, so it's checked
here by hand at the switch, then again after any change to the repo's settings.

Why they matter: [CONTRIBUTING](../../CONTRIBUTING.md) says code from a fork runs nowhere until a maintainer has read
it. The workflows (`on: push` only) and core (a fork's pull request starts no workflow) keep that true in code; these
settings keep it true on GitHub's side.

## Security

- [ ] **Private vulnerability reporting:** on (Settings › Code security). [SECURITY](../../SECURITY.md) sends reports there.
- [ ] **Secret scanning and push protection:** on.
- [ ] **Dependabot alerts:** on.

## Actions

- [ ] **Fork pull request workflows from outside collaborators:** "Require approval for all external contributors".
- [ ] **Workflow permissions:** "Read repository contents and packages permissions" by default. Every workflow sets
  its own `permissions:`, so none needs more by default.
- [ ] **Allow GitHub Actions to create and approve pull requests:** off.
- [ ] **Allowed actions:** pointman-ai's, plus `actions/*`, `docker/*`, `astral-sh/*`, `Swatinem/*` and
  `useblacksmith/*`: the ones the workflows use. Add an owner here when a workflow starts using one.
- [ ] **No `pull_request_target` workflows, ever:** it runs a fork's pull request with the repo's token and secrets.
  The Blacksmith runners run only what's pushed here.

## Branches and tags

- [ ] **A ruleset on `main`:** changes through a pull request, no force pushes, no deletion. No required approvals
  for now.
- [ ] **Required checks on `main`:** `pointman/core-suite`, `pointman/node-tests` and `pointman/core-image`.
- [ ] **A ruleset on release tags:** only the org creates, moves or deletes them.

## Everything else

- [ ] **Wiki and Projects:** off. Issues and Discussions stay on.
- [ ] **The `pointman-core` package on GHCR:** stays private; `pointman-infra` gets read access to it.
