// Tauri commands for controlling the live preview (recompile trigger, zoom).

use std::sync::Arc;

use log::{debug, error, info};
use tauri::State;

use crate::{
    compiler::{CompileReason, PageSvgResponse, PreviewPipeline},
    workspace::WorkspaceState,
};

#[tauri::command]
pub fn trigger_preview(
    reason: Option<CompileReason>,
    pipeline: State<'_, Arc<PreviewPipeline>>,
) -> Result<(), String> {
    let reason = reason.unwrap_or_default();
    debug!("trigger_preview: called reason={reason:?}");
    pipeline.request_compile(reason);
    Ok(())
}

#[tauri::command]
pub fn set_zoom(scale: f32, workspace: State<'_, Arc<WorkspaceState>>) -> Result<(), String> {
    debug!("set_zoom: scale={scale}");
    if !scale.is_finite() || scale <= 0.0 || scale > 16.0 {
        let e = format!("zoom must be in (0, 16], got {scale}");
        error!("set_zoom: err=\"{e}\"");
        return Err(e);
    }
    workspace.set_zoom(scale);
    info!("set_zoom: ok scale={scale}");
    Ok(())
}

#[tauri::command]
pub fn get_zoom(workspace: State<'_, Arc<WorkspaceState>>) -> f32 {
    let zoom = workspace.get_zoom();
    debug!("get_zoom: returning {zoom}");
    zoom
}

#[tauri::command]
pub fn set_visible_page(page: usize, pipeline: State<'_, Arc<PreviewPipeline>>) {
    pipeline.set_visible_page(page);
}

#[tauri::command(async)]
pub fn sync_preview(pipeline: State<'_, Arc<PreviewPipeline>>) -> Result<(), String> {
    pipeline.emit_current_state();
    Ok(())
}

#[tauri::command(async)]
pub fn get_page_svg(
    page: usize,
    id_prefix: Option<String>,
    pipeline: State<'_, Arc<PreviewPipeline>>,
) -> Result<PageSvgResponse, String> {
    pipeline.page_svg_inline(page, id_prefix.as_deref())
}
