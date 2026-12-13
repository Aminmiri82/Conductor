//! Metadata-only fast path shared by focus, native notifications and writers.
use super::super::{
    cache::MANIFEST,
    ensure_same_root,
    files::{paths, writes::Edit},
    input, io, values, Issue, IssueKind, StorageError, WatchState,
};
use std::{
    collections::BTreeMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
};

pub(in super::super) struct Snapshot {
    pub files: BTreeMap<String, u64>,
    local_bytes: u64,
}

impl Snapshot {
    pub fn read(root: &Path) -> Result<Self, StorageError> {
        ensure_same_root(root)?;
        let mut files = BTreeMap::new();
        let mut local_bytes = 0;
        let mut stamp = |path: &str| -> Result<Option<u64>, StorageError> {
            Ok(file_metadata(root, path)?.map(|(stamp, len)| {
                if paths::private_filename(path) {
                    local_bytes += len;
                }
                stamp
            }))
        };
        for path in std::iter::once(MANIFEST.to_string())
            .chain(paths::list(root, "requests")?)
            .chain(paths::list(root, "variables/environments")?)
        {
            if path != MANIFEST
                && !paths::private_filename(&path)
                && paths::validate_readable_path(&path).is_err()
            {
                files.insert(path, 0);
                continue;
            }
            let metadata = stamp(&path)?
                .ok_or_else(|| input("A collection file disappeared. Refresh again."))?;
            files.insert(path, metadata);
        }
        for path in [values::COLLECTION, values::LOCAL, values::IGNORE] {
            if let Some(stamp) = stamp(path)? {
                files.insert(path.into(), stamp);
            }
        }
        Ok(Self { files, local_bytes })
    }

    pub fn check_private(&self, root: &Path, issues: &mut Vec<Issue>) {
        let names: Vec<_> = self
            .files
            .keys()
            .filter(|p| paths::private_filename(p))
            .map(String::as_str)
            .collect();
        if !names.is_empty() {
            if let Err(error) = values::check_private(root, &names) {
                issues.push(error.to_string().into());
            }
        }
    }

    pub fn shared(&self) -> impl Iterator<Item = (&String, &u64)> {
        self.files
            .iter()
            .filter(|(path, _)| !paths::private_filename(path) && path.as_str() != values::IGNORE)
    }

    pub fn contents(&self) -> impl Iterator<Item = (&String, &u64)> {
        self.files
            .iter()
            .filter(|(path, _)| path.as_str() != values::IGNORE)
    }

    pub fn stamp(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.files.hash(&mut hasher);
        hasher.finish()
    }

    // Keep local stamps separate so one verified write can advance its own
    // entry without acknowledging unrelated changes in the checkout.
    fn public_files(&self) -> impl Iterator<Item = (&String, &u64)> {
        self.files
            .iter()
            .filter(|(p, _)| !paths::private_filename(p))
    }

    // Only an edit in place is unambiguous. Added, removed or renamed files
    // can represent a move, a branch switch or a change of environment identity.
    pub fn single_edit(&self, before: &WatchState) -> Option<&str> {
        if self.local_bytes > paths::MAX_FILE_BYTES
            || self.files.len()
                != before.shared.len() + before.private.len() + usize::from(before.local.is_some())
        {
            return None;
        }
        let mut changed = None;
        for (path, stamp) in &self.files {
            let previous = if path == values::LOCAL {
                before.local.as_ref()
            } else {
                before.shared.get(path).or_else(|| before.private.get(path))
            }?;
            if stamp != previous && changed.replace(path.as_str()).is_some() {
                return None;
            }
        }
        changed
    }

    fn private(&self) -> impl Iterator<Item = (&String, &u64)> {
        self.files
            .iter()
            .filter(|(p, _)| p.as_str() != values::LOCAL && paths::private_filename(p))
    }

    pub fn matches(&self, state: Option<&WatchState>) -> bool {
        state.is_some_and(|state| {
            self.public_files().eq(&state.shared)
                && state.local == self.files.get(values::LOCAL).copied()
                && self.private().eq(&state.private)
        })
    }

    pub fn encode(&self, issues: Vec<IssueKind>) -> Result<String, StorageError> {
        Ok(serde_json::to_string(&WatchState {
            shared: self.public_files().map(|(p, s)| (p.clone(), *s)).collect(),
            local_bytes: self.local_bytes,
            local: self.files.get(values::LOCAL).copied(),
            private: self.private().map(|(p, s)| (p.clone(), *s)).collect(),
            issues,
        })?)
    }

    pub fn matches_before(&self, root: &Path, edits: &[Edit]) -> bool {
        edits.iter().all(|edit| {
            file_stamp(root, &edit.path).ok() == Some(self.files.get(&edit.path).copied())
        })
    }

    pub fn after_edit(mut self, root: &Path, edits: &[Edit]) -> Option<Self> {
        for edit in edits {
            if paths::private_filename(&edit.path) {
                return None;
            }
            let stamp = file_stamp(root, &edit.path).ok()?;
            if paths::read(root, &edit.path).ok()?.as_deref() != edit.next.as_deref()
                || file_stamp(root, &edit.path).ok()? != stamp
            {
                return None;
            }
            if let Some(stamp) = stamp {
                self.files.insert(edit.path.clone(), stamp);
            } else {
                self.files.remove(&edit.path);
            }
        }
        Some(self)
    }
}

pub(in super::super) fn file_stamp(root: &Path, path: &str) -> Result<Option<u64>, StorageError> {
    Ok(file_metadata(root, path)?.map(|(stamp, _)| stamp))
}

pub(in super::super) fn file_metadata(
    root: &Path,
    path: &str,
) -> Result<Option<(u64, u64)>, StorageError> {
    let metadata = match fs::symlink_metadata(root.join(".conductor").join(path)) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io(error)),
    };
    let mut hasher = DefaultHasher::new();
    metadata.len().hash(&mut hasher);
    metadata.modified().map_err(io)?.hash(&mut hasher);
    metadata.file_type().hash(&mut hasher);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.ino().hash(&mut hasher);
        metadata.ctime().hash(&mut hasher);
        metadata.ctime_nsec().hash(&mut hasher);
    }
    Ok(Some((hasher.finish(), metadata.len())))
}
