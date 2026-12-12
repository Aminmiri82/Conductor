#[cfg(any(test, feature = "agent", feature = "perf-harness"))]
mod agent_data_dir;
#[cfg(any(test, all(feature = "perf-harness", target_os = "macos")))]
pub mod alloc_counter;
pub mod commands;
#[cfg(test)]
mod fixtures;
mod storage;
#[cfg(test)]
mod test_server;

use commands::requests::ResponseBodies;
use std::path::{Path, PathBuf};
use storage::Database;

#[cfg(any(test, all(feature = "perf-harness", target_os = "macos")))]
#[global_allocator]
static ALLOCATOR: alloc_counter::CountingAllocator = alloc_counter::CountingAllocator;

pub struct AppState {
    database: Database,
    http_client: reqwest::Client,
    response_bodies: ResponseBodies,
}

impl AppState {
    pub fn open(data_dir: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            database: Database::open(data_dir)?,
            http_client: build_http_client()?,
            response_bodies: ResponseBodies::open(data_dir.join("responses"))?,
        })
    }
}

/// Preserve the original application identifiers and never let an agent or
/// performance build fall back to a real user's database.
pub fn data_dir() -> anyhow::Result<PathBuf> {
    let configured = std::env::var_os("CONDUCTOR_DATA_DIR").map(PathBuf::from);
    let release = dirs::data_dir()
        .ok_or_else(|| anyhow::anyhow!("Could not find the application data directory"))?
        .join("com.yaramiri.conductor");
    #[cfg(any(feature = "agent", feature = "perf-harness"))]
    return Ok(agent_data_dir::resolve(configured, &release)?);
    #[cfg(not(any(feature = "agent", feature = "perf-harness")))]
    Ok(configured.unwrap_or_else(|| default_data_dir(release, cfg!(debug_assertions))))
}

fn build_http_client() -> reqwest::Result<reqwest::Client> {
    // reqwest is built without a bundled crypto provider.
    let _ = rustls::crypto::ring::default_provider().install_default();
    // No overall timeout: slow endpoints and big downloads are normal. These
    // only stop a send hanging forever on an unreachable or silent server.
    let client = reqwest::Client::builder();
    // An isolated send must not escape through a system proxy, host lookup
    // or a redirect returned by a local fixture.
    #[cfg(any(test, feature = "agent", feature = "perf-harness"))]
    let client = client
        .no_proxy()
        .resolve("localhost", std::net::SocketAddr::from(([127, 0, 0, 1], 0)))
        .redirect(reqwest::redirect::Policy::none());
    client
        .connect_timeout(std::time::Duration::from_secs(30))
        .read_timeout(std::time::Duration::from_secs(300))
        .build()
}

#[cfg(any(test, not(any(feature = "agent", feature = "perf-harness"))))]
fn default_data_dir(app_data_dir: PathBuf, development: bool) -> PathBuf {
    if development {
        app_data_dir.with_file_name("com.yaramiri.conductor.dev")
    } else {
        app_data_dir
    }
}

#[cfg(test)]
fn test_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().expect("build test runtime"));
    &RUNTIME
}

#[cfg(test)]
mod http_client_tests {
    #[test]
    fn http_client_builds_with_the_app_tls_setup() {
        super::build_http_client().expect("client should build at startup");
    }
}

#[cfg(test)]
mod data_dir_tests {
    use super::default_data_dir;
    use std::path::PathBuf;

    #[test]
    fn development_and_release_use_separate_default_data_directories() {
        let release =
            PathBuf::from("/Users/yara/Library/Application Support/com.yaramiri.conductor");

        assert_eq!(default_data_dir(release.clone(), false), release);
        assert_eq!(
            default_data_dir(release, true),
            PathBuf::from("/Users/yara/Library/Application Support/com.yaramiri.conductor.dev")
        );
    }
}
