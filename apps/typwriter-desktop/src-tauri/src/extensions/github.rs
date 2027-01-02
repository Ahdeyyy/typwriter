//! Download and install Typst-scripted extensions directly from GitHub URLs.
//!
//! Uses the existing `ureq` + `native_tls` + `env_proxy` stack (zero new Cargo
//! dependencies) and enforces the same structural safety caps as workspace
//! extension snapshotting before writing anything to disk.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

use super::manifest::ExtensionManifest;
use super::world::MAX_EXTENSION_FILE_BYTES;
use super::{MAX_SCAN_DEPTH, MAX_SNAPSHOT_FILES, MAX_SNAPSHOT_TOTAL_BYTES};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_API_JSON_BYTES: usize = 2 * 1024 * 1024;
const USER_AGENT: &str = concat!("typwriter/", env!("CARGO_PKG_VERSION"));
const WASM_MAGIC: &[u8; 4] = b"\0asm";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedGitHubSource {
    pub owner: String,
    pub repo: String,
    /// Explicit branch / tag / commit SHA from `/tree/<ref>/...` or `/blob/<ref>/...`.
    /// `None` means use the repository's default branch.
    pub git_ref: Option<String>,
    /// Optional relative subdirectory inside the repository containing `extension.toml`.
    pub subdir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtensionInstallResult {
    pub id: String,
    pub name: String,
    pub version: String,
    pub scope: String,
    pub dir_path: String,
    pub entry_path: String,
    pub manifest_path: String,
    pub file_count: usize,
    pub replaced: bool,
}

#[derive(Debug, Deserialize)]
struct RepoMeta {
    default_branch: String,
}

#[derive(Debug, Deserialize)]
struct ContentEntry {
    name: String,
    path: String,
    #[serde(rename = "type")]
    kind: String,
    size: Option<u64>,
    download_url: Option<String>,
}

/// Parse a user-supplied GitHub URL pointing to an extension repository or
/// subdirectory.
///
/// Accepted forms:
/// - `https://github.com/owner/repo` (optional `.git` suffix)
/// - `https://github.com/owner/repo/tree/branch`
/// - `https://github.com/owner/repo/tree/branch/path/to/ext`
/// - `https://github.com/owner/repo/blob/branch/path/to/ext/extension.toml`
/// - `github.com/owner/repo` (missing scheme defaults to `https://`)
pub fn parse_github_url(raw: &str) -> Result<ParsedGitHubSource, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a GitHub repository URL.".into());
    }
    let normalized = if trimmed.starts_with("github.com/") || trimmed.starts_with("www.github.com/")
    {
        format!("https://{trimmed}")
    } else {
        trimmed.to_string()
    };

    let url = Url::parse(&normalized)
        .map_err(|e| format!("Invalid URL: {e}"))?;

    if url.scheme() != "https" {
        return Err("Only https://github.com URLs are supported.".into());
    }
    let host = url.host_str().unwrap_or("");
    if !matches!(host, "github.com" | "www.github.com") {
        return Err(format!("Unsupported host {host:?}. Expected github.com."));
    }

    let segments: Vec<&str> = url
        .path_segments()
        .map(|it| it.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    if segments.len() < 2 {
        return Err("URL must include both owner and repository (e.g. https://github.com/owner/repo).".into());
    }

    let owner = segments[0].to_string();
    let repo_raw = segments[1];
    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw).to_string();
    if !is_safe_repo_segment(&owner) || !is_safe_repo_segment(&repo) {
        return Err("Invalid GitHub owner or repository name.".into());
    }

    let (git_ref, subdir_segs): (Option<String>, Vec<String>) = if segments.len() == 2 {
        (None, Vec::new())
    } else if matches!(segments[2], "tree" | "blob") {
        if segments.len() < 4 {
            return Err("GitHub tree/blob URL is missing a branch or tag name.".into());
        }
        let decoded_ref = percent_decode_segment(segments[3])?;
        if decoded_ref.is_empty() || decoded_ref.contains('\0') {
            return Err("GitHub branch or tag name is invalid.".into());
        }
        let mut rest = &segments[4..];
        if segments[2] == "blob"
            && rest
                .last()
                .is_some_and(|s| s.eq_ignore_ascii_case("extension.toml"))
        {
            rest = &rest[..rest.len() - 1];
        }
        let mut decoded_rest = Vec::with_capacity(rest.len());
        for seg in rest {
            decoded_rest.push(percent_decode_segment(seg)?);
        }
        (Some(decoded_ref), decoded_rest)
    } else {
        return Err(
            "Unsupported GitHub URL path. Use https://github.com/owner/repo or a /tree/<branch>/<subdir> URL."
                .into(),
        );
    };

    for seg in &subdir_segs {
        if seg.is_empty() || seg == ".." || seg == "." || seg.contains('/') || seg.contains('\\') || seg.contains('\0') {
            return Err("Extension subdirectory contains invalid path segments.".into());
        }
    }
    let subdir = subdir_segs.join("/");

    Ok(ParsedGitHubSource {
        owner,
        repo,
        git_ref,
        subdir,
    })
}

fn percent_decode_segment(s: &str) -> Result<String, String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err("Invalid percent-encoding in GitHub URL.".into());
            }
            let hi = (bytes[i + 1] as char)
                .to_digit(16)
                .ok_or_else(|| "Invalid percent-encoding in GitHub URL.".to_string())?;
            let lo = (bytes[i + 2] as char)
                .to_digit(16)
                .ok_or_else(|| "Invalid percent-encoding in GitHub URL.".to_string())?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "GitHub URL contains invalid UTF-8.".into())
}

fn is_safe_repo_segment(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_safe_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.starts_with('\\') || rel.contains('\0') {
        return false;
    }
    let path = Path::new(rel);
    !path.is_absolute()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

fn build_agent(url: &str) -> Result<ureq::Agent, String> {
    let connector =
        native_tls::TlsConnector::new().map_err(|e| format!("TLS init error: {e}"))?;
    let mut builder = ureq::AgentBuilder::new()
        .user_agent(USER_AGENT)
        .tls_connector(Arc::new(connector))
        .timeout_connect(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT);

    if let Some(proxy) = env_proxy::for_url_str(url)
        .to_url()
        .and_then(|proxy_url| ureq::Proxy::new(proxy_url).ok())
    {
        builder = builder.proxy(proxy);
    }

    Ok(builder.build())
}

fn get_bounded(agent: &ureq::Agent, url: &str, accept: Option<&str>, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut req = agent.get(url);
    if let Some(a) = accept {
        req = req.set("Accept", a);
    }
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => {
            return Err(format!(
                "GitHub returned 404 Not Found for {url}. Check that the repository, branch, and folder exist and are public."
            ));
        }
        Err(ureq::Error::Status(403, _)) => {
            return Err(
                "GitHub API rate limit reached (403). Please wait a bit and try again.".into(),
            );
        }
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!("GitHub request failed with HTTP {code}."));
        }
        Err(e) => return Err(format!("Network error contacting GitHub: {e}")),
    };

    if let Some(len) = resp
        .header("content-length")
        .and_then(|h| h.parse::<usize>().ok())
    {
        if len > max_bytes {
            return Err(format!("File exceeds maximum allowed size ({max_bytes} bytes)."));
        }
    }

    let mut buf = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    resp.into_reader()
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed reading response from GitHub: {e}"))?;
    if buf.len() > max_bytes {
        return Err(format!("Download exceeded {max_bytes}-byte limit."));
    }
    Ok(buf)
}

fn encode_path_segments(path: &str) -> String {
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(|seg| {
            let mut out = String::with_capacity(seg.len());
            for b in seg.bytes() {
                if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                    out.push(b as char);
                } else {
                    out.push_str(&format!("%{b:02X}"));
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_query_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn fetch_default_branch(agent: &ureq::Agent, owner: &str, repo: &str) -> Result<String, String> {
    let url = format!("https://api.github.com/repos/{owner}/{repo}");
    let bytes = get_bounded(agent, &url, Some("application/vnd.github+json"), MAX_API_JSON_BYTES)?;
    let meta: RepoMeta = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Failed to parse GitHub repository metadata: {e}"))?;
    if meta.default_branch.trim().is_empty() {
        return Err("Repository has no default branch.".into());
    }
    Ok(meta.default_branch)
}

fn collect_remote_dir(
    agent: &ureq::Agent,
    src: &ParsedGitHubSource,
    git_ref: &str,
    current_path: &str,
    depth: usize,
    total_bytes: &mut usize,
    out: &mut HashMap<String, Vec<u8>>,
) -> Result<(), String> {
    if depth > MAX_SCAN_DEPTH {
        return Err(format!(
            "Extension directory exceeds maximum depth ({MAX_SCAN_DEPTH})."
        ));
    }

    let api_path = if current_path.is_empty() {
        String::new()
    } else {
        format!("/{}", encode_path_segments(current_path))
    };
    let url = format!(
        "https://api.github.com/repos/{}/{}/contents{api_path}?ref={}",
        src.owner,
        src.repo,
        encode_query_component(git_ref)
    );
    let bytes = get_bounded(agent, &url, Some("application/vnd.github+json"), MAX_API_JSON_BYTES)?;
    let entries: Vec<ContentEntry> = serde_json::from_slice(&bytes).map_err(|_| {
        "Target GitHub URL must point to a directory containing extension.toml, not a single file."
            .to_string()
    })?;

    let prefix = if src.subdir.is_empty() {
        String::new()
    } else {
        format!("{}/", src.subdir.trim_end_matches('/'))
    };

    for entry in entries {
        if entry.name == ".git" || entry.name == ".github" {
            continue;
        }
        let rel = if prefix.is_empty() {
            entry.path.clone()
        } else {
            entry
                .path
                .strip_prefix(&prefix)
                .unwrap_or(&entry.path)
                .to_string()
        };
        if !is_safe_rel_path(&rel) {
            continue;
        }

        match entry.kind.as_str() {
            "dir" => {
                collect_remote_dir(agent, src, git_ref, &entry.path, depth + 1, total_bytes, out)?;
            }
            "file" => {
                if out.len() >= MAX_SNAPSHOT_FILES {
                    return Err(format!(
                        "Extension exceeds maximum file count ({MAX_SNAPSHOT_FILES})."
                    ));
                }
                if Path::new(&rel)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
                {
                    return Err(format!(
                        "Refusing to install extension containing WebAssembly file {rel:?}."
                    ));
                }
                if let Some(sz) = entry.size {
                    if sz > MAX_EXTENSION_FILE_BYTES as u64 {
                        return Err(format!(
                            "File {rel:?} exceeds maximum allowed size ({MAX_EXTENSION_FILE_BYTES} bytes)."
                        ));
                    }
                }
                let Some(download_url) = entry.download_url else {
                    return Err(format!("Missing download URL for {rel:?}."));
                };
                if !download_url.starts_with("https://") {
                    return Err(format!("Refusing non-HTTPS download URL for {rel:?}."));
                }
                let data = get_bounded(agent, &download_url, None, MAX_EXTENSION_FILE_BYTES)?;
                if data.starts_with(WASM_MAGIC) {
                    return Err(format!(
                        "Refusing to install extension containing WebAssembly binary {rel:?}."
                    ));
                }
                *total_bytes = total_bytes.saturating_add(data.len());
                if *total_bytes > MAX_SNAPSHOT_TOTAL_BYTES {
                    return Err(format!(
                        "Extension bundle exceeds maximum total size ({MAX_SNAPSHOT_TOTAL_BYTES} bytes)."
                    ));
                }
                out.insert(rel, data);
            }
            // Skip symlinks and git submodules safely.
            _ => continue,
        }
    }

    Ok(())
}

/// Download, validate, and atomically install a GitHub-hosted extension into
/// `base_dir/<manifest.id>/`.
pub fn install_from_github(
    raw_url: &str,
    base_dir: &Path,
    scope: &str,
    replace: bool,
) -> Result<ExtensionInstallResult, String> {
    let src = parse_github_url(raw_url)?;
    let probe_url = format!("https://api.github.com/repos/{}/{}", src.owner, src.repo);
    let agent = build_agent(&probe_url)?;

    let git_ref = match &src.git_ref {
        Some(r) => r.clone(),
        None => fetch_default_branch(&agent, &src.owner, &src.repo)?,
    };

    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut total_bytes = 0usize;
    collect_remote_dir(
        &agent,
        &src,
        &git_ref,
        &src.subdir,
        0,
        &mut total_bytes,
        &mut files,
    )?;

    let manifest_bytes = files.get("extension.toml").ok_or_else(|| {
        "No extension.toml found at that GitHub URL. Make sure the URL points to the folder containing extension.toml."
            .to_string()
    })?;
    let manifest_str = std::str::from_utf8(manifest_bytes)
        .map_err(|_| "extension.toml is not valid UTF-8.".to_string())?;
    let manifest = ExtensionManifest::parse_str(manifest_str)
        .map_err(|e| format!("Invalid extension.toml: {e}"))?;

    let entry_key = manifest.entry.replace('\\', "/");
    if !files.contains_key(&entry_key) {
        return Err(format!(
            "Entry file {:?} declared in extension.toml was not found in the repository.",
            manifest.entry
        ));
    }

    std::fs::create_dir_all(base_dir)
        .map_err(|e| format!("Failed to create extensions directory: {e}"))?;

    let target_dir = base_dir.join(&manifest.id);
    let already_exists = target_dir.exists();
    if already_exists && !replace {
        return Err(format!(
            "Extension {:?} is already installed at {}. Enable \"Replace existing\" to overwrite it.",
            manifest.id,
            target_dir.display()
        ));
    }

    // Write into a sibling temp directory first so a partial failure never
    // leaves a broken extension folder behind.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_dir = base_dir.join(format!(".tmp-install-{}-{stamp}", manifest.id));
    let write_res = write_bundle(&tmp_dir, &files);
    if let Err(err) = write_res {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(err);
    }

    let backup_dir = base_dir.join(format!(".tmp-backup-{}-{stamp}", manifest.id));
    if already_exists {
        if let Err(e) = std::fs::rename(&target_dir, &backup_dir) {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return Err(format!("Failed to replace existing extension: {e}"));
        }
    }

    if let Err(e) = std::fs::rename(&tmp_dir, &target_dir) {
        if already_exists {
            let _ = std::fs::rename(&backup_dir, &target_dir);
        }
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(format!("Failed to finalize extension install: {e}"));
    }

    if already_exists {
        let _ = std::fs::remove_dir_all(&backup_dir);
    }

    let manifest_path = target_dir.join("extension.toml");
    let entry_path = target_dir.join(&manifest.entry);

    Ok(ExtensionInstallResult {
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        scope: scope.to_string(),
        dir_path: target_dir.to_string_lossy().into_owned(),
        entry_path: entry_path.to_string_lossy().into_owned(),
        manifest_path: manifest_path.to_string_lossy().into_owned(),
        file_count: files.len(),
        replaced: already_exists,
    })
}

fn write_bundle(root: &Path, files: &HashMap<String, Vec<u8>>) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| format!("Failed to create temp directory: {e}"))?;
    let canon_root = dunce::canonicalize(root)
        .map_err(|e| format!("Failed to canonicalize temp directory: {e}"))?;

    for (rel, bytes) in files {
        if !is_safe_rel_path(rel) {
            return Err(format!("Refusing unsafe relative path {rel:?}."));
        }
        let dest = canon_root.join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create directory for {rel:?}: {e}"))?;
        }
        std::fs::write(&dest, bytes).map_err(|e| format!("Failed to write {rel:?}: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{parse_github_url, ParsedGitHubSource};

    #[test]
    fn parses_repo_root_and_git_suffix() {
        assert_eq!(
            parse_github_url("https://github.com/acme/my-ext").unwrap(),
            ParsedGitHubSource {
                owner: "acme".into(),
                repo: "my-ext".into(),
                git_ref: None,
                subdir: String::new(),
            }
        );
        assert_eq!(
            parse_github_url("https://github.com/acme/my-ext.git/").unwrap(),
            ParsedGitHubSource {
                owner: "acme".into(),
                repo: "my-ext".into(),
                git_ref: None,
                subdir: String::new(),
            }
        );
        assert_eq!(
            parse_github_url("github.com/acme/my-ext").unwrap(),
            ParsedGitHubSource {
                owner: "acme".into(),
                repo: "my-ext".into(),
                git_ref: None,
                subdir: String::new(),
            }
        );
    }

    #[test]
    fn percent_decodes_subdir_and_branch_without_double_encoding() {
        assert_eq!(
            parse_github_url("https://github.com/acme/repo/tree/release%201/my%20ext/sub").unwrap(),
            ParsedGitHubSource {
                owner: "acme".into(),
                repo: "repo".into(),
                git_ref: Some("release 1".into()),
                subdir: "my ext/sub".into(),
            }
        );
        // Encoded separators / null bytes must be rejected after decoding.
        assert!(parse_github_url("https://github.com/acme/repo/tree/main/a%2f..%2fescape").is_err());
        assert!(parse_github_url("https://github.com/acme/repo/tree/main/a%5cb").is_err());
    }

    #[test]
    fn parses_tree_and_blob_manifest_urls() {
        assert_eq!(
            parse_github_url("https://github.com/acme/pack/tree/main/extensions/shout").unwrap(),
            ParsedGitHubSource {
                owner: "acme".into(),
                repo: "pack".into(),
                git_ref: Some("main".into()),
                subdir: "extensions/shout".into(),
            }
        );
        assert_eq!(
            parse_github_url(
                "https://github.com/acme/pack/blob/v1.0.0/extensions/shout/extension.toml"
            )
            .unwrap(),
            ParsedGitHubSource {
                owner: "acme".into(),
                repo: "pack".into(),
                git_ref: Some("v1.0.0".into()),
                subdir: "extensions/shout".into(),
            }
        );
    }

    #[test]
    fn rejects_invalid_hosts_and_traversal() {
        assert!(parse_github_url("https://gitlab.com/acme/ext").is_err());
        assert!(parse_github_url("http://github.com/acme/ext").is_err());
        assert!(parse_github_url("https://github.com/acme").is_err());
        assert!(parse_github_url("https://github.com/acme/ext/tree/main/../../etc").is_err());
    }
}
