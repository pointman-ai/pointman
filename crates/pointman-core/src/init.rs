//! The board's schema owned by this core (`--schema`, for a board with no Python core): Python's schema.sql applied
//! at start under the writer lock, as pg.create_schema does; a fresh board seeded as db._migrate_data makes one
//! (workspace 1, #general), with its owner; a board that needs Python's flatten.py or _migrate_data's backfills refused.

const SCHEMA: &str = include_str!("../../../src/messageboard/server/schema.sql");
/// pg.py EVENTS_LOCK, which schema.sql names by that word
const EVENTS_LOCK: i64 = 0x6D6265;
/// The row db._migrate_data leaves in core_moves_done once a board has every backfill it makes
const BACKFILLED: &str = "migrate_data";

/// Applies the schema, then seeds a board with nobody on it, its owner `owner` (a handle). Refuses, changing nothing,
/// a board in the shape from before the flatter board, or one with members that Python's backfills haven't reached.
pub async fn own_schema(db: &mut tokio_postgres::Client, owner: &str) -> anyhow::Result<()> {
    let tx = db.transaction().await?;
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&crate::WRITER_LOCK]).await?;
    let unflat = "SELECT 1 FROM information_schema.columns WHERE table_schema = current_schema() \
                  AND table_name = 'messages' AND column_name = 'thread_id'";
    anyhow::ensure!(
        tx.query_opt(unflat, &[]).await?.is_none(),
        "this board is from before the flatter board: start Python's core on it once (flatten.py)"
    );
    tx.batch_execute(&SCHEMA.replace("EVENTS_LOCK", &EVENTS_LOCK.to_string())).await?;
    let row = tx
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM members), EXISTS (SELECT 1 FROM core_moves_done WHERE move = $1)",
            &[&BACKFILLED],
        )
        .await?;
    let (people, backfilled): (bool, bool) = (row.get(0), row.get(1));
    anyhow::ensure!(
        !people || backfilled,
        "this board needs Python's backfills (db._migrate_data): start Python's core on it once"
    );
    if !people {
        // db.ensure_member's owner (MB_OWNER's name: its handle in title case), its workspace named as _migrate_data
        // names one after its owner, #general as it makes it, and the backfills nothing needs on an empty board
        let name = title(owner);
        tx.execute(
            "WITH o AS (INSERT INTO members (handle, name, kind, created_at) VALUES ($1, $2, 'human', mb_now()) \
             RETURNING id), \
             w AS (INSERT INTO workspaces (id, slug, name, created_at) SELECT 1, $1, $2 || '''s board', mb_now() \
             WHERE NOT EXISTS (SELECT 1 FROM workspaces)) \
             INSERT INTO workspace_members (workspace_id, member_id, role, joined_at) SELECT 1, id, 'owner', mb_now() FROM o",
            &[&owner, &name],
        )
        .await?;
        tx.batch_execute(
            "SELECT setval(pg_get_serial_sequence('workspaces', 'id'), COALESCE((SELECT MAX(id) FROM workspaces), 0) + 1, false);
             INSERT INTO channels (name, kind, topic, created_at) SELECT 'general', 'channel', \
             'Anything that isn''t about one project', mb_now() WHERE NOT EXISTS (SELECT 1 FROM channels);",
        )
        .await?;
        tx.execute(
            "INSERT INTO core_moves_done (move, at) VALUES ($1, mb_now()) ON CONFLICT DO NOTHING",
            &[&BACKFILLED],
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Python's str.title(): each run of letters starts upper case, the rest lower.
fn title(s: &str) -> String {
    let mut after_letter = false;
    s.chars()
        .map(|c| {
            let out = if after_letter { c.to_lowercase().to_string() } else { c.to_uppercase().to_string() };
            after_letter = c.is_alphabetic();
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn titles_a_handle_as_python_does() {
        assert_eq!(super::title("james"), "James");
        assert_eq!(super::title("james-briggs_2x"), "James-Briggs_2X");
    }
}
