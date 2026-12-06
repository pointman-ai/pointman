//! Server-Timing, as Python's ServerTiming writes it (app.py, MB-198): `db`, the call's time in its statements and how
//! many it ran (pg.py `_timed`), and `total`. The handlers' connection and write transaction are `Timed`, so each
//! statement adds to the call's `Spent`; nothing below them changes.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use deadpool_postgres::GenericClient;
use tokio_postgres::types::ToSql;
use tokio_postgres::{Error, Row, ToStatement};

/// One request's database time and statements.
#[derive(Default)]
pub struct Spent {
    micros: AtomicU64,
    statements: AtomicU64,
}

impl Spent {
    /// The header's value, as Python writes it: `db;dur=1.2;desc="3 statements", total;dur=4.5`.
    pub fn header(&self, total: Duration) -> String {
        let db = self.micros.load(Ordering::Relaxed) as f64 / 1000.0;
        let n = self.statements.load(Ordering::Relaxed);
        format!("db;dur={db:.1};desc=\"{n} statements\", total;dur={:.1}", total.as_secs_f64() * 1000.0)
    }

    /// One statement (BEGIN and COMMIT count too, as in pg.py), its time added.
    pub async fn time<T>(&self, run: impl std::future::Future<Output = Result<T, Error>>) -> Result<T, Error> {
        let started = Instant::now();
        let out = run.await;
        self.micros.fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        self.statements.fetch_add(1, Ordering::Relaxed);
        out
    }
}

/// A connection or transaction whose statements count towards its request's `Spent`.
pub struct Timed<C> {
    pub c: C,
    pub spent: Arc<Spent>,
}

impl<C: GenericClient> Timed<C> {
    pub async fn query<T>(&self, s: &T, p: &[&(dyn ToSql + Sync)]) -> Result<Vec<Row>, Error>
    where
        T: ?Sized + ToStatement + Sync + Send,
    {
        self.spent.time(self.c.query(s, p)).await
    }

    pub async fn query_one<T>(&self, s: &T, p: &[&(dyn ToSql + Sync)]) -> Result<Row, Error>
    where
        T: ?Sized + ToStatement + Sync + Send,
    {
        self.spent.time(self.c.query_one(s, p)).await
    }

    pub async fn query_opt<T>(&self, s: &T, p: &[&(dyn ToSql + Sync)]) -> Result<Option<Row>, Error>
    where
        T: ?Sized + ToStatement + Sync + Send,
    {
        self.spent.time(self.c.query_opt(s, p)).await
    }

    pub async fn execute<T>(&self, s: &T, p: &[&(dyn ToSql + Sync)]) -> Result<u64, Error>
    where
        T: ?Sized + ToStatement + Sync + Send,
    {
        self.spent.time(self.c.execute(s, p)).await
    }
}

impl Timed<deadpool_postgres::Transaction<'_>> {
    pub async fn commit(self) -> Result<(), Error> {
        self.spent.time(self.c.commit()).await
    }

    /// A write that finds under the lock that it's Python's: rolled back, so nothing was done and the lock is free,
    /// and `wrote` (the call's) cleared, so the call goes on to Python as one that never wrote.
    pub async fn hand_over(self, wrote: &std::sync::atomic::AtomicBool, why: &str) -> crate::error::ApiError {
        if let Err(e) = self.spent.time(self.c.rollback()).await {
            return e.into();
        }
        wrote.store(false, Ordering::SeqCst);
        crate::error::ApiError::to_python(why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_header_as_python_does() {
        let s = Spent::default();
        s.micros.store(1_250, Ordering::Relaxed);
        s.statements.store(3, Ordering::Relaxed);
        assert_eq!(s.header(Duration::from_micros(4_560)), "db;dur=1.2;desc=\"3 statements\", total;dur=4.6");
    }
}
