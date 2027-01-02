// App-level metadata commands (nothing workspace- or document-specific).

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Runtime};
use typst_kit::downloader::{Downloader, SystemDownloader};

const RELEASE_API_BASE: &str = "https://api.github.com/repos/Ahdeyyy/typwriter/releases/tags";
const RELEASE_DOWNLOAD_BASE: &str = "https://github.com/Ahdeyyy/typwriter/releases/download";
const RELEASE_PAGE_BASE: &str = "https://github.com/Ahdeyyy/typwriter/releases/tag";
const RELEASE_USER_AGENT: &str = "typwriter-mobile";
const RELEASE_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const RELEASE_REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_RELEASE_BYTES: usize = 256 * 1024;

/// The version of the Typst compiler this build links against.
///
/// Read from the compiler itself — the same value documents see as
/// `sys.version` — rather than hardcoded on either side, so bumping the `typst`
/// dependency updates the settings sheet with no other edit.
#[tauri::command]
pub async fn get_typst_version() -> String {
    typst::utils::version().raw().to_string()
}

// Each track publishes an `android.json` next to its APK (see
// .github/scripts/release.cjs). The nightly app is the one whose identifier ends
// in `.nightly` (src-tauri/tauri.nightly.conf.json), so the track can't drift
// from the build.
const STABLE_MANIFEST: &str =
    "https://github.com/Ahdeyyy/typwriter/releases/latest/download/android.json";
const NIGHTLY_MANIFEST: &str =
    "https://github.com/Ahdeyyy/typwriter/releases/download/nightly/android.json";

#[derive(Deserialize)]
struct UpdateManifest {
    version: String,
    url: String,
    #[serde(default)]
    notes: String,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    /// The APK download. Android installs it over this app only when it is
    /// signed with the same key, so the URL needs no further verification.
    pub url: String,
    pub notes: String,
}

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
struct AndroidManifestNotes {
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
        format!("{RELEASE_DOWNLOAD_BASE}/{tag}/android.json"),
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

fn parse_android_manifest(
    bytes: &[u8],
    version: &str,
    default_url: &str,
    is_nightly: bool,
) -> Result<ReleaseNotes, String> {
    let manifest: AndroidManifestNotes =
        serde_json::from_slice(bytes).map_err(|e| format!("invalid android manifest JSON: {e}"))?;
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

/// Fetch release notes for `version` (defaults to this build's version).
///
/// Queries the GitHub Releases API first and falls back to `android.json` on
/// that release tag so users still see notes if the API is rate-limited.
#[tauri::command]
pub async fn get_release_notes<R: Runtime>(
    app: AppHandle<R>,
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
                            parse_android_manifest(&manifest_bytes, &target, &page_url, is_nightly)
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
        parse_android_manifest(&manifest_bytes, &target, &page_url, is_nightly)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Looks for a newer build on this app's release track. `None` means up to
/// date. Installing is left to the user: the frontend opens `url` in the
/// browser, and the system installer takes it from there.
#[tauri::command]
pub async fn check_for_update<R: Runtime>(app: AppHandle<R>) -> Result<Option<UpdateInfo>, String> {
    let current = app.package_info().version.to_string();
    let manifest_url = if app.config().identifier.ends_with(".nightly") {
        NIGHTLY_MANIFEST
    } else {
        STABLE_MANIFEST
    };
    let body = tauri::async_runtime::spawn_blocking(move || {
        SystemDownloader::new("typwriter-mobile").download(&(), manifest_url)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("couldn't reach the update server: {e}"))?;
    let manifest: UpdateManifest =
        serde_json::from_slice(&body).map_err(|e| format!("invalid update manifest: {e}"))?;
    newer_than(&current, manifest)
}

fn newer_than(current: &str, manifest: UpdateManifest) -> Result<Option<UpdateInfo>, String> {
    let current = Version::parse(current).map_err(|e| format!("invalid app version: {e}"))?;
    let latest = Version::parse(&manifest.version)
        .map_err(|e| format!("invalid update version {:?}: {e}", manifest.version))?;
    if !manifest.url.starts_with("https://") {
        return Err(format!("refusing a non-HTTPS update URL: {}", manifest.url));
    }
    Ok((latest > current).then(|| UpdateInfo {
        version: manifest.version,
        url: manifest.url,
        notes: manifest.notes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(version: &str) -> UpdateManifest {
        UpdateManifest {
            version: version.into(),
            url: "https://github.com/x/y/releases/download/t/app.apk".into(),
            notes: String::new(),
        }
    }

    #[test]
    fn offers_only_newer_builds_on_either_track() {
        assert!(newer_than("0.9.3", manifest("0.9.4")).unwrap().is_some());
        assert!(newer_than("0.9.4", manifest("0.9.4")).unwrap().is_none());
        assert!(newer_than("0.9.4", manifest("0.9.3")).unwrap().is_none());
        // Nightly run numbers compare numerically, not as text.
        let nightly = newer_than("0.9.4-nightly.9", manifest("0.9.4-nightly.12")).unwrap();
        assert_eq!(nightly.unwrap().version, "0.9.4-nightly.12");
        assert!(newer_than("0.9.4-nightly.12", manifest("0.9.4-nightly.9")).unwrap().is_none());
        // A nightly after a stable bump moves to the next patch.
        assert!(newer_than("0.9.4-nightly.12", manifest("0.9.5-nightly.13")).unwrap().is_some());
    }

    #[test]
    fn rejects_malformed_manifests() {
        assert!(newer_than("0.9.3", manifest("latest")).is_err());
        let mut insecure = manifest("0.9.4");
        insecure.url = "http://example.com/app.apk".into();
        assert!(newer_than("0.9.3", insecure).is_err());
    }

    #[test]
    fn builds_release_endpoints_for_stable_and_nightly() {
        let (api, manifest, page) = release_endpoints("0.10.0", false);
        assert_eq!(
            api,
            "https://api.github.com/repos/Ahdeyyy/typwriter/releases/tags/typwriter-v0.10.0"
        );
        assert_eq!(
            manifest,
            "https://github.com/Ahdeyyy/typwriter/releases/download/typwriter-v0.10.0/android.json"
        );
        assert_eq!(
            page,
            "https://github.com/Ahdeyyy/typwriter/releases/tag/typwriter-v0.10.0"
        );

        let (n_api, n_manifest, n_page) = release_endpoints("0.10.1-nightly.42", true);
        assert!(n_api.ends_with("/nightly"));
        assert!(n_manifest.ends_with("/nightly/android.json"));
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
        let parsed_mf = parse_android_manifest(mf, "0.10.0", "https://example.com", false).unwrap();
        assert_eq!(parsed_mf.version, "0.10.0");
        assert_eq!(parsed_mf.body, "- Fixed crash");
    }
}
