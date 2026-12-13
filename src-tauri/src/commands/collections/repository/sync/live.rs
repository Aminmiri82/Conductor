//! Native events only invalidate a folder. The normal refresh still verifies
//! the files and owns the SQLite transaction and draft changes.
use super::super::{ensure_same_root, files::paths, AppState, CommandError};
use notify::{Config, RecommendedWatcher, RecursiveMode, Watcher};
use rusqlite::OptionalExtension;
use std::{path::Path, sync::Mutex, time::Duration};
use tauri::{async_runtime, State};
use tauri_specta::Event;
use tokio::sync::watch;

#[derive(Default)]
pub struct FolderWatch(Mutex<Option<async_runtime::JoinHandle<()>>>);

#[derive(Clone, serde::Serialize, serde::Deserialize, specta::Type, tauri_specta::Event)]
pub struct FolderChanged(pub String);

struct Observation {
    _watcher: RecommendedWatcher,
    // Any update requests a refresh. A true value also invalidates the
    // directory handle and must survive later events in the same burst.
    changes: watch::Receiver<bool>,
}

fn observe(root: &Path) -> Result<Observation, CommandError> {
    ensure_same_root(root)?;
    let path = root.join(".conductor");
    let (signal, changes) = watch::channel(false);
    let target = path.clone();
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<notify::Event>| {
            let reattach = match event {
                Ok(event) if !event.need_rescan() => {
                    if event.kind.is_access() || !event.paths.iter().any(|p| p.starts_with(&target))
                    {
                        return;
                    }
                    event.paths.contains(&target)
                }
                _ => true,
            };
            signal.send_modify(|pending| *pending |= reattach);
        },
        Config::default().with_follow_symlinks(false),
    )
    .map_err(CommandError::msg)?;

    if paths::real_directory(path.clone(), false)?.is_some() {
        match watcher.watch(&path, RecursiveMode::Recursive) {
            Ok(()) => {
                return Ok(Observation {
                    _watcher: watcher,
                    changes,
                })
            }
            Err(error) if path.try_exists()? => return Err(CommandError::msg(error)),
            Err(_) => {} // Removed while registering.
        }
    }

    // Only while .conductor is absent, observe its parent without descending
    // into the project. Close the gap if it returned during registration.
    watcher
        .watch(root, RecursiveMode::NonRecursive)
        .map_err(CommandError::msg)?;
    if paths::real_directory(path.clone(), false)?.is_some() {
        watcher
            .watch(&path, RecursiveMode::Recursive)
            .map_err(CommandError::msg)?;
        watcher.unwatch(root).map_err(CommandError::msg)?;
    }
    Ok(Observation {
        _watcher: watcher,
        changes,
    })
}

impl Observation {
    async fn run(mut self, root: &Path, emit: impl Fn() -> bool) {
        while self.changes.changed().await.is_ok() {
            // Fixed window bounds latency under continuous writes. No idle timer.
            tokio::time::sleep(Duration::from_millis(50)).await;
            let reattach = *self.changes.borrow_and_update();
            if reattach {
                // Release invalidated handles before reopening the same path.
                drop(self);
                let Ok(next) = observe(root) else {
                    emit();
                    return;
                };
                self = next;
            }
            if !emit() {
                return;
            }
        }
    }
}

#[tauri::command(async)]
#[specta::specta]
pub fn watch_folder(
    collection_id: Option<String>,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    watch: State<'_, FolderWatch>,
) -> Result<(), CommandError> {
    let mut active = watch.0.lock().map_err(CommandError::msg)?;
    if let Some(previous) = active.take() {
        previous.abort();
    }
    let Some(id) = collection_id else {
        return Ok(());
    };
    let root: Option<String> = state.database.with_read_connection(|db| {
        Ok(db
            .query_row(
                "SELECT root FROM repository_links WHERE collection_id=?",
                [&id],
                |row| row.get(0),
            )
            .optional()?)
    })?;
    let Some(root) = root else { return Ok(()) };
    let observation = observe(Path::new(&root))?;
    *active = Some(async_runtime::spawn(async move {
        observation
            .run(Path::new(&root), || {
                FolderChanged(id.clone()).emit(&app).is_ok()
            })
            .await;
    }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn observes_an_atomic_editor_save_inside_a_nested_folder() {
        let root = crate::commands::collections::repository::tests::Scratch::new();
        let folder = root.0.join(".conductor/requests/users");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("list.json");
        fs::write(&file, "{}").unwrap();
        let temp = root.0.join("save.tmp");
        fs::write(&temp, r#"{"requests":{}}"#).unwrap();
        let mut observation = observe(&root.0).unwrap();
        fs::rename(temp, file).unwrap();
        async_runtime::block_on(async {
            tokio::time::timeout(Duration::from_secs(5), observation.changes.changed())
                .await
                .unwrap()
                .unwrap();
        });
    }
}
