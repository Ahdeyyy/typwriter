//! Async Tauri IPC commands for the mobile Typst-scripted extension system.
//!
//! Every command is `async` and hops blocking filesystem, network, or Typst
//! evaluation work onto `spawn_blocking` so the Android UI thread never stalls.

use std::sync::Arc;

use serde_json::Value as JsonValue;
use tauri::State;

use crate::extensions::effects::EditorEffectPayload;
use crate::extensions::github::ExtensionInstallResult;
use crate::extensions::{ExtensionInfo, ExtensionManager, ExtensionSourcePreview};

#[tauri::command]
pub async fn extensions_list(
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<Vec<ExtensionInfo>, String> {
    Ok(mgr.list())
}

#[tauri::command]
pub async fn extensions_reload(
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<Vec<ExtensionInfo>, String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        mgr.reload();
        mgr.list()
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn extensions_set_enabled(
    id: String,
    enabled: bool,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.set_enabled(&id, enabled))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extensions_trust_workspace(
    id: String,
    content_hash: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.trust_workspace_extension(&id, &content_hash))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extensions_run_command(
    ext_id: String,
    command_id: String,
    ctx: JsonValue,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<EditorEffectPayload, String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.run_command(&ext_id, &command_id, ctx))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extensions_run_paste(
    ctx: JsonValue,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<EditorEffectPayload, String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.run_paste(ctx))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extensions_set_setting(
    id: String,
    key: String,
    value: JsonValue,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.set_setting(&id, &key, value))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extensions_reset_settings(
    id: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.reset_settings(&id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extensions_set_paste_order(
    order: Vec<String>,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.set_paste_order(order))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extensions_get_source(
    id: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<ExtensionSourcePreview, String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.get_source(&id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extensions_install_from_github(
    url: String,
    scope: String,
    replace: bool,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<ExtensionInstallResult, String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.install_from_github(&url, &scope, replace))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extensions_uninstall(
    id: String,
    mgr: State<'_, Arc<ExtensionManager>>,
) -> Result<(), String> {
    let mgr = mgr.inner().clone();
    tauri::async_runtime::spawn_blocking(move || mgr.uninstall(&id))
        .await
        .map_err(|e| e.to_string())?
}
