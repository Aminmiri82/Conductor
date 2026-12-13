use super::super::{input, StorageError};
use super::paths;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(in super::super) struct Edit {
    pub order: u8,
    pub path: String,
    pub old: Option<Vec<u8>>,
    pub next: Option<Vec<u8>>,
}

impl Edit {
    pub fn apply(&self, root: &Path) -> Result<(), StorageError> {
        paths::replace(root, &self.path, self.old.as_deref(), self.next.as_deref())
    }
}

pub(in super::super) fn apply_edits(
    root: &Path,
    edits: &[Edit],
    finish: impl FnOnce() -> Result<(), StorageError>,
) -> Result<(), StorageError> {
    let mut backups = Vec::new();
    let mut applied = 0;
    let result = (|| {
        // Make every group recoverable before changing the working copies.
        for (index, edit) in edits.iter().enumerate() {
            if edit.order == 0 && edit.next.is_none() {
                let backup = paths::backup_group(root, &edit.path)?;
                backups.push((index, backup));
            }
        }
        paths::sync_directories(
            root,
            backups.iter().map(|(index, _)| edits[*index].path.as_str()),
        )?;
        for (index, edit) in edits.iter().enumerate() {
            edit.apply(root)?;
            applied = index + 1;
            if applied < edits.len() {
                paths::sync_directories(root, [edit.path.as_str()])?;
            }
        }
        Ok::<_, StorageError>(())
    })();
    let installed = result.is_ok();
    let result = result.and_then(|()| {
        paths::sync_directories(root, edits.last().map(|edit| edit.path.as_str()))?;
        finish()
    });
    if let Err(error) = result {
        let mut message = error.to_string();
        let restored = restore(
            edits[..applied].iter().rev().map(|edit| (root, edit)),
            &mut message,
        );
        if !backups.is_empty() && (installed || !restored) {
            let paths = backups
                .iter()
                .map(|(_, backup)| backup.display().to_string())
                .collect::<Vec<_>>();
            message.push_str(&format!(
                "\nFiles can be recovered from:\n{}",
                paths.join("\n")
            ));
        } else {
            remove_backups(backups);
        }
        return Err(input(message));
    }
    remove_backups(backups);
    Ok(())
}

fn remove_backups(backups: Vec<(usize, PathBuf)>) {
    for (_, backup) in backups {
        let _ = fs::remove_file(backup);
    }
}

// A move restores its source before removing the destination. Never undo a
// file that another editor has since changed.
fn restore<'a>(edits: impl Iterator<Item = (&'a Path, &'a Edit)>, message: &mut String) -> bool {
    for (root, edit) in edits {
        let result = paths::replace(root, &edit.path, edit.next.as_deref(), edit.old.as_deref())
            .and_then(|()| paths::sync_directories(root, [edit.path.as_str()]));
        if let Err(failure) = result {
            message.push_str(&format!(
                "\nCould not undo the file changes. Refresh the folder before retrying. {failure}"
            ));
            return false;
        }
    }
    true
}

// Variable operations can span folders and discover later writes while
// reading earlier ones. Keep private bytes only in memory until SQLite commits.
#[derive(Default)]
pub(in super::super) struct Batch {
    installed: Vec<(PathBuf, Edit)>,
}

impl Batch {
    pub fn replace(
        &mut self,
        root: &Path,
        path: &str,
        old: Option<Vec<u8>>,
        next: Option<Vec<u8>>,
    ) -> Result<(), StorageError> {
        let edit = Edit {
            order: 1,
            path: path.into(),
            old,
            next,
        };
        edit.apply(root)?;
        self.installed.push((root.into(), edit));
        paths::sync_directories(root, [path])
    }
}

pub(in super::super) fn with_files<T>(
    operation: impl FnOnce(&mut Batch) -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    let mut batch = Batch::default();
    operation(&mut batch).map_err(|error| {
        if batch.installed.is_empty() {
            return error;
        }
        let mut message = error.to_string();
        restore(
            batch
                .installed
                .iter()
                .rev()
                .map(|(root, edit)| (root.as_path(), edit)),
            &mut message,
        );
        input(message)
    })
}
