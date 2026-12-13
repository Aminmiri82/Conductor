use super::super::{files::paths, input};
use super::IGNORE;
use crate::storage::StorageError;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const IGNORE_RULES: [&str; 4] = [
    "*.local.json",
    ".local.json-*.tmp",
    ".conductor-*.tmp",
    ".*.conductor-deleted-*.tmp",
];

pub(in super::super) fn ensure_ignore(root: &Path) -> Result<(), StorageError> {
    let before = paths::read(root, IGNORE)?;
    let bytes = before.as_deref().unwrap_or_default();
    let text =
        std::str::from_utf8(bytes).map_err(|_| input(".conductor/.gitignore is not UTF-8."))?;
    let mut after = text.to_owned();
    for rule in IGNORE_RULES {
        if text.lines().any(|line| line == rule) {
            continue;
        }
        if !after.is_empty() && !after.ends_with('\n') {
            after.push('\n');
        }
        after.push_str(rule);
        after.push('\n');
    }
    if after != text {
        paths::replace(root, IGNORE, before.as_deref(), Some(after.as_bytes()))?;
        paths::sync_directories(root, [IGNORE])?;
    }
    Ok(())
}

fn git(root: &Path, arguments: &[&str]) -> std::io::Result<Output> {
    Command::new("git")
        .current_dir(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(arguments)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .output()
}

pub(in super::super) fn check_private(root: &Path, names: &[&str]) -> Result<(), StorageError> {
    // A nested checkout can track private files independently of its parent.
    for dir in [
        "variables",
        "variables/environments",
        "variables/collection",
    ] {
        if names.iter().any(|name| name.starts_with(dir))
            && root
                .join(".conductor")
                .join(dir)
                .join(".git")
                .try_exists()
                .map_err(|_| private_error())?
        {
            return Err(private_error());
        }
    }
    match fs::symlink_metadata(root.join(".conductor/.git")) {
        Ok(_) => {
            return Err(input(
                "Cannot write private values because .conductor is itself a Git checkout.",
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(private_error()),
    }
    let paths: Vec<_> = names
        .iter()
        .map(|name| format!(".conductor/{name}"))
        .collect();
    let path_args = paths.iter().map(String::as_str);
    if inside_git(root)? {
        let tracked_paths: Vec<_> = paths
            .iter()
            .map(|path| format!(":(icase,literal){path}"))
            .collect();
        let args: Vec<_> = ["ls-files", "--"]
            .into_iter()
            .chain(tracked_paths.iter().map(String::as_str))
            .collect();
        let tracked = git(root, &args).map_err(|_| private_error())?;
        if !tracked.status.success() || !tracked.stdout.is_empty() {
            return Err(private_error());
        }

        let args: Vec<_> = ["check-ignore", "--"]
            .into_iter()
            .chain(path_args)
            .collect();
        let ignored = git(root, &args).map_err(|_| private_error())?;
        if ignored.status.success()
            && paths.iter().all(|path| {
                ignored
                    .stdout
                    .split(|&byte| byte == b'\n')
                    .any(|line| line == path.as_bytes())
            })
        {
            return Ok(());
        }
        return Err(private_error());
    }

    // In a plain directory, recognize our own rules so an initialization
    // later still ignores these files.
    let ignore = paths::read(root, IGNORE)?.ok_or_else(private_error)?;
    let ignore = std::str::from_utf8(&ignore).map_err(|_| private_error())?;
    let final_rules = ignore
        .lines()
        .rev()
        .take_while(|line| !line.starts_with('!'));
    if IGNORE_RULES
        .into_iter()
        .all(|rule| final_rules.clone().any(|line| line == rule))
    {
        Ok(())
    } else {
        // Without Git, only the final unconditional rules establish that
        // a preceding negation or wildcard cannot expose the file.
        Err(private_error())
    }
}

fn inside_git(root: &Path) -> Result<bool, StorageError> {
    for ancestor in root.ancestors() {
        match fs::symlink_metadata(ancestor.join(".git")) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(private_error()),
        }
    }
    Ok(false)
}

pub(in super::super) fn staging_directories(root: &Path) -> Result<Vec<PathBuf>, StorageError> {
    let git_path = |argument| -> Result<PathBuf, StorageError> {
        let result = git(root, &["rev-parse", argument]).map_err(|_| private_error())?;
        if !result.status.success() {
            return Err(private_error());
        }
        let path = std::str::from_utf8(&result.stdout).map_err(|_| private_error())?;
        let path = path.strip_suffix('\n').ok_or_else(private_error)?;
        fs::canonicalize(path).map_err(|_| private_error())
    };
    let mut directories = Vec::new();
    let worktree = if inside_git(root)? {
        let worktree = git_path("--show-toplevel")?;
        let metadata = git_path("--absolute-git-dir")?;
        // A configured Git dir inside a tracked subdirectory is unsafe.
        // The standard .git and linked-worktree metadata are excluded by Git.
        if metadata == worktree.join(".git")
            || (!metadata.starts_with(&worktree)
                && (metadata.components().any(|part| part.as_os_str() == ".git")
                    || !inside_git(&metadata)?))
        {
            directories.push(metadata);
        }
        worktree
    } else {
        root.to_path_buf()
    };
    let temp = fs::canonicalize(std::env::temp_dir()).ok();
    for candidate in worktree.parent().into_iter().chain(temp.as_deref()) {
        if !candidate.starts_with(&worktree)
            && !inside_git(candidate)?
            && !directories.iter().any(|existing| existing == candidate)
        {
            directories.push(candidate.to_path_buf());
        }
    }
    Ok(directories)
}

fn private_error() -> StorageError {
    input("*.local.json files and their temporary copies must be ignored by Git and untracked.")
}

#[cfg(test)]
mod tests {
    use super::{super::LOCAL, *};

    #[test]
    fn configured_git_metadata_inside_the_worktree_is_not_used_for_private_staging() {
        let root = crate::commands::collections::repository::tests::Scratch::new();
        let metadata = root.0.join("tracked-metadata");
        assert!(git(
            &root.0,
            &[
                "init",
                "--quiet",
                "--separate-git-dir",
                metadata.to_str().unwrap()
            ]
        )
        .unwrap()
        .status
        .success());

        let candidates = staging_directories(&root.0).unwrap();
        assert!(!candidates.is_empty());
        assert!(candidates.iter().all(|path| !path.starts_with(&root.0)));
    }

    #[test]
    fn git_ignores_private_values_and_refuses_an_explicit_unignore() {
        let root =
            std::env::temp_dir().join(format!("conductor-git-ignore-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join(".conductor")).unwrap();
        let result = (|| {
            assert!(git(&root, &["init", "--quiet"]).unwrap().status.success());
            ensure_ignore(&root)?;
            let local_path = root.join(".conductor").join(LOCAL);
            let ignore_path = root.join(".conductor/.gitignore");
            let before = br#"{"collection":{"token":"fixture-token"}}"#;
            paths::replace(&root, LOCAL, None, Some(before))?;
            let status = git(
                &root,
                &["status", "--short", "--ignored", "--untracked-files=all"],
            )
            .unwrap();
            assert!(status.status.success());
            assert!(String::from_utf8_lossy(&status.stdout)
                .contains("!! .conductor/variables/collection/collection.local.json"));

            let mut rules = fs::read(&ignore_path).unwrap();
            rules.extend_from_slice(b"!*.local.json\n");
            fs::write(&ignore_path, rules).unwrap();
            let error = paths::replace(&root, LOCAL, Some(before), Some(b"{}")).unwrap_err();
            assert!(error.to_string().contains("ignored by Git and untracked"));
            assert_eq!(fs::read(local_path).unwrap(), before);
            Ok::<_, StorageError>(())
        })();
        fs::remove_dir_all(root).unwrap();
        result.unwrap();
    }
}
