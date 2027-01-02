// Tauri app assembly: the `previewimg://` URI scheme (async, renders page PNGs
// on demand), plugins, shared state, and the full invoke_handler. The IPC
// contract is documented in plans/typwriter-mobile/02-rust-core.md.

mod commands;
mod compiler;
mod document;
mod extensions;
mod folders;
mod fonts;
mod package_index;
mod renderer;
mod spell;
mod watcher;
mod workspace;
mod world;

use std::{path::PathBuf, sync::Arc};

use tauri::Manager;

use compiler::CompileState;
use renderer::{parse_preview_key, Renderer};
use watcher::WatcherState;
use workspace::WorkspaceState;
use world::MobileWorld;

/// Resolve the (cache, packages) directories for the package store. Both point
/// at an app-reachable `Typwriter/Packages` dir; `std::fs` can always read it.
/// Note this lives *inside* the app-storage workspaces root, so the workspace
/// list marks it as a system entry (see `commands::workspace::list_workspaces`).
/// It stays in app storage when workspaces move to a picked folder: packages
/// are a per-device download cache, not something to sync.
pub(crate) fn packages_dirs(app: &tauri::AppHandle) -> (Option<PathBuf>, Option<PathBuf>) {
    let base = app
        .path()
        .document_dir()
        .map(|d| d.join("Typwriter").join("Packages"))
        .or_else(|_| app.path().app_cache_dir().map(|d| d.join("packages")))
        .ok();
    if let Some(dir) = &base {
        let _ = std::fs::create_dir_all(dir);
    }
    (base.clone(), base)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(document::FileOpenState::default())
        .manage(Arc::new(spell::SpellState::default()))
        .register_asynchronous_uri_scheme_protocol("previewimg", |ctx, request, responder| {
            // URL: http://previewimg.localhost/{fp}-{bucket}.png (Android/Windows)
            //      previewimg://localhost/{fp}-{bucket}.png (macOS/iOS/Linux)
            let not_found = || {
                tauri::http::Response::builder()
                    .status(tauri::http::StatusCode::NOT_FOUND)
                    .header(tauri::http::header::CACHE_CONTROL, "no-store")
                    .body(Vec::new())
                    .expect("static 404 builds")
            };

            let png_response = |bytes: Vec<u8>| {
                tauri::http::Response::builder()
                    .status(tauri::http::StatusCode::OK)
                    .header(tauri::http::header::CONTENT_TYPE, "image/png")
                    .header(
                        tauri::http::header::CACHE_CONTROL,
                        "public, max-age=31536000, immutable",
                    )
                    .header(tauri::http::header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                    .body(bytes)
                    .expect("png response builds")
            };

            let Some((fp, bucket)) = parse_preview_key(request.uri().path()) else {
                responder.respond(not_found());
                return;
            };
            let app = ctx.app_handle().clone();
            let (Some(state), Some(renderer)) = (
                app.try_state::<Arc<CompileState>>(),
                app.try_state::<Arc<Renderer>>(),
            ) else {
                responder.respond(not_found());
                return;
            };

            // Fast path: serve hot RAM cache hits without a blocking-pool hop.
            // `try_get_cached` uses `try_lock()`, so it never blocks the handler thread.
            if let Some(bytes) = renderer.try_get_cached(fp, bucket) {
                responder.respond(png_response(bytes.to_vec()));
                return;
            }

            let fp = fp.to_string();
            let state = state.inner().clone();
            let renderer = renderer.inner().clone();

            // Rendering can take 50–300 ms; never block the protocol thread.
            tauri::async_runtime::spawn_blocking(move || {
                let response = match renderer.render(&state, &fp, bucket) {
                    Some(bytes) => png_response(bytes.to_vec()),
                    None => not_found(),
                };
                responder.respond(response);
            });
        })
        .plugin(tauri_plugin_android_fs::init())
        .plugin(tauri_plugin_system_bars::init())
        .plugin(tauri_plugin_spellcheck::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                .build(),
        )
        .setup(|app| {
            let handle = app.handle().clone();
            let (cache, pkgdir) = packages_dirs(&handle);
            // The world starts with embedded fonts only so setup never touches
            // the filesystem or (worse) does blocking SAF plugin calls on the
            // main thread — that stalled the whole app at startup whenever a
            // fonts folder had been picked. The full font set loads on a
            // background thread and is swapped in when ready.
            let index_cache_dir = handle
                .path()
                .app_cache_dir()
                .ok()
                .map(|dir| dir.join("package-index"));
            let world = Arc::new(MobileWorld::new(cache, pkgdir, index_cache_dir));
            world.start_package_index_refresh();
            app.manage(world.clone());
            fonts::load_in_background(handle, world);
            app.manage(Arc::new(CompileState::default()));
            app.manage(Arc::new(Renderer::new()));
            app.manage(Arc::new(WorkspaceState::default()));
            // Starts watching once a workspace is opened; there is
            // nothing to watch before that.
            app.manage(Arc::new(WatcherState::default()));
            let ext_mgr = Arc::new(extensions::ExtensionManager::new(app.handle().clone()));
            ext_mgr.load_in_background();
            app.manage(ext_mgr);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            document::take_open_files,
            document::pick_document,
            document::open_document,
            commands::app::get_typst_version,
            commands::app::get_release_notes,
            commands::app::check_for_update,
            commands::workspace::list_workspaces,
            commands::workspace::create_workspace,
            commands::workspace::add_folder_workspace,
            commands::workspace::get_workspace_location,
            commands::workspace::pick_workspace_location,
            commands::workspace::move_workspace_to_folder,
            commands::workspace::move_workspace_to_app,
            commands::workspace::get_sync_status,
            commands::workspace::set_sync_paused,
            commands::workspace::stop_folder_sync,
            commands::workspace::delete_workspace,
            commands::workspace::open_workspace,
            commands::workspace::get_file_tree,
            commands::workspace::rescan_workspace,
            commands::workspace::set_main_file,
            commands::workspace::set_last_file,
            commands::workspace::set_open_tabs,
            commands::workspace::pick_fonts_dir,
            commands::workspace::clear_fonts_dir,
            commands::workspace::get_fonts_status,
            commands::workspace::create_file,
            commands::workspace::create_folder,
            commands::workspace::rename_entry,
            commands::workspace::move_entry,
            commands::workspace::delete_entry,
            commands::editor::read_file,
            commands::editor::save_file,
            commands::editor::get_completions,
            commands::compile::compile,
            commands::cursor::page_for_cursor,
            commands::click::jump_from_click,
            commands::format::format_typst_source,
            commands::format::format_typst_cursor_virtual,
            commands::spell::spell_check,
            commands::spell::spell_suggest,
            commands::export::export_pdf,
            commands::export::export_png,
            commands::export::export_svg,
            commands::export::export_html,
            commands::export::export_for_share,
            commands::export::export_pdf_to_uri,
            commands::export::export_pdf_to_cache_file,
            commands::export::export_workspace,
            commands::extensions::extensions_list,
            commands::extensions::extensions_reload,
            commands::extensions::extensions_set_enabled,
            commands::extensions::extensions_trust_workspace,
            commands::extensions::extensions_run_command,
            commands::extensions::extensions_run_paste,
            commands::extensions::extensions_set_setting,
            commands::extensions::extensions_reset_settings,
            commands::extensions::extensions_set_paste_order,
            commands::extensions::extensions_get_source,
            commands::extensions::extensions_install_from_github,
            commands::extensions::extensions_uninstall,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, _event| {
            #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
            if let tauri::RunEvent::Opened { urls } = _event {
                use tauri::Emitter;
                let state = _app.state::<document::FileOpenState>();
                let mut pending = state.0.lock();
                pending.extend(
                    urls.into_iter()
                        .filter(|url| matches!(url.scheme(), "content" | "file"))
                        .map(|url| url.to_string()),
                );
                drop(pending);
                let _ = _app.emit("app:open-files", ());
            }
        });
}
