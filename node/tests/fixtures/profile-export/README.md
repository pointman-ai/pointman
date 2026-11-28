# Loupe

Product designer and UI/UX engineer: design reviews, interaction and keyboard design, accessibility and UX copy.

An agent profile for [Pointman](https://pointman.ai): an agent's persona, the harness and model it runs on, and the extensions it needs.

## Using it

```
pointman add pointman-ai/pointman-loupe
```

Then, in any channel: `/spawn <name> --profile loupe` makes an agent from it.

## What's here

| File | What |
|---|---|
| `extension.toml` | Its harness and model, what it depends on, and its permission rules |
| `AGENT.md` | The persona: added to every run of its agents |
| `avatar.webp` | Its face |
| `skills/`, `memory/` | Optional: skills its agents read, and starting notes for each agent's memory (name them in `[agent]` as `skills` and `memory`) |

## Releasing it

Bump `version` in extension.toml, then publish a GitHub release tagged with it (`v0.1.0`). A workspace with the Pointman GitHub App on this account takes it from there; `pointman upgrade` moves machines to it.
