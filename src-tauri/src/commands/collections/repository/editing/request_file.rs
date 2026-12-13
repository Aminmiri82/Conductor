use super::super::{
    cache, ensure_same_root, files::paths, input, remote_id, AppState, CommandError, StorageError,
};
use rusqlite::{Connection, OptionalExtension};
use std::{
    path::{Path, PathBuf},
    process::Command,
};
use tauri::State;

// A file belongs to a request group, whose path can survive a folder rename.
// The webview only supplies the app-side request ID, never a path to launch.
fn location(db: &Connection, request_id: &str) -> Result<PathBuf, StorageError> {
    let tx = db.unchecked_transaction()?;
    let (root, collection_id, parent): (String, String, Option<String>) = tx
        .query_row(
            "SELECT l.root, n.collection_id, n.parent_id
             FROM collection_nodes n JOIN repository_links l USING (collection_id)
             WHERE n.request_id = ?",
            [request_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| input("This request is not in a linked folder."))?;
    let folder = parent.as_deref().map(remote_id).unwrap_or_default();
    let missing = || input("Request file missing. Refresh from the folder and try again.");
    let (relative, _) = cache::request_group(&tx, &collection_id, folder)?.ok_or_else(missing)?;
    tx.commit()?;
    let root = Path::new(&root);
    ensure_same_root(root)?;
    let (file, _) = paths::existing_file(root, &relative)?.ok_or_else(missing)?;
    Ok(file)
}

#[tauri::command(async)]
#[specta::specta]
pub fn request_file_path(
    request_id: String,
    state: State<'_, AppState>,
) -> Result<PathBuf, CommandError> {
    let file = state
        .database
        .with_read_connection(|db| location(db, &request_id))?;
    // Strip verbatim path prefixes when Explorer can use an ordinary drive path.
    #[cfg(windows)]
    let file = PathBuf::from(tauri::utils::display_path(file));
    Ok(file)
}

#[tauri::command(async)]
#[specta::specta]
pub fn reveal_request_file(
    request_id: String,
    state: State<'_, AppState>,
) -> Result<(), CommandError> {
    let path = request_file_path(request_id, state)?;
    reveal(&path)
        .map_err(|error| CommandError::msg(format!("Could not reveal request file. {error}")))
}

#[cfg(target_os = "macos")]
fn reveal(file: &Path) -> std::io::Result<()> {
    checked(Command::new("/usr/bin/open").arg("-R").arg(file))
}

#[cfg(windows)]
fn reveal(file: &Path) -> std::io::Result<()> {
    Command::new("explorer.exe")
        .arg("/select,")
        .arg(file)
        .spawn()?;
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn reveal(file: &Path) -> std::io::Result<()> {
    // Desktop file managers can select the file through FileManager1.
    // On systems without that service, show its containing directory.
    let uri = tauri::Url::from_file_path(file)
        .map_err(|_| std::io::Error::other("Invalid request file path."))?;
    if checked(
        Command::new("dbus-send")
            .args([
                "--session",
                "--print-reply",
                "--reply-timeout=2000",
                "--dest=org.freedesktop.FileManager1",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1.ShowItems",
            ])
            .arg(format!("array:string:{}", uri.as_str().replace(',', "%2C")))
            .arg("string:"),
    )
    .is_ok()
    {
        return Ok(());
    }
    checked(Command::new("xdg-open").arg(file.parent().expect("group files have a parent")))
}

#[cfg(not(windows))]
fn checked(command: &mut Command) -> std::io::Result<()> {
    let output = command.output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::location;
    use crate::{
        commands::collections::repository::{connect, mutate, refresh_all, tests::Scratch},
        fixtures,
        storage::test_connection,
    };
    use std::fs;

    #[test]
    fn resolves_the_owning_group_even_when_its_filename_differs_from_the_folder() {
        let root = Scratch::new();
        let mut db = test_connection();
        let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
        let (top, nested) = mutate(&mut db, &id, |db| {
            let folder = fixtures::folder(db, &id, None);
            Ok((
                fixtures::request(db, &id, None),
                fixtures::request(db, &id, Some(&folder)),
            ))
        })
        .unwrap();
        let requests = root.0.join(".conductor/requests");
        let file = requests.join("api/accounts.json");
        fs::create_dir(requests.join("api")).unwrap();
        fs::rename(requests.join("folder.json"), &file).unwrap();
        refresh_all(&mut db).unwrap();

        assert_eq!(
            location(&db, &top.request_id).unwrap(),
            requests.join("root.json")
        );
        assert_eq!(location(&db, &nested.request_id).unwrap(), file);
        fs::remove_file(file).unwrap();
        assert!(location(&db, &nested.request_id).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_group_redirected_outside_the_linked_folder() {
        let root = Scratch::new();
        let mut db = test_connection();
        let id = connect(&mut db, &root.0, true, None).unwrap().collection_id;
        let request = mutate(&mut db, &id, |db| Ok(fixtures::request(db, &id, None))).unwrap();
        let path = root.0.join(".conductor/requests/root.json");
        let outside = root.0.join("other.json");
        fs::rename(&path, &outside).unwrap();
        std::os::unix::fs::symlink(outside, path).unwrap();
        assert!(location(&db, &request.request_id).is_err());
    }
}
