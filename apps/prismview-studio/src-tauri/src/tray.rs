//! Pausa manual e ícone do motor na bandeja (o Studio não tem ícone próprio).

#[allow(unused_imports)]
use super::*;

pub(crate) fn apply_manual_pause_inner(app: &AppHandle, state: &SharedState, paused: bool) -> Result<(), String> {
    let any_vis = {
        let mut st = state.lock().map_err(|e| e.to_string())?;
        st.manual_paused = paused;
        st.force_vis_resync = true;
        vis_events::mark_dirty();
        save_session_from_state(&st);
        !paused && st.desktop_visible
    };
    let reason = if paused { "manual_pause" } else { "resumed" };
    // Propaga pausa/retomada ao motor nativo em background (não bloqueia a UI).
    std::thread::spawn(move || native_engine::set_paused(paused));
    if app.get_webview_window("main").is_some() {
        let _ = app.emit_to(
            "main",
            "prism://visibility-changed",
            VisibilityEventPayload {
                visible: any_vis,
                reason: reason.to_string(),
            },
        );
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn set_engine_paused(
    app: AppHandle,
    state: tauri::State<'_, SharedState>,
    paused: bool,
) -> Result<RuntimeStateDto, String> {
    let state_arc = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || {
        apply_manual_pause_inner(&app, &state_arc, paused)?;
        let st = state_arc.lock().map_err(|e| e.to_string())?;
        Ok(build_runtime_state(&st))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) fn get_engine_tray_enabled() -> Result<bool, String> {
    Ok(native_engine::get_tray_enabled())
}

#[tauri::command]
pub(crate) async fn set_engine_tray_visible(visible: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || native_engine::set_tray_visible(visible))
        .await
        .map_err(|e| format!("tray_visible_task: {e}"))?
}
