//! Tauri IPC commands for the Typst-scripted extension system.

use std::sync::Arc;

use serde_json::Value as JsonValue;
use tauri::State;

use crate::compiler::PreviewPipeline;
use crate::extensions::effects::{
    EditorEffectPayload, ElementAnimationSpec, PresentationPlan, SlideTransitionSpec,
};
use crate::extensions::github::ExtensionInstallResult;
use crate::extensions::{
    ExtensionInfo, ExtensionManager, ExtensionScaffoldResult, ExtensionSourcePreview,
};

#[tauri::command]
pub fn extensions_list(mgr: State<'_, Arc<ExtensionManager>>) -> Vec<ExtensionInfo> {
    mgr.list()
}

#[tauri::command(async)]
pub fn extensions_reload(mgr: State<'_, Arc<ExtensionManager>>) -> Vec<ExtensionInfo> {
    mgr.reload();
    mgr.list()
}

#[tauri::command(async)]
pub fn extensions_set_enabled(
    id: String,
    enabled: bool,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    mgr.set_enabled(&id, enabled)
}

#[tauri::command(async)]
pub fn extensions_trust_workspace(
    id: String,
    content_hash: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    mgr.trust_workspace_extension(&id, &content_hash)
}

#[tauri::command(async)]
pub fn extensions_run_command(
    ext_id: String,
    command_id: String,
    ctx: JsonValue,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<EditorEffectPayload, String> {
    mgr.run_command(&ext_id, &command_id, ctx)
}

#[tauri::command(async)]
pub fn extensions_run_paste(
    ctx: JsonValue,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<EditorEffectPayload, String> {
    mgr.run_paste(ctx)
}

#[tauri::command(async)]
pub fn extensions_presentation_plan(
    mgr: State<'_, Arc<ExtensionManager>>,
    pipeline: State<'_, Arc<PreviewPipeline>>,
) -> Result<PresentationPlan, String> {
    let Some(doc) = pipeline.last_document.lock().clone() else {
        return Ok(PresentationPlan::default());
    };
    mgr.presentation_plan(&doc)
}

#[tauri::command(async)]
pub fn extensions_presentation_transition(
    from_page: usize,
    to_page: usize,
    direction: String,
    mgr: State<'_, Arc<ExtensionManager>>,
    pipeline: State<'_, Arc<PreviewPipeline>>,
) -> Result<Option<SlideTransitionSpec>, String> {
    let Some(doc) = pipeline.last_document.lock().clone() else {
        return Ok(None);
    };
    mgr.presentation_transition(&doc, from_page, to_page, &direction)
}

#[tauri::command(async)]
pub fn extensions_presentation_animate(
    page: usize,
    step: usize,
    mgr: State<'_, Arc<ExtensionManager>>,
    pipeline: State<'_, Arc<PreviewPipeline>>,
) -> Result<Vec<ElementAnimationSpec>, String> {
    let Some(doc) = pipeline.last_document.lock().clone() else {
        return Ok(Vec::new());
    };
    mgr.presentation_animate_elements(&doc, page, step)
}

#[tauri::command(async)]
pub fn extensions_open_dir(mgr: State<'_, Arc<ExtensionManager>>) -> Result<String, String> {
    let dir = mgr.user_extensions_dir()?;
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create extensions directory: {e}"))?;
    Ok(dir.to_string_lossy().into_owned())
}

#[tauri::command(async)]
pub fn extensions_reveal_path(
    path: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    mgr.reveal_extension_path(&path)
}

#[tauri::command(async)]
pub fn extensions_set_setting(
    id: String,
    key: String,
    value: JsonValue,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    mgr.set_setting(&id, &key, value)
}

#[tauri::command(async)]
pub fn extensions_reset_settings(
    id: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    mgr.reset_settings(&id)
}

#[tauri::command(async)]
pub fn extensions_set_paste_order(
    order: Vec<String>,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    mgr.set_paste_order(order)
}

#[tauri::command(async)]
pub fn extensions_create_scaffold(
    id: String,
    name: String,
    template: String,
    scope: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<ExtensionScaffoldResult, String> {
    mgr.create_scaffold(&id, &name, &template, &scope)
}

#[tauri::command(async)]
pub fn extensions_fork_builtin(
    id: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<ExtensionScaffoldResult, String> {
    mgr.fork_builtin(&id)
}

#[tauri::command(async)]
pub fn extensions_get_source(
    id: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<ExtensionSourcePreview, String> {
    mgr.get_source(&id)
}

#[tauri::command(async)]
pub fn extensions_install_from_github(
    url: String,
    scope: String,
    replace: bool,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<ExtensionInstallResult, String> {
    mgr.install_from_github(&url, &scope, replace)
}
