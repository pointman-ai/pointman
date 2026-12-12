//! `--data <folder>`: a board on this machine alone. The folder (0700) holds its signing secret, its Postgres (a child
//! of this core, initdb'd with C collation, on a socket in the folder and no port) and its files (blobs/, as Python's
//! LocalStorage). `database-url` there names the board's database, for a Python core beside it. `node-token` there
//! (0600, `--node-token <machine>`) is the token its node signs in with, made once on the board's first start, with the
//! node's key for secrets approved beside it (`--vault-key`).

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

/// The board's Postgres, stopped (a fast shutdown) when this is dropped.
pub struct Postgres {
    child: Child,
    _lock: std::fs::File,
    /// libpq's key=value string for the board's database `mb` on the socket (tokio-postgres and psycopg read it)
    pub url: String,
}

/// The folder made (0700) with its secret, and its Postgres started. A Postgres left running from a core that was
/// killed is stopped first, so the new one is this core's child.
pub fn start(data: &Path) -> anyhow::Result<Postgres> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(data)?;
    std::fs::set_permissions(data, std::fs::Permissions::from_mode(0o700))?;
    let data = data.canonicalize()?;
    // held for this core's life (the kernel drops it when the core dies): a second core on the folder is refused,
    // so only a Postgres whose core is gone counts as an orphan
    use std::os::fd::AsRawFd;
    let lock = std::fs::File::create(data.join("lock"))?;
    // SAFETY: flock(2) on a file we hold open
    anyhow::ensure!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0,
        "{}: a core is already running on this folder",
        data.display()
    );
    secret(&data)?;
    let bin = match std::env::var_os("MB_POSTGRES_BIN") {
        Some(b) => PathBuf::from(b),
        None => std::env::current_exe()?.parent().unwrap_or(Path::new(".")).join("postgres/bin"),
    };
    anyhow::ensure!(
        bin.join("postgres").is_file(),
        "no Postgres at {}: set MB_POSTGRES_BIN, or put the bundle's postgres/bin beside pointman-core-rs",
        bin.display()
    );
    // a socket's path is at most 103 bytes on macOS (sun_path)
    anyhow::ensure!(
        data.join(".s.PGSQL.5432").as_os_str().len() <= 103,
        "{}: too long a path for Postgres's socket",
        data.display()
    );
    let pgdata = data.join("postgres");
    if !pgdata.join("PG_VERSION").exists() {
        let out = Command::new(bin.join("initdb"))
            .args(["-D".as_ref(), pgdata.as_os_str()])
            .args(["-U", "postgres", "--auth=trust", "--locale=C", "--encoding=UTF8"])
            .output()?;
        anyhow::ensure!(out.status.success(), "initdb: {}", String::from_utf8_lossy(&out.stderr));
    }
    stop_orphan(&data);
    let host = data.to_str().ok_or_else(|| anyhow::anyhow!("{}: not UTF-8", data.display()))?;
    let url = format!("host='{}' user=postgres dbname=mb", host.replace('\\', "\\\\").replace('\'', "\\'"));
    let log = std::fs::File::create(data.join("postgres.log"))?;
    let child = Command::new(bin.join("postgres"))
        .args(["-D".as_ref(), pgdata.as_os_str(), "-k".as_ref(), data.as_os_str()])
        .args(["-c", "listen_addresses=", "-c", "unix_socket_permissions=0700"])
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;
    let pg = Postgres { child, _lock: lock, url }; // from here, an error stops the child
    std::fs::write(data.join("database-url"), format!("{}\n", pg.url))?;
    Ok(pg)
}

impl Postgres {
    /// Its database `mb` made once Postgres answers (in 30 s).
    pub async fn ready(&mut self) -> anyhow::Result<()> {
        let admin = self.url.replace("dbname=mb", "dbname=postgres");
        for _ in 0..300 {
            if let Some(status) = self.child.try_wait()? {
                anyhow::bail!("Postgres stopped ({status}): see postgres.log in the data folder");
            }
            if let Ok((db, connection)) = tokio_postgres::connect(&admin, tokio_postgres::NoTls).await {
                tokio::spawn(connection);
                if db.query_opt("SELECT 1 FROM pg_database WHERE datname = 'mb'", &[]).await?.is_none() {
                    db.batch_execute("CREATE DATABASE mb").await?;
                }
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        anyhow::bail!("Postgres didn't answer in 30 s: see postgres.log in the data folder")
    }
}

impl Drop for Postgres {
    fn drop(&mut self) {
        signal(self.child.id() as i32, libc::SIGINT);
        let _ = self.child.wait();
    }
}

/// `secret` (0600), made as Python's app.py load_secret makes one: 32 random bytes in hex.
fn secret(data: &Path) -> anyhow::Result<()> {
    let path = data.join("secret");
    if !path.exists() {
        private_file(&path, &hex::encode(random::<32>()?))?;
    }
    Ok(())
}

/// `--vault-key`'s: base64 of an X25519 public key's 32 bytes, as vault.py's fingerprint takes one.
pub fn is_vault_key(key: &str) -> bool {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(key).is_ok_and(|b| b.len() == 32)
}

/// `--node-token <machine>`: the node's machine and its token, made as machines.add makes them (POST /v1/me/nodes):
/// the machine's own robot member, an agent in workspace 1, a daemon token bound to the machine from the start, the
/// machine its owner's. The token goes into `node-token` (0600), and only its hash into the board. Made once: with
/// the board knowing the file's token, or a machine, member or token of that name on the board, nothing changes.
/// A file whose token the board doesn't know (a first start stopped between the file and the commit) is made again.
/// `vault_key`, the node's key for secrets (base64 of an X25519 key's 32 bytes), is approved with it, as a person
/// approving it would (vault.approve): whoever makes the board is its owner, on this machine, and no device of theirs
/// is paired yet to approve it. Only on the first start: a key sent later waits for a person, as on any board.
pub async fn node_token(
    db: &mut tokio_postgres::Client,
    data: &Path,
    machine: &str,
    vault_key: Option<&str>,
) -> anyhow::Result<()> {
    use base64::Engine;
    let name_ok = (1..=32).contains(&machine.len())
        && machine.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !machine.eq_ignore_ascii_case("all");
    anyhow::ensure!(name_ok, "--node-token: a machine's name is letters, digits, - and _ (up to 32), and not `all`");
    let path = data.join("node-token");
    if let Ok(had) = std::fs::read_to_string(&path) {
        let known = "SELECT EXISTS (SELECT 1 FROM tokens WHERE token_hash = $1)";
        if db.query_one(known, &[&crate::auth::hash_token(had.trim())]).await?.get::<_, bool>(0) {
            return Ok(());
        }
        let cut = "(a first start cut short), so it's made again";
        eprintln!("--node-token: the board doesn't know {}'s token {cut}", path.display());
        std::fs::remove_file(&path)?;
    }
    let tx = db.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&crate::WRITER_LOCK]).await?;
    let taken = "SELECT EXISTS (SELECT 1 FROM machines WHERE lower(name) = lower($1)) \
                 OR EXISTS (SELECT 1 FROM members WHERE handle = lower($1)) \
                 OR EXISTS (SELECT 1 FROM tokens WHERE lower(name) = lower($1))";
    if tx.query_one(taken, &[&machine]).await?.get::<_, bool>(0) {
        eprintln!("--node-token: the board has a machine called {machine} already, so no token is made");
        return Ok(());
    }
    // secrets.token_urlsafe(24) after mb_, as machines.add makes one
    let token = format!("mb_{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random::<24>()?));
    let made = tx
        .execute(
            "WITH n AS (INSERT INTO members (handle, name, kind, description, created_at) \
             VALUES (lower($1), $1, 'robot', 'The node on ' || $1 || ', made with its local board', mb_now()) RETURNING id), \
             w AS (INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) \
             SELECT 1, id, 'agent', mb_now() FROM n), \
             t AS (INSERT INTO tokens (name, role, token_hash, member_id, created_at, kind) \
             SELECT $1, 'daemon', $2, id, mb_now(), 'node' FROM n RETURNING id), \
             m AS (INSERT INTO machines (name, created_at) VALUES ($1, mb_now()) RETURNING id), \
             b AS (INSERT INTO node_machines (token_id, machine_id, bound_at) SELECT t.id, m.id, mb_now() FROM t, m), \
             k AS (INSERT INTO machine_keys (machine_id, public_key, token_name, updated_at, approved_key, \
             approved_token_name, approved_at, approved_by) \
             SELECT m.id, $3::text, $1, mb_now(), $3::text, $1, mb_now(), 'the board''s first start' FROM m WHERE $3::text IS NOT NULL) \
             INSERT INTO owned_machines (machine_id, workspace_id, member_id, node_id, token_id, created_at) \
             SELECT m.id, 1, o.member_id, n.id, t.id, mb_now() FROM m, n, t, \
             (SELECT member_id FROM workspace_members WHERE workspace_id = 1 AND role = 'owner' LIMIT 1) o",
            &[&machine, &crate::auth::hash_token(&token), &vault_key],
        )
        .await?;
    anyhow::ensure!(made == 1, "--node-token: the board has no owner to own {machine}");
    // the file first and the rows after it, so a token is never in the board without its file
    private_file(&path, &token)?;
    if let Err(e) = tx.commit().await {
        let _ = std::fs::remove_file(&path);
        return Err(e.into());
    }
    Ok(())
}

fn random<const N: usize>() -> anyhow::Result<[u8; N]> {
    use std::io::Read;
    let mut bytes = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// A new file (never one already there) only its owner can read.
fn private_file(path: &Path, text: &str) -> anyhow::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    std::io::Write::write_all(&mut f, text.as_bytes())?;
    Ok(())
}

/// A Postgres still running on this folder (one answers on its socket, which only this folder's can make): its
/// postmaster.pid's process gets a fast shutdown, waited for.
fn stop_orphan(data: &Path) {
    if std::os::unix::net::UnixStream::connect(data.join(".s.PGSQL.5432")).is_err() {
        return;
    }
    let pid = std::fs::read_to_string(data.join("postgres/postmaster.pid"))
        .ok()
        .and_then(|s| s.lines().next()?.trim().parse::<i32>().ok());
    let Some(pid) = pid.filter(|p| *p > 0 && signal(*p, 0)) else { return };
    signal(pid, libc::SIGINT);
    for _ in 0..300 {
        if !signal(pid, 0) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn signal(pid: i32, sig: i32) -> bool {
    // SAFETY: kill(2) on a pid read from Postgres's own lock file or our child, no memory involved
    unsafe { libc::kill(pid, sig) == 0 }
}
