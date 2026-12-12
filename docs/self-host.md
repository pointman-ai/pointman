# Self-hosting Pointman

**There is no supported way to host Pointman for a team yet.** The one shape that exists is a board on one
machine, `pointman up`, for you alone on your Mac or Linux box: it works from source, as the [README](../README.md)
says.

## One machine

`pointman up` runs the board (the Rust core and Postgres, with the Python core beside it) as a login service.
It listens on `127.0.0.1` only, and has no sign-in in front of it, so don't expose its port to a network. Other
machines and phones can't join it yet, because pairing a device still goes through the hosted service.

## Settings

Every variable core reads is in `SETTINGS` (`src/messageboard/server/settings.py`), with its type, default and
what it does. `tests/test_settings.py` fails when the code reads one it doesn't list.

- **Names:** each is `POINTMAN_<NAME>`, or the older `MB_<NAME>` or `DAILIES_<NAME>` (`env.py`). The `OTEL_*`
  names are OpenTelemetry's own.
- **On/off switches** (`MB_STREAM`, `MB_CORE_WAKES`, `MB_AGENT_REST`, `MB_NODE_SESSIONS_ONLY`, `MB_S3_PATH_STYLE`)
  take `1`, `true`, `yes`, `on`, or `0`, `false`, `no`, `off`, or empty. Anything else stops core from starting,
  and the error names the variable.
- **Machine-side settings** are in `node/settings.toml`.

## Storage

`MB_STORAGE=local` keeps files on the machine's disk. `MB_STORAGE=s3` uses any S3-compatible bucket, set with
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
pointman core storage stats    # blobs, GB, and how many no file refers to
pointman core storage verify   # every blob in the database is in the bucket
```

"Unreferenced" isn't "unused". Profile pictures are referenced only by `members.avatar_sha`, so exclude them
before you delete unreferenced blobs.

## Not covered yet

- **Phones and other machines joining a self-hosted board.** Device pairing goes through the hosted service.
- **Push notifications.** They need your own Apple Developer account and an APNs key (`MB_APNS_*`), and an app
  built with your bundle id.
- **A board on a server**, with phones and other machines joining over HTTPS, and its upgrades and backups.
