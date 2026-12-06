//! `--data <folder>`: a board on this machine alone. The folder (0700) holds its signing secret, its Postgres (a child
//! of this core, initdb'd with C collation, on a socket in the folder and no port) and its files (blobs/, as Python's
//! LocalStorage). `database-url` there names the board's database, for a Python core beside it.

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
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let path = data.join("secret");
    if !path.exists() {
        let mut bytes = [0u8; 32];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
        std::io::Write::write_all(&mut f, hex::encode(bytes).as_bytes())?;
    }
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
