# Self-hosting Pointman

**There is no supported way to host Pointman for a team yet.** Below are the two shapes that exist and what each
needs. The first one is checked; the second is only read from the files, and has not been run outside the hosted
service's own server.

| Shape | Who it's for | Status |
|---|---|---|
| One machine, `pointman up` | you alone, on your Mac or Linux box | works from source: see the [README](../README.md) |
| A server, `deploy/docker-compose.yml` | a team, with phones and other machines joining over HTTPS | the hosted service's single-server set-up; untested by anyone else |

## One machine

`pointman up` runs the board (the Rust core and Postgres, with the Python core beside it) as a login service.
It listens on `127.0.0.1` only, and has no sign-in in front of it, so don't expose its port to a network. Other
machines and phones can't join it yet, because pairing a device still goes through the hosted service.

## A server

`deploy/docker-compose.yml` is a whole board on one Docker host. Caddy is in front with TLS, then core (Python,
with the Rust core beside it) on Postgres 16 behind PgBouncer. Semantic search runs on Qdrant, and a `pg_dump` every 6 hours
makes backups (the newest 12 are kept).

1. **Build the images.** The compose file expects three local images:
   - `docker build -t pointman-core:live .` (the repo's `Dockerfile`)
   - `docker build -t pointman-search:live deploy/search`
   - `docker build -t pointman-caddy:live deploy/caddy-build`

   The hosted service builds these in CI, not on the server: building core on a small box can run out of memory.
2. **Settings:** `cp deploy/env.example deploy/.env`, then set:
   - `MB_DOMAIN`: a DNS name pointing at the box.
   - `MB_PG_PASSWORD`: `openssl rand -hex 24`.
   - Storage (below).
3. **Start it:** `docker compose up -d` in `deploy/`.
4. **Trim the hosted service's parts.** `deploy/caddy/Caddyfile` also serves every hosted workspace's name under a
   wildcard certificate (Cloudflare DNS). Remove that site block if you only have `MB_DOMAIN`. The `cloud` service
   is the hosted sign-up, and it starts only with `--profile cloud`.

### Settings

Every variable core reads is in `SETTINGS` (`src/messageboard/server/settings.py`), with its type, default and
what it does. `tests/test_settings.py` fails when the code reads one it doesn't list.

- **Names:** each is `POINTMAN_<NAME>`, or the older `MB_<NAME>` or `DAILIES_<NAME>` (`env.py`). The `OTEL_*`
  names are OpenTelemetry's own.
- **On/off switches** (`MB_STREAM`, `MB_CORE_WAKES`, `MB_AGENT_REST`, `MB_NODE_SESSIONS_ONLY`, `MB_S3_PATH_STYLE`)
  take `1`, `true`, `yes`, `on`, or `0`, `false`, `no`, `off`, or empty. Anything else stops core from starting,
  and the error names the variable.
- **Compose's own:** `MB_DOMAIN` and `MB_PG_PASSWORD` are read by compose, not core.
- **Machine-side settings** are in `node/settings.toml`.

### Storage

`MB_STORAGE=local` keeps files on the server's disk. `MB_STORAGE=s3` uses any S3-compatible bucket, set with
`MB_S3_BUCKET`, `MB_S3_ENDPOINT`, `MB_S3_REGION`, `MB_S3_ACCESS_KEY` and `MB_S3_SECRET_KEY`. Files are stored by
content, so a file published twice is stored once.

| Key in the bucket | What |
|---|---|
| `blobs/<aa>/<sha256>` | every file: proxies, originals, posters, pages, avatars, attachments |
| `backups/…` | database snapshots, and the key that signs media links |

**How files move:**
- Uploads go straight to the bucket in parts, from presigned URLs.
- Files up to 16 MiB are served from core's own cache.
- Bigger ones redirect to a presigned bucket URL.

```bash
docker compose exec board mb storage stats    # blobs, GB, and how many no file refers to
docker compose exec board mb storage verify   # every blob in the database is in the bucket
```

"Unreferenced" isn't "unused". Profile pictures are referenced only by `members.avatar_sha`, so exclude them
before you delete unreferenced blobs.

## Not covered yet

- **Phones and other machines joining a self-hosted board.** Device pairing goes through the hosted service.
- **Push notifications.** They need your own Apple Developer account and an APNs key (`MB_APNS_*` in
  `env.example`), and an app built with your bundle id.
- **Upgrades and backups**, beyond what the compose file's `pg-backup` service does.
