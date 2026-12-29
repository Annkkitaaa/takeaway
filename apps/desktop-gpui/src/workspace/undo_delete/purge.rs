//! Removes a deleted note's rows for good.

use super::*;

pub(super) async fn purge(pool: &sqlx::SqlitePool, id: &str) -> Result<()> {
    use sqlx::Connection as _;
    let mut connection = pool.acquire().await.map_err(failure)?;
    sqlx::query("PRAGMA secure_delete=ON")
        .execute(&mut *connection)
        .await
        .map_err(failure)?;
    let mut tx = connection
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(failure)?;
    let deleted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ? AND deleted_at IS NOT NULL)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(failure)?;
    if deleted {
        takeaway_db_app::purge_local_session(&mut tx, id)
            .await
            .map_err(failure)?;
    }
    tx.commit().await.map_err(failure)?;
    // The write-ahead log still holds the pages as they were; best effort if a reader is busy.
    let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut *connection)
        .await;
    Ok(())
}

/// Waits for the purges, then asks for a search index merge.
pub(super) fn settle(finalized: Vec<Result<Reply<()>>>, runtime: &RuntimeHandle, cx: &mut App) {
    let recording = crate::meeting::recording_probe(cx);
    let runtime = runtime.clone();
    cx.spawn(async move |_| {
        for reply in finalized {
            // A leftover folder is only logged.
            if let Err(error) = async { reply?.receive().await }.await {
                tracing::warn!(%error, "deleted note folder was not removed");
            }
        }
        // Asked after the rows are gone.
        if let Ok(reply) = runtime.compact_search(recording) {
            let _ = reply.receive().await;
        }
    })
    .detach();
}
