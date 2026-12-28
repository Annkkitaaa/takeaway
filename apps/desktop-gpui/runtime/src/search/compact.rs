//! Merges the search index when no recording is on.
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::{DEFAULT_INDEX_PATH, SearchService};

pub(super) type Recording = Arc<dyn Fn() -> bool + Send + Sync>;

impl SearchService {
    pub(crate) fn compact_when_quiet(&self, recording: Recording) {
        *self
            .compact
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(recording);
    }

    pub(super) async fn compact_if_asked(&self, shutdown: &CancellationToken) {
        let asked = self
            .compact
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        let Some(recording) = asked else { return };
        if !recording() {
            #[cfg(test)]
            let hold = self
                .test_hooks
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .in_merge
                .take();
            let folder = self.vault.join(DEFAULT_INDEX_PATH);
            let merge = self.run_blocking(|engine| async move {
                #[cfg(test)]
                if let Some((entered, release)) = hold {
                    let _ = entered.send(());
                    let _ = release.await;
                }
                engine.merge_deleted(None, &folder).await
            });
            // Quitting doesn't wait: the old index stays until the merged one is written.
            let merged = tokio::select! {
                biased;
                () = shutdown.cancelled() => return,
                merged = merge => merged,
            };
            // A failed merge is not tried again: the next delete and the next start ask.
            if let Err(error) = merged {
                tracing::warn!(%error, "search index merge failed");
            }
            return;
        }
        // Kept while a recording is on. A newer request keeps its own probe.
        self.compact
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get_or_insert(recording);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    use serde_json::Value;
    use takeaway_search_core::SearchRequest;

    use super::super::{DEFAULT_INDEX_PATH, RETRY_INTERVAL, tests::exec};
    use crate::{Profile, RuntimeHandle};

    /// A library with one removed meeting and a merge held by a recording.
    async fn with_removed_meeting(
        recording: Arc<AtomicBool>,
    ) -> (tempfile::TempDir, RuntimeHandle) {
        let directory = tempfile::tempdir().unwrap();
        let runtime = start(&directory).await;
        let asked = runtime.compact_search(Arc::new(move || recording.load(Ordering::Acquire)));
        asked.unwrap().receive().await.unwrap();
        exec(
            &runtime,
            "INSERT INTO sessions (id,title) VALUES ('gone','zyzzyva'),('kept','roadmap')",
        )
        .await;
        runtime.sync_search().unwrap().receive().await.unwrap();
        exec(
            &runtime,
            "UPDATE sessions SET deleted_at='2026-01-01T00:00:00Z' WHERE id='gone'",
        )
        .await;
        runtime.sync_search().unwrap().receive().await.unwrap();
        assert!(has_deletes(&directory));
        (directory, runtime)
    }

    async fn start(directory: &tempfile::TempDir) -> RuntimeHandle {
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: directory.path().join("test.sqlite"),
        })
        .unwrap();
        ready.receive().await.unwrap();
        runtime
    }

    fn has_deletes(directory: &tempfile::TempDir) -> bool {
        let meta = directory
            .path()
            .join("vault")
            .join(DEFAULT_INDEX_PATH)
            .join("meta.json");
        let meta: Value = serde_json::from_slice(&std::fs::read(meta).unwrap()).unwrap();
        let segments = meta["segments"].as_array().unwrap();
        segments.iter().any(|segment| !segment["deletes"].is_null())
    }

    async fn merged(directory: &tempfile::TempDir) {
        tokio::time::timeout(RETRY_INTERVAL * 3, async {
            while has_deletes(directory) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("never merged");
    }

    #[tokio::test]
    async fn merge_waits_for_the_recording_to_end() {
        let recording = Arc::new(AtomicBool::new(true));
        let (directory, runtime) = with_removed_meeting(recording.clone()).await;
        // Longer than the indexer's own interval, so it has looked and left it.
        tokio::time::sleep(RETRY_INTERVAL + Duration::from_secs(1)).await;
        assert!(has_deletes(&directory), "merged during a recording");

        recording.store(false, Ordering::Release);
        merged(&directory).await;
        runtime.shutdown().await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_merge_waits_for_a_new_request() {
        use std::os::unix::fs::PermissionsExt;

        let recording = Arc::new(AtomicBool::new(true));
        let (directory, runtime) = with_removed_meeting(recording.clone()).await;
        let folder = directory.path().join("vault").join(DEFAULT_INDEX_PATH);
        let allow = |mode| {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        let files = || {
            let entries = std::fs::read_dir(&folder).unwrap();
            let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            names
        };
        let before = files();
        allow(0o500);
        recording.store(false, Ordering::Release);
        tokio::time::sleep(RETRY_INTERVAL * 2 + Duration::from_secs(1)).await;
        assert_eq!(files(), before);
        assert!(has_deletes(&directory));
        let request = SearchRequest {
            query: "roadmap".into(),
            collection: None,
            filters: Default::default(),
            limit: 5,
            options: Default::default(),
        };
        let found = runtime.search(request, Default::default()).unwrap();
        assert_eq!(found.receive().await.unwrap().hits.len(), 1);

        allow(0o700);
        tokio::time::sleep(RETRY_INTERVAL + Duration::from_secs(1)).await;
        assert!(has_deletes(&directory), "tried again without being asked");
        let asked = runtime.compact_search(Arc::new(|| false));
        asked.unwrap().receive().await.unwrap();
        merged(&directory).await;
        runtime.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn quitting_does_not_wait_for_a_running_merge() {
        let recording = Arc::new(AtomicBool::new(true));
        let (_directory, runtime) = with_removed_meeting(recording.clone()).await;
        let (entered, merging) = tokio::sync::oneshot::channel();
        // Kept to the end, so the merge stays open while the runtime shuts down.
        let (_release, held) = tokio::sync::oneshot::channel();
        let hooked = runtime.service(move |services| async move {
            services.search.test_hooks.lock().unwrap().in_merge = Some((entered, held));
            Ok(())
        });
        hooked.unwrap().receive().await.unwrap();
        recording.store(false, Ordering::Release);
        merging.await.unwrap();
        tokio::time::timeout(RETRY_INTERVAL, runtime.shutdown())
            .await
            .expect("quit waited for the merge")
            .unwrap();
    }
}
