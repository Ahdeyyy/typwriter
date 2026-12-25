// The `compile` command: async request/response with a generation counter for
// staleness. The body does blocking work (typst::compile), so it runs on a
// blocking thread. Page images are NOT returned here — only metadata; PNG bytes
// flow lazily over the `previewimg://` scheme (see renderer.rs).

use std::{
    collections::HashMap,
    sync::{atomic::Ordering, Arc},
    time::Instant,
};

use log::{info, warn};
use tauri::{AppHandle, State};
use typst_layout::PagedDocument;

use crate::{
    compiler::{fingerprint_pages, serialize_diags, CompileResult, CompileState, PageMeta},
    workspace::WorkspaceState,
    world::MobileWorld,
};

#[tauri::command]
pub async fn compile(
    app: AppHandle,
    workspace: State<'_, Arc<WorkspaceState>>,
    world: State<'_, Arc<MobileWorld>>,
    compile: State<'_, Arc<CompileState>>,
) -> Result<CompileResult, String> {
    let world = world.inner().clone();
    let state = compile.inner().clone();
    let workspace = workspace.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        // Hold `session_gate.read()` (not `.write()`) so tab switches, saves,
        // and completions can proceed concurrently while a compile runs;
        // `compile_lock` serializes overlapping compile invocations.
        let _gate = world.session_gate.read();
        let _compile_guard = state.compile_lock.lock();
        crate::document::refresh(&app, &workspace)?;
        Ok(run_compile(&world, &state))
    })
    .await
    .map_err(|e| format!("compile task panicked: {e}"))?
}

fn run_compile(world: &MobileWorld, state: &CompileState) -> CompileResult {
    let t = Instant::now();
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;

    // Give the background font load a chance to finish so the first compile
    // doesn't render with the embedded-only set. Bounded and cancellable on
    // workspace/document switches so a slow SAF font scan never stalls switches.
    if !world.wait_for_fonts(std::time::Duration::from_secs(10)) {
        if world.session_change_pending() {
            return CompileResult {
                generation,
                pages: None,
                errors: vec![],
                warnings: vec![],
                compile_ms: t.elapsed().as_secs_f64() * 1000.0,
            };
        }
        warn!(
            "compile: gen={generation} font load did not finish within 10s — \
             compiling with the embedded set only ({} families available)",
            world.font_family_count()
        );
    }

    // Disk is still the truth, but proving a cached slot matches disk is a
    // `stat`, not a re-read: unchanged files keep their parsed tree so typst's
    // memoization has something to reuse, and changed ones are reparsed
    // incrementally. See `MobileWorld::revalidate`.
    world.revalidate();

    if !world.has_main() {
        return CompileResult {
            generation,
            pages: None,
            errors: vec![],
            warnings: vec![],
            compile_ms: t.elapsed().as_secs_f64() * 1000.0,
        };
    }

    let result = typst::compile::<PagedDocument>(world);
    // Bound Typst's global memoization cache across long mobile sessions while
    // retaining hot incremental entries for fast repeat compiles.
    typst::comemo::evict(10);
    let warnings = serialize_diags(world, &result.warnings);

    let compile_ms = t.elapsed().as_secs_f64() * 1000.0;
    match result.output {
        Ok(doc) => {
            // Stable content-only page fingerprints (parallelized for multi-page
            // docs) so unchanged pages hit both RAM LRU and WebView HTTP cache.
            let fps = fingerprint_pages(&doc);
            let mut lookup: HashMap<String, usize> = HashMap::with_capacity(fps.len());
            let pages: Vec<PageMeta> = doc
                .pages()
                .iter()
                .zip(fps)
                .enumerate()
                .map(|(i, (page, raw_fp))| {
                    let fp = format!("{raw_fp:032x}");
                    lookup.insert(fp.clone(), i);
                    PageMeta {
                        fingerprint: fp,
                        width_pt: page.frame.width().to_pt(),
                        height_pt: page.frame.height().to_pt(),
                    }
                })
                .collect();

            *state.page_lookup.lock() = lookup;
            *state.document.lock() = Some(Arc::new(doc));

            info!(
                "compile: ok gen={generation} pages={} warnings={} ({compile_ms:.1}ms)",
                pages.len(),
                warnings.len()
            );
            CompileResult {
                generation,
                pages: Some(pages),
                errors: vec![],
                warnings,
                compile_ms,
            }
        }
        Err(errors) => {
            let errors = serialize_diags(world, &errors);
            info!(
                "compile: errors gen={generation} count={} ({compile_ms:.1}ms)",
                errors.len()
            );
            CompileResult {
                generation,
                pages: None,
                errors,
                warnings,
                compile_ms,
            }
        }
    }
}
