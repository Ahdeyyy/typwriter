// Surfacing the Typst Universe package index.
//
// The index is already fetched and cached for autocomplete
// (`EditorWorld::packages`); this exposes the same data to the frontend so it
// can be browsed and imported rather than only completed against. Nothing here
// downloads anything the editor was not already going to download.

use std::{collections::HashMap, sync::Arc, time::Instant};

use ecow::EcoString;
use log::info;
use serde::Serialize;
use tauri::State;

use crate::world::{EditorWorld, TemplateMetadata};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageEntry {
    /// Registry namespace — `preview` for everything on Universe today.
    pub namespace: String,
    pub name: String,
    /// Newest version, as `major.minor.patch`.
    pub version: String,
    /// Every version the registry lists, newest first.
    pub versions: Vec<String>,
    pub description: Option<String>,
    pub is_template: bool,
    pub template: Option<TemplateMetadata>,
}

/// List the packages in the registry index, one entry per package.
///
/// The raw index carries one row per *version*; a browser wants one row per
/// package with the newest version selected, so versions are folded together
/// here rather than in the UI.
///
/// Returns an empty list when the index could not be fetched (offline, first
/// run). That is deliberately not an error: the browser shows an empty state,
/// and the editor keeps working.
#[tauri::command]
pub async fn list_packages(
    world: State<'_, Arc<EditorWorld>>,
) -> Result<Vec<PackageEntry>, String> {
    let t = Instant::now();
    // If the index is currently empty (e.g. cold first launch or previously
    // offline), give a fresh load/fetch attempt a chance to complete so the
    // browser doesn't falsely show an empty state. Offload the blocking wait so
    // it never parks a Tokio async worker thread.
    let world_for_wait = Arc::clone(world.inner());
    let _ = tauri::async_runtime::spawn_blocking(move || {
        world_for_wait.ensure_package_index_for_browser();
    })
    .await;

    let snapshot = world.package_snapshot();
    let templates = &snapshot.templates;

    // One bucket per (namespace, name), collecting every version seen.
    let mut buckets: HashMap<(String, String), Vec<(typst::syntax::package::PackageVersion, Option<String>)>> =
        HashMap::new();

    for (spec, description) in &snapshot.packages {
        buckets
            .entry((spec.namespace.to_string(), spec.name.to_string()))
            .or_default()
            .push((spec.version, description.as_ref().map(|d| d.to_string())));
    }

    let mut entries: Vec<PackageEntry> = buckets
        .into_iter()
        .map(|((namespace, name), mut versions)| {
            // Newest first, so `versions[0]` is the one to import by default.
            versions.sort_by(|a, b| b.0.cmp(&a.0));
            // Take the description from the newest version that has one: older
            // entries are sometimes missing it, and a blank row is worse than a
            // slightly stale summary.
            let description = versions.iter().find_map(|(_, d)| d.clone());
            let template = templates
                .get(&(EcoString::from(&namespace), EcoString::from(&name)))
                .cloned();
            let is_template = template.is_some();
            PackageEntry {
                namespace,
                name,
                version: versions[0].0.to_string(),
                versions: versions.iter().map(|(v, _)| v.to_string()).collect(),
                description,
                is_template,
                template,
            }
        })
        .collect();

    entries.sort_by(|a, b| a.name.cmp(&b.name));

    info!(
        "list_packages: {} packages ({:.1}ms)",
        entries.len(),
        t.elapsed().as_secs_f64() * 1000.0
    );
    Ok(entries)
}
