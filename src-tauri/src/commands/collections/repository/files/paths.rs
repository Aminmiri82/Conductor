//! Portable filenames, directory traversal and atomic replacements.
use super::super::{input as invalid, values};
use super::{MAX_FOLDERS, MAX_FOLDER_DEPTH};
use crate::storage::StorageError;
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(in super::super) const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_READABLE_PATH: usize = 160;

pub(super) fn placeholder_key(key: &str, placeholder: &str) -> bool {
    key == placeholder
        || key
            .strip_prefix(placeholder)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|suffix| {
                (!suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit()))
                    || Uuid::parse_str(suffix).is_ok()
            })
}

pub(in super::super) fn placeholder_group(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".json")
        .is_some_and(|stem| placeholder_key(stem, "new-folder"))
}

pub(in super::super) fn slug(name: &str) -> String {
    let mut slug = String::new();
    for word in name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.extend(
            word.bytes()
                .take(48 - slug.len())
                .map(|byte| char::from(byte.to_ascii_lowercase())),
        );
        if slug.len() == 48 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "item".into()
    } else {
        slug.into()
    }
}

#[derive(Default)]
pub(in super::super) struct Slugs {
    occupied: HashSet<String>,
    suffixes: HashMap<String, usize>,
}

impl Slugs {
    pub fn reserve(&mut self, key: &str) {
        self.occupied.insert(key.to_ascii_lowercase());
    }

    pub fn claim(&mut self, prefix: &str, name: &str) -> String {
        let slug = slug(name);
        let base = format!("{prefix}{slug}");
        if (prefix.is_empty() || !reserved_device_name(&slug)) && self.occupied.insert(base.clone())
        {
            return base;
        }
        self.claim_suffix(base)
    }

    pub fn keep_key(&mut self, key: &str) -> String {
        if self.occupied.insert(key.to_owned()) {
            return key.to_owned();
        }
        self.claim_suffix(key.to_owned())
    }

    fn claim_suffix(&mut self, base: String) -> String {
        let number = self.suffixes.entry(base.clone()).or_insert(2);
        loop {
            let candidate = format!("{base}-{number}");
            *number += 1;
            if self.occupied.insert(candidate.clone()) {
                return candidate;
            }
        }
    }

    pub fn file(&mut self, directory: &str, name: &str) -> String {
        format!("{}.json", self.claim(&format!("{directory}/"), name))
    }
}

pub(in super::super) fn can_nest_in(directory: &str) -> bool {
    // Leave room for a 48-byte slug, a collision suffix, and the extension.
    directory.len() <= MAX_READABLE_PATH - 64 && directory.split('/').all(portable_stem)
}

pub(in super::super) fn validate_readable_path(path: &str) -> Result<(), StorageError> {
    if path.len() > MAX_READABLE_PATH
        || !path
            .strip_suffix(".json")
            .is_some_and(|stem| stem.split('/').all(portable_stem))
    {
        return Err(invalid(format!(
            "{path} must use a short lowercase slug for each directory and JSON filename"
        )));
    }
    Ok(())
}

pub(in super::super) fn list(root: &Path, subdir: &str) -> Result<Vec<String>, StorageError> {
    let Some(path) = directory(root, subdir, false)? else {
        return Ok(Vec::new());
    };
    let mut paths = Vec::new();
    list_files(&path, subdir, 0, &mut 0, &mut paths)?;
    paths.sort_unstable();
    Ok(paths)
}

fn list_files(
    path: &Path,
    relative: &str,
    depth: usize,
    directories: &mut usize,
    paths: &mut Vec<String>,
) -> Result<(), StorageError> {
    for entry in fs::read_dir(path).map_err(|error| io_error(path, error))? {
        let entry = entry.map_err(|error| io_error(path, error))?;
        if let Some(name) = entry.file_name().to_str() {
            if name.ends_with(".json")
                || (Path::new(name)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
            {
                paths.push(format!("{relative}/{name}"));
                if paths.len() > MAX_FOLDERS + 2 {
                    return Err(invalid("folder has too many JSON files"));
                }
            } else if relative == "requests" || relative.starts_with("requests/") {
                let child = entry.path();
                let Some(meta) = metadata(&child)? else {
                    continue;
                };
                if is_link(&meta) || (meta.is_dir() && !portable_stem(name)) {
                    paths.push(format!("{relative}/{name}"));
                    continue;
                }
                if meta.is_dir() {
                    *directories += 1;
                    if depth >= MAX_FOLDER_DEPTH - 1 || *directories > MAX_FOLDERS {
                        return Err(invalid("too many nested request directories"));
                    }
                    list_files(
                        &child,
                        &format!("{relative}/{name}"),
                        depth + 1,
                        directories,
                        paths,
                    )?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    pub(in super::super) static FILE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    #[cfg(unix)]
    pub(in super::super) static FAIL_DIRECTORY_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(in super::super) fn existing_file(
    root: &Path,
    relative: &str,
) -> Result<Option<(PathBuf, Metadata)>, StorageError> {
    let Some(path) = file_path(root, relative, false)? else {
        return Ok(None);
    };
    let Some(metadata) = metadata(&path)? else {
        return Ok(None);
    };
    if !metadata.is_file() || is_link(&metadata) {
        return Err(invalid(format!(
            "{} must be a regular file",
            path.display()
        )));
    }
    Ok(Some((path, metadata)))
}

pub(in super::super) fn read(root: &Path, relative: &str) -> Result<Option<Vec<u8>>, StorageError> {
    let Some((path, metadata)) = existing_file(root, relative)? else {
        return Ok(None);
    };
    if metadata.len() > MAX_FILE_BYTES {
        return Err(invalid(format!("{} is larger than 16 MiB", path.display())));
    }
    let file = File::open(&path).map_err(|error| io_error(&path, error))?;
    #[cfg(test)]
    FILE_READS.with(|reads| reads.set(reads.get() + 1));
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&path, error))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(invalid(format!("{} is larger than 16 MiB", path.display())));
    }
    Ok(Some(bytes))
}

pub(in super::super) fn replace(
    root: &Path,
    relative: &str,
    expected: Option<&[u8]>,
    next: Option<&[u8]>,
) -> Result<(), StorageError> {
    let check = || {
        if read(root, relative)?.as_deref() != expected {
            return Err(invalid(format!(
                "{relative} changed on disk. Refresh and try again."
            )));
        }
        Ok(())
    };
    if next == expected {
        return check();
    }
    let path = file_path(root, relative, next.is_some())?
        .ok_or_else(|| invalid(format!("the directory for {relative} is missing")))?;
    let Some(bytes) = next else {
        check()?;
        return fs::remove_file(&path).map_err(|error| io_error(&path, error));
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(invalid(format!("{relative} is larger than 16 MiB")));
    }

    let local = private_filename(relative);
    let prefix = if local { ".local.json-" } else { ".conductor-" };
    let temporary_name = format!("{prefix}{}.tmp", Uuid::new_v4());
    let parent = path.parent().expect("repository files have a parent");
    let directories = if local {
        values::check_private(root, &[relative, temporary_name.as_str()])?;
        values::staging_directories(root)?
    } else {
        vec![parent.to_path_buf()]
    };
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if local {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut last_error = None;
    for directory in directories {
        let temporary = directory.join(&temporary_name);
        let mut file = match options.open(&temporary) {
            Ok(file) => file,
            Err(error) => {
                last_error = Some(io_error(&temporary, error));
                continue;
            }
        };
        let written = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        let result = (|| {
            written.map_err(|error| io_error(&temporary, error))?;
            if local {
                values::check_private(root, &[relative, temporary_name.as_str()])?;
            }
            check()?;
            // The first install must not overwrite a file created after check.
            let installed = if expected.is_none() {
                fs::hard_link(&temporary, &path)
            } else {
                fs::rename(&temporary, &path)
            };
            match installed {
                Err(error) if local && error.kind() == io::ErrorKind::CrossesDevices => {
                    Ok(Some(io_error(&path, error)))
                }
                result => result
                    .map(|()| None)
                    .map_err(|error| io_error(&path, error)),
            }
        })();
        let _ = fs::remove_file(temporary);
        if let Some(cross_device) = result? {
            last_error = Some(cross_device);
        } else {
            return Ok(());
        }
    }
    Err(if local {
        invalid(format!(
            "Cannot safely save private values on this drive.{}",
            last_error.map_or_else(String::new, |error| format!(" {error}"))
        ))
    } else {
        last_error.expect("shared files stage in their own directory")
    })
}

pub(in super::super) fn backup_group(root: &Path, relative: &str) -> Result<PathBuf, StorageError> {
    let path = file_path(root, relative, false)?
        .ok_or_else(|| invalid(format!("the directory for {relative} is missing")))?;
    let name = path
        .file_name()
        .expect("group path has a name")
        .to_string_lossy();
    let backup = path.with_file_name(format!(".{name}.conductor-deleted-{}.tmp", Uuid::new_v4()));
    fs::hard_link(&path, &backup).map_err(|error| io_error(&path, error))?;
    Ok(backup)
}

pub(in super::super) fn sync_directories<'a>(
    root: &Path,
    paths: impl IntoIterator<Item = &'a str>,
) -> Result<(), StorageError> {
    #[cfg(unix)]
    {
        let mut synced = HashSet::new();
        for path in paths {
            for directory in root.join(".conductor").join(path).ancestors().skip(1) {
                if !synced.insert(directory.to_owned()) {
                    break;
                }
                #[cfg(test)]
                if FAIL_DIRECTORY_SYNC.replace(false) {
                    return Err(io_error(
                        directory,
                        io::Error::other("simulated directory sync failure"),
                    ));
                }
                File::open(directory)
                    .and_then(|file| file.sync_all())
                    .map_err(|error| io_error(directory, error))?;
                if directory == root {
                    break;
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (root, paths);
    Ok(())
}

pub(in super::super) fn private_filename(path: &str) -> bool {
    path == values::LOCAL
        || path
            .strip_prefix("variables/environments/")
            .and_then(|name| name.strip_suffix(".local.json"))
            .is_some_and(portable_stem)
}

fn file_path(root: &Path, relative: &str, create: bool) -> Result<Option<PathBuf>, StorageError> {
    if matches!(relative, "collection.json" | values::IGNORE) {
        return Ok(real_directory(root.join(".conductor"), false)?.map(|path| path.join(relative)));
    }
    if let Some((dir, name)) = relative.rsplit_once('/') {
        if matches!(relative, values::LOCAL | values::COLLECTION)
            || (dir == "variables/environments"
                && (private_filename(relative)
                    || name.strip_suffix(".json").is_some_and(portable_stem)))
        {
            return Ok(directory(root, dir, create)?.map(|path| path.join(name)));
        }
    }
    let (subdir, remainder) = relative
        .split_once('/')
        .ok_or_else(|| invalid("invalid collection file path"))?;
    let (nested, name) = remainder.rsplit_once('/').unwrap_or(("", remainder));
    if !name.ends_with(".json")
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || reserved_device_name(name)
    {
        return Err(invalid("invalid collection filename"));
    }
    let parents = nested.split('/').filter(|_| !nested.is_empty());
    if (remainder.contains('/') && (nested.is_empty() || subdir != "requests"))
        || parents.clone().count() >= MAX_FOLDER_DEPTH
        || !parents.clone().all(portable_stem)
    {
        return Err(invalid("invalid request directory"));
    }
    let Some(mut path) = directory(root, subdir, create)? else {
        return Ok(None);
    };
    for parent in parents {
        let Some(child) = real_directory(path.join(parent), create)? else {
            return Ok(None);
        };
        path = child;
    }
    Ok(Some(path.join(name)))
}

pub(in super::super) fn slug_key(key: &str) -> bool {
    key.split('-').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    })
}

fn portable_stem(name: &str) -> bool {
    slug_key(name) && !reserved_device_name(name)
}

fn reserved_device_name(name: &str) -> bool {
    let stem = name
        .split_once('.')
        .map_or(name, |(stem, _)| stem)
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "AUX" | "CON" | "CONIN$" | "CONOUT$" | "NUL" | "PRN"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn directory(root: &Path, subdir: &str, create: bool) -> Result<Option<PathBuf>, StorageError> {
    if !matches!(
        subdir,
        "requests" | "variables/collection" | "variables/environments"
    ) {
        return Err(invalid("invalid collection subdirectory"));
    }
    let Some(root) = real_directory(root.join(".conductor"), false)? else {
        return Ok(None);
    };
    let mut directory = root;
    for component in subdir.split('/') {
        let Some(child) = real_directory(directory.join(component), create)? else {
            return Ok(None);
        };
        directory = child;
    }
    Ok(Some(directory))
}

pub(in super::super) fn real_directory(
    path: PathBuf,
    create: bool,
) -> Result<Option<PathBuf>, StorageError> {
    let mut current = metadata(&path)?;
    if current.is_none() && create {
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(io_error(&path, error)),
        }
        current = metadata(&path)?;
    }
    match current {
        Some(metadata) if metadata.is_dir() && !is_link(&metadata) => Ok(Some(path)),
        Some(_) => Err(invalid(format!(
            "{} must be a real directory",
            path.display()
        ))),
        None => Ok(None),
    }
}

fn metadata(path: &Path) -> Result<Option<Metadata>, StorageError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(path, error)),
    }
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Directory junctions and other reparse points can redirect I/O too.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn io_error(path: &Path, error: io::Error) -> StorageError {
    invalid(format!("{}: {error}", path.display()))
}
