use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use log::info;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use crate::world::EditorWorld;

const RELEASE_API_BASE: &str = "https://api.github.com/repos/Ahdeyyy/typwriter/releases/tags";
const RELEASE_DOWNLOAD_BASE: &str = "https://github.com/Ahdeyyy/typwriter/releases/download";
const RELEASE_PAGE_BASE: &str = "https://github.com/Ahdeyyy/typwriter/releases/tag";
const RELEASE_USER_AGENT: &str = "typwriter-desktop";
const RELEASE_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const RELEASE_REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RELEASE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseNotes {
    pub version: String,
    pub title: Option<String>,
    pub body: String,
    pub published_at: Option<String>,
    pub url: Option<String>,
    pub is_nightly: bool,
}

#[derive(Deserialize)]
struct GithubReleasePayload {
    name: Option<String>,
    body: Option<String>,
    published_at: Option<String>,
    html_url: Option<String>,
}

#[derive(Deserialize)]
struct UpdaterManifestNotes {
    version: Option<String>,
    notes: Option<String>,
    pub_date: Option<String>,
}

fn normalize_version(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).to_string()
}

fn release_endpoints(version: &str, is_nightly: bool) -> (String, String, String) {
    let tag = if is_nightly {
        "nightly".to_string()
    } else {
        format!("typwriter-v{version}")
    };
    (
        format!("{RELEASE_API_BASE}/{tag}"),
        format!("{RELEASE_DOWNLOAD_BASE}/{tag}/latest.json"),
        format!("{RELEASE_PAGE_BASE}/{tag}"),
    )
}

fn build_release_agent(url: &str) -> Result<ureq::Agent, String> {
    let connector =
        native_tls::TlsConnector::new().map_err(|e| format!("TLS init error: {e}"))?;
    let mut builder = ureq::AgentBuilder::new()
        .user_agent(RELEASE_USER_AGENT)
        .tls_connector(Arc::new(connector))
        .timeout_connect(RELEASE_CONNECT_TIMEOUT)
        .timeout(RELEASE_REQUEST_TIMEOUT);

    if let Some(proxy) = env_proxy::for_url_str(url)
        .to_url()
        .and_then(|proxy_url| ureq::Proxy::new(proxy_url).ok())
    {
        builder = builder.proxy(proxy);
    }

    Ok(builder.build())
}

fn fetch_bounded(url: &str, accept: Option<&str>) -> Result<Vec<u8>, String> {
    let agent = build_release_agent(url)?;
    let mut req = agent.get(url);
    if let Some(header) = accept {
        req = req.set("Accept", header);
    }
    let resp = req
        .call()
        .map_err(|e| format!("request to {url} failed: {e}"))?;
    let mut buf = Vec::new();
    let limit = (MAX_RELEASE_BYTES as u64).saturating_add(1);
    resp.into_reader()
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed reading response: {e}"))?;
    if buf.len() > MAX_RELEASE_BYTES {
        return Err("release notes response exceeded size limit".into());
    }
    Ok(buf)
}

fn parse_github_release(
    bytes: &[u8],
    version: &str,
    default_url: &str,
    is_nightly: bool,
) -> Result<ReleaseNotes, String> {
    let payload: GithubReleasePayload =
        serde_json::from_slice(bytes).map_err(|e| format!("invalid GitHub release JSON: {e}"))?;
    Ok(ReleaseNotes {
        version: version.to_string(),
        title: payload
            .name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        body: payload.body.unwrap_or_default().trim().to_string(),
        published_at: payload
            .published_at
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        url: payload
            .html_url
            .map(|s| s.trim().to_string())
            .filter(|s| s.starts_with("https://"))
            .or_else(|| Some(default_url.to_string())),
        is_nightly,
    })
}

fn parse_updater_manifest(
    bytes: &[u8],
    version: &str,
    default_url: &str,
    is_nightly: bool,
) -> Result<ReleaseNotes, String> {
    let manifest: UpdaterManifestNotes =
        serde_json::from_slice(bytes).map_err(|e| format!("invalid updater manifest JSON: {e}"))?;
    let resolved_version = manifest
        .version
        .map(|v| normalize_version(&v))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| version.to_string());
    Ok(ReleaseNotes {
        version: resolved_version,
        title: None,
        body: manifest.notes.unwrap_or_default().trim().to_string(),
        published_at: manifest
            .pub_date
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        url: Some(default_url.to_string()),
        is_nightly,
    })
}

/// Fetch release notes for `version` (defaults to the running build's version).
///
/// Tries the GitHub Releases API first so users see the full published release
/// notes even if they were edited after the updater manifest was uploaded, then
/// falls back to the release's `latest.json` (which is not subject to GitHub
/// API rate limits).
#[tauri::command]
pub async fn get_release_notes(
    app: AppHandle,
    version: Option<String>,
) -> Result<ReleaseNotes, String> {
    let current = app.package_info().version.to_string();
    let target = version
        .map(|v| normalize_version(&v))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| normalize_version(&current));
    let is_nightly = target.contains("-nightly.") || app.config().identifier.ends_with(".nightly");

    tauri::async_runtime::spawn_blocking(move || {
        let (api_url, manifest_url, page_url) = release_endpoints(&target, is_nightly);
        let api_err = match fetch_bounded(&api_url, Some("application/vnd.github+json")) {
            Ok(bytes) => match parse_github_release(&bytes, &target, &page_url, is_nightly) {
                Ok(notes) if !notes.body.is_empty() => return Ok(notes),
                Ok(empty_notes) => {
                    if let Ok(manifest_bytes) = fetch_bounded(&manifest_url, None) {
                        if let Ok(manifest_notes) =
                            parse_updater_manifest(&manifest_bytes, &target, &page_url, is_nightly)
                        {
                            if !manifest_notes.body.is_empty() {
                                return Ok(manifest_notes);
                            }
                        }
                    }
                    return Ok(empty_notes);
                }
                Err(err) => err,
            },
            Err(err) => err,
        };

        let manifest_bytes =
            fetch_bounded(&manifest_url, None).map_err(|manifest_err| format!("{api_err}; {manifest_err}"))?;
        parse_updater_manifest(&manifest_bytes, &target, &page_url, is_nightly)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn is_fonts_loaded(world: State<'_, Arc<EditorWorld>>) -> bool {
    world.fonts_ready()
}

/// The version of the Typst compiler this build links against.
///
/// Read from the compiler itself (the same value documents see as
/// `sys.version`) rather than hardcoded on either side, so bumping the `typst`
/// dependency updates the settings pane with no other edit.
#[tauri::command]
pub fn get_typst_version() -> String {
    typst::utils::version().raw().to_string()
}

/// One seed file for the onboarding workspace: a bare file name plus its
/// starting Typst source.
#[derive(Deserialize)]
pub struct OnboardingFile {
    name: String,
    content: String,
}

/// Prepare the disposable workspace used by the onboarding tutorial.
///
/// Lives under the Tauri-provided app-data directory (`<app_data>/onboarding`)
/// and is kept between runs so replaying the tutorial is instant. Each tutorial
/// step is its own `*.typ` file — giving every step a distinct *main file* is
/// what keeps the preview pipeline from ever serving one step's cached render
/// for another. The files are (re)seeded here via plain `std::fs`, which runs
/// *before* `WorkspaceState::open_folder` rebinds the editor world (so we can't
/// go through `save_file`, which resolves paths against the world root). Each
/// entry starts pristine on disk; in-session edits live in the editor world's
/// shadow buffers, not on disk.
#[tauri::command(async)]
pub fn prepare_onboarding_workspace(
    files: Vec<OnboardingFile>,
    app: AppHandle,
) -> Result<String, String> {
    let base = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data dir: {e}"))?;
    let dir = base.join("onboarding");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create onboarding dir: {e}"))?;

    for file in &files {
        // Only accept a bare file name — guard against path traversal escaping
        // the scratch directory.
        let name = Path::new(&file.name)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| *n == file.name)
            .ok_or_else(|| format!("Invalid onboarding file name: {}", file.name))?;
        let target = dir.join(name);
        std::fs::write(&target, &file.content)
            .map_err(|e| format!("Failed to seed {name}: {e}"))?;
    }

    let path = dir.to_string_lossy().into_owned();
    info!(
        "prepare_onboarding_workspace: ready at {path:?} ({} files)",
        files.len()
    );
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_release_endpoints_for_stable_and_nightly() {
        let (api, manifest, page) = release_endpoints("0.10.0", false);
        assert_eq!(
            api,
            "https://api.github.com/repos/Ahdeyyy/typwriter/releases/tags/typwriter-v0.10.0"
        );
        assert_eq!(
            manifest,
            "https://github.com/Ahdeyyy/typwriter/releases/download/typwriter-v0.10.0/latest.json"
        );
        assert_eq!(
            page,
            "https://github.com/Ahdeyyy/typwriter/releases/tag/typwriter-v0.10.0"
        );

        let (n_api, n_manifest, n_page) = release_endpoints("0.10.1-nightly.42", true);
        assert!(n_api.ends_with("/nightly"));
        assert!(n_manifest.ends_with("/nightly/latest.json"));
        assert!(n_page.ends_with("/nightly"));
    }

    #[test]
    fn parses_github_and_manifest_release_notes() {
        let gh = br###"{"name":"Typwriter v0.10.0","body":"## Added\n- Dismiss buttons","published_at":"2026-12-30T00:00:00Z","html_url":"https://github.com/Ahdeyyy/typwriter/releases/tag/typwriter-v0.10.0"}"###;
        let parsed = parse_github_release(gh, "0.10.0", "https://example.com", false).unwrap();
        assert_eq!(parsed.title.as_deref(), Some("Typwriter v0.10.0"));
        assert_eq!(parsed.body, "## Added\n- Dismiss buttons");
        assert_eq!(parsed.published_at.as_deref(), Some("2026-12-30T00:00:00Z"));

        let mf = br#"{"version":"v0.10.0","notes":"- Fixed crash","pub_date":"2026-12-30T00:00:00Z"}"#;
        let parsed_mf = parse_updater_manifest(mf, "0.10.0", "https://example.com", false).unwrap();
        assert_eq!(parsed_mf.version, "0.10.0");
        assert_eq!(parsed_mf.body, "- Fixed crash");
    }
}
