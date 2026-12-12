//! On-demand updates. Existing installs and native builds read the same
//! latest.json and trust the same Minisign public key.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use reqwest::{Client, Url};
use semver::Version;
use serde::Deserialize;
use std::{collections::HashMap, path::Path, process::Command, time::Duration};
use tokio::io::AsyncWriteExt;

const ISOLATED: bool = cfg!(any(test, feature = "agent", feature = "perf-harness"));
const RELEASE: &str =
    "https://github.com/Aminmiri82/Conductor/releases/latest/download/latest.json";
const FIXTURE: &str = "http://127.0.0.1:18765/latest.json";
const PUBLIC_KEY: &str = include_str!("../updater.pub");

#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    notes: String,
    platforms: HashMap<String, Artifact>,
}

#[derive(Clone, Deserialize)]
struct Artifact {
    url: String,
    signature: String,
}

#[derive(Clone)]
pub struct Update {
    pub version: String,
    pub notes: String,
    artifact: Artifact,
    platform: &'static str,
}

fn platform() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok("darwin-aarch64-app"),
        ("windows", "x86_64") => Ok("windows-x86_64-nsis"),
        ("linux", "x86_64") if std::env::var_os("APPIMAGE").is_some() => {
            Ok("linux-x86_64-appimage")
        }
        ("linux", "x86_64") => Ok("linux-x86_64-deb"),
        _ => anyhow::bail!("No update channel for this platform"),
    }
}

fn client() -> Result<Client> {
    let client = Client::builder()
        .user_agent(concat!("Conductor/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(180));
    Ok(if ISOLATED {
        client
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
    } else {
        client.https_only(true)
    }
    .build()?)
}

fn select(mut manifest: Manifest, platform: &'static str) -> Result<Option<Update>> {
    let version = Version::parse(manifest.version.trim_start_matches('v'))?;
    if version <= Version::parse(env!("CARGO_PKG_VERSION"))? {
        return Ok(None);
    }
    let artifact = manifest
        .platforms
        .remove(platform)
        .with_context(|| format!("Release has no {platform} installer"))?;
    Ok(Some(Update {
        version: version.to_string(),
        notes: manifest.notes,
        artifact,
        platform,
    }))
}

pub async fn check() -> Result<Option<Update>> {
    let mut response = client()?
        .get(if ISOLATED { FIXTURE } else { RELEASE })
        .send()
        .await?
        .error_for_status()?;
    if response.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 1024 * 1024,
            "Update manifest is too large"
        );
        bytes.extend_from_slice(&chunk);
    }
    select(serde_json::from_slice(&bytes)?, platform()?)
}

fn download_url(value: &str, isolated: bool) -> Result<Url> {
    let url = Url::parse(value)?;
    if isolated {
        ensure!(
            url.origin() == Url::parse(FIXTURE)?.origin(),
            "Updates in this build must use the local fixture server"
        );
    } else {
        ensure!(
            url.scheme() == "https"
                && url.host_str() == Some("api.github.com")
                && url
                    .path()
                    .starts_with("/repos/Aminmiri82/Conductor/releases/assets/"),
            "Unexpected update source"
        );
    }
    Ok(url)
}

// The manifest itself is unsigned. Only the authenticated trusted comment
// commits the payload to the advertised version and installer type.
fn check_identity(comment: &str, version: &str, platform: &str) -> Result<()> {
    let field = |key: &str| {
        comment
            .split('\t')
            .find_map(|field| field.strip_prefix(key))
    };
    ensure!(
        field("version:") == Some(version),
        "Update version does not match the signature"
    );
    ensure!(
        field("platform:") == Some(platform),
        "Update platform does not match the signature"
    );
    Ok(())
}

async fn verify_to_file(
    update: &Update,
    key: &PublicKey,
    mut response: reqwest::Response,
    package: &Path,
) -> Result<()> {
    let signature = Signature::decode(std::str::from_utf8(
        &STANDARD.decode(update.artifact.signature.trim())?,
    )?)?;
    let mut verifier = key.verify_stream(&signature)?;
    let mut file = tokio::fs::File::create(&package).await?;
    let mut total = 0;
    while let Some(chunk) = response.chunk().await? {
        total += chunk.len();
        ensure!(
            total <= 512 * 1024 * 1024,
            "Update exceeds the download limit"
        );
        verifier.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);
    verifier.finalize().context("Invalid update signature")?;
    check_identity(
        signature.trusted_comment(),
        &update.version,
        update.platform,
    )
}

pub async fn install(update: Update) -> Result<String> {
    let url = download_url(&update.artifact.url, ISOLATED)?;
    let key = PublicKey::decode(PUBLIC_KEY)?;
    let response = client()?
        .get(url)
        .header(reqwest::header::ACCEPT, "application/octet-stream")
        .send()
        .await?
        .error_for_status()?;
    let work = tempfile::tempdir()?;
    let package = work
        .path()
        .join(if cfg!(windows) { "setup.exe" } else { "update" });
    verify_to_file(&update, &key, response, &package).await?;
    if ISOLATED {
        return Ok("Signature verified. Isolated builds never install updates.".into());
    }
    tokio::task::spawn_blocking(move || apply(&package, work)).await?
}

#[cfg(target_os = "macos")]
fn apply(package: &Path, _work: tempfile::TempDir) -> Result<String> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let exe = std::env::current_exe()?;
    let app = exe
        .ancestors()
        .nth(3)
        .filter(|dir| {
            dir.extension().is_some_and(|ext| ext == "app")
                && dir.join("Contents/MacOS/conductor") == exe
        })
        .context("Run Conductor from its installed .app to update")?;
    let parent = app.parent().context("Missing application directory")?;
    let stage =
        tempfile::tempdir_in(parent).context("The application directory is not writable")?;
    ensure!(
        Command::new("/usr/bin/tar")
            .arg("-xzf")
            .arg(package)
            .arg("-C")
            .arg(stage.path())
            .status()?
            .success(),
        "Could not unpack the update"
    );
    let replacement = stage.path().join("Conductor.app");
    ensure!(
        replacement.join("Contents/MacOS/conductor").is_file()
            && Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(&replacement)
                .status()?
                .success(),
        "The update is not a valid Conductor bundle"
    );
    let current = CString::new(app.as_os_str().as_bytes())?;
    let next = CString::new(replacement.as_os_str().as_bytes())?;
    // SAFETY: both distinct, NUL-terminated paths stay alive for the call.
    // Atomic exchange leaves the running bundle in place on failure.
    if unsafe { libc::renamex_np(current.as_ptr(), next.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(std::io::Error::last_os_error()).context("Could not replace the application");
    }
    Ok("Updated. Quit and reopen Conductor to use the new version.".into())
}

#[cfg(target_os = "linux")]
fn apply(package: &Path, _work: tempfile::TempDir) -> Result<String> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(image) = std::env::var_os("APPIMAGE") {
        let image = Path::new(&image);
        ensure!(
            image.is_absolute() && image.is_file(),
            "Cannot locate the installed AppImage"
        );
        let next =
            tempfile::NamedTempFile::new_in(image.parent().context("Missing AppImage folder")?)?;
        std::fs::copy(package, next.path())?;
        next.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o755))?;
        next.persist(image)?;
    } else {
        ensure!(
            std::env::current_exe()? == Path::new("/usr/bin/conductor"),
            "Run the installed Debian package to update"
        );
        ensure!(
            Command::new("/usr/bin/pkexec")
                .args(["/usr/bin/dpkg", "--install"])
                .arg(package)
                .status()?
                .success(),
            "Debian update canceled or failed"
        );
    }
    Ok("Updated. Quit and reopen Conductor to use the new version.".into())
}

#[cfg(windows)]
fn apply(package: &Path, work: tempfile::TempDir) -> Result<String> {
    // Setup can prompt to retry while the current executable is still open.
    let mut setup = Command::new(package).spawn()?;
    std::thread::spawn(move || {
        let _ = setup.wait();
        drop(work);
    });
    Ok("Setup started. Quit Conductor and follow the installer prompts.".into())
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn apply(_: &Path, _: tempfile::TempDir) -> Result<String> {
    anyhow::bail!("Updates are unavailable on this platform")
}

#[cfg(test)]
mod tests {
    use super::*;
    // A throwaway key and a tiny payload signed with scripts/release/sign.sh.
    #[tokio::test]
    async fn release_signatures_verify_only_the_original_bytes_and_key() {
        let key =
            PublicKey::from_base64("RWRYBDGfHAkegxOq9wfK8WhYLpZj7AZ8X4IQUUffqLmsUw8t5QdB3Exd")
                .unwrap();
        let update = Update {
            version: "0.1.15".into(),
            notes: String::new(),
            platform: "darwin-aarch64-app",
            artifact: Artifact {
                url: String::new(),
                signature: concat!(
                "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIG1pbmlzaWduIHNlY3JldCBrZXkKUlVSWUJE",
                "R2ZIQWtlZys3TVo1c3BLQ1RVM3ZMNTI5Yzk0c1laNVUxdzJXZm5kR0Z6bjQwZEpXRitlRnhOWXlMNGhR",
                "U3NKOTNycXkzSDlTOWkybWZCeklqR2tHQ0JrQWI1a3dzPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFt",
                "cDoxNzk3MDQwNDQ4CWZpbGU6Q29uZHVjdG9yXzAuMS4xNV9hYXJjaDY0LmFwcC50YXIuZ3oJdmVyc2lv",
                "bjowLjEuMTUJcGxhdGZvcm06ZGFyd2luLWFhcmNoNjQtYXBwCk5xbjAwMWJXSlE1Q2t1SWdFc2JYQUov",
                "M0gwN0R4MGRoMHRCa1dwUDNQNnltbHFISHprWEp3K0prQkFDZjQwcDhEM1JwUEZ4am0wQ1U5RnRwU0Rq",
                "NEJRPT0K",
            )
                .into(),
            },
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("installer");
        let body = "0.1.15-aarch64.app.tar.gz\n";
        let response = |bytes: &'static str| reqwest::Response::from(hyper::Response::new(bytes));
        verify_to_file(&update, &key, response(body), &path)
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
        assert!(
            verify_to_file(&update, &key, response("different bytes"), &path)
                .await
                .is_err()
        );
        let release_key = PublicKey::decode(PUBLIC_KEY).unwrap();
        assert!(verify_to_file(&update, &release_key, response(body), &path)
            .await
            .is_err());
    }

    #[test]
    fn replayed_or_cross_platform_installers_are_not_accepted() {
        let comment = "timestamp:123\tversion:2.0.0\tplatform:darwin-aarch64-app";
        assert!(check_identity(comment, "2.0.0", "darwin-aarch64-app").is_ok());
        assert!(check_identity(comment, "2.1.0", "darwin-aarch64-app").is_err());
        assert!(check_identity(comment, "2.0.0", "linux-x86_64-deb").is_err());
        assert!(check_identity("file:test", "2.0.0", "darwin-aarch64-app").is_err());
    }
    #[test]
    fn isolated_builds_reject_remote_assets_even_in_a_local_manifest() {
        assert!(download_url("http://127.0.0.1:18765/archive", true).is_ok());
        assert!(download_url("http://127.0.0.1:18766/archive", true).is_err());
        assert!(download_url(
            "https://api.github.com/repos/Aminmiri82/Conductor/releases/assets/1",
            true
        )
        .is_err());
        assert!(download_url("http://127.0.0.1:18765/archive", false).is_err());
    }
    #[test]
    fn only_a_newer_release_for_the_current_installer_is_offered() {
        let manifest = |version: &str| {
            serde_json::from_value(serde_json::json!({
            "version":version,"platforms":{"linux-x86_64-deb":{"url":"test","signature":"example"}}
        })).unwrap()
        };
        assert!(
            select(manifest(env!("CARGO_PKG_VERSION")), "linux-x86_64-deb")
                .unwrap()
                .is_none()
        );
        assert!(select(manifest("9999.1.0"), "linux-x86_64-appimage").is_err());
        assert_eq!(
            select(manifest("9999.1.0"), "linux-x86_64-deb")
                .unwrap()
                .unwrap()
                .version,
            "9999.1.0"
        );
    }
}
