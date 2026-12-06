//! The Rust core's server: `pointman-core-rs --database-url <url> --listen <host:port> [--themes <dir>] [--schema]` (or
//! MB_DATABASE_URL and MB_RUST_LISTEN; the built-in themes and their schema.toml are ./themes unless given). With
//! `--schema` it applies the board's schema first and seeds a fresh board (init.rs), owned by MB_OWNER, else $USER.
//! `--data <folder>` is a board on this machine alone (local.rs): its own Postgres, a child stopped with it, `--schema`. Its first line on stdout is the address it listens on (`listening http://127.0.0.1:8788`), for
//! the tests that start it on port 0. It stops on SIGTERM or Ctrl-C.

use std::net::SocketAddr;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    pointman_types::install_registry();
    let mut args = std::env::args().skip(1);
    let (mut url, mut listen) = (std::env::var("MB_DATABASE_URL").ok(), std::env::var("MB_RUST_LISTEN").ok());
    let mut pool = std::env::var("MB_DATABASE_POOL").ok().and_then(|n| n.parse().ok()).unwrap_or(8);
    let mut themes = std::path::PathBuf::from("themes");
    let mut schema = false;
    let mut data = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--database-url" => url = args.next(),
            "--listen" => listen = args.next(),
            "--pool" => pool = args.next().and_then(|n| n.parse().ok()).unwrap_or(pool),
            "--themes" => themes = args.next().map_or(themes, Into::into),
            "--schema" => schema = true,
            "--data" => data = args.next().map(std::path::PathBuf::from),
            _ => anyhow::bail!(
                "usage: pointman-core-rs --database-url <url> --listen <host:port> [--pool <n>] [--themes <dir>] [--schema] [--data <folder>]"
            ),
        }
    }
    let postgres = match &data {
        Some(d) => {
            let mut pg = pointman_core::local::start(d)?;
            pg.ready().await?;
            std::env::set_var("MB_DATA", d); // its secret, as Core::connect reads it, and its files' folder
            (url, schema) = (Some(pg.url.clone()), true);
            Some(pg)
        }
        None => None,
    };
    let url = url.ok_or_else(|| anyhow::anyhow!("--database-url, or MB_DATABASE_URL"))?;
    if schema {
        let (mut db, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls).await?;
        tokio::spawn(connection);
        let owner = std::env::var("MB_OWNER").or_else(|_| std::env::var("USER")).unwrap_or_else(|_| "me".into());
        pointman_core::init::own_schema(&mut db, &owner.trim_start_matches('@').to_lowercase()).await?;
    }
    let core = pointman_core::Core::connect(&url, pool, &themes).await?;
    let listener = tokio::net::TcpListener::bind(listen.as_deref().unwrap_or("127.0.0.1:8788")).await?;
    // caught from before it says it listens, so a stop sent then still stops its Postgres
    use tokio::signal::unix::{signal, SignalKind};
    let (mut term, mut int) = (signal(SignalKind::terminate())?, signal(SignalKind::interrupt())?);
    println!("listening http://{}", listener.local_addr()?);
    let feed = core.feed.clone();
    let app = pointman_core::router(core.clone()).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            feed.close(); // long polls answer now, rather than holding the shutdown up to 55 s
        })
        .await?;
    pointman_core::stream::drained(&core, 5).await;
    drop(postgres);
    Ok(())
}
