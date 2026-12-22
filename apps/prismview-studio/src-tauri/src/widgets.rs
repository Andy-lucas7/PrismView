//! Widgets fixados: janelas do motor nativo. `native/active_widgets.json` (gravado pelo motor) é
//! a fonte de verdade; uma cópia extra do mesmo projeto usa o id `<projeto>.copyN`.

#[allow(unused_imports)]
use super::*;
use native_engine::{NativeEngine, SharedEngine};

const COPY_MARK: &str = ".copy";

/// Projeto de uma instância (`abc.copy2` → `abc`).
pub(crate) fn project_of(instance: &str) -> &str {
    match instance.rsplit_once(COPY_MARK) {
        Some((project, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => project,
        _ => instance,
    }
}

/// `(id da instância, travado)` de tudo que está fixado.
pub(crate) fn instances() -> Vec<(String, bool)> {
    native_engine::persisted_widgets()
        .iter()
        .filter_map(|w| {
            let id = w.get("id")?.as_str()?.to_string();
            Some((id, w.get("locked").and_then(Value::as_bool).unwrap_or(false)))
        })
        .collect()
}

fn instances_of(project_id: &str) -> Vec<String> {
    instances().into_iter().map(|(id, _)| id).filter(|id| project_of(id) == project_id).collect()
}

fn next_copy_id(project_id: &str, existing: &[String]) -> String {
    if !existing.iter().any(|id| id == project_id) {
        return project_id.to_string();
    }
    (2u32..)
        .map(|n| format!("{project_id}{COPY_MARK}{n}"))
        .find(|id| !existing.contains(id))
        .unwrap_or_else(|| project_id.to_string())
}

fn monitor_scale() -> impl Fn(i32, i32) -> f64 {
    let monitors = desktop_host::enumerate_monitors();
    move |x, y| {
        let id = desktop_host::monitor_id_for_point(&monitors, x, y);
        monitors
            .iter()
            .find(|m| Some(&m.id) == id.as_ref())
            .map_or(1.0, |m| f64::from(m.scale_factor))
    }
}

fn project_id(project: &Value) -> Result<&str, String> {
    project.get("id").and_then(Value::as_str).ok_or_else(|| "Widget sem id".to_string())
}

/// Reenvia o projeto salvo a todas as instâncias fixadas (sem instâncias: nada).
pub(crate) fn sync_pinned_project(engine: &NativeEngine, project: &Value) -> Result<(), String> {
    let pinned = instances_of(project_id(project)?);
    if pinned.is_empty() {
        return Ok(());
    }
    let scale = monitor_scale();
    for id in pinned {
        engine.upsert_widget(&id, project, &scale)?;
    }
    Ok(())
}

/// Fixa a primeira instância; se já houver, só atualiza todas.
pub(crate) fn pin_project(engine: &NativeEngine, project: &Value) -> Result<(), String> {
    let id = project_id(project)?;
    if instances_of(id).is_empty() {
        engine.upsert_widget(id, project, monitor_scale())
    } else {
        sync_pinned_project(engine, project)
    }
}

/// Mais uma cópia do mesmo widget, deslocada para não nascer em cima da anterior.
fn add_copy(engine: &NativeEngine, project: &Value) -> Result<(), String> {
    let id = project_id(project)?;
    let existing = instances_of(id);
    let copy = next_copy_id(id, &existing);
    let mut shifted = project.clone();
    let offset = 32.0 * existing.len() as f64;
    if let Some(widget) = shifted.get_mut("widget").and_then(Value::as_object_mut) {
        for key in ["posX", "posY"] {
            let at = widget.get(key).and_then(Value::as_f64).unwrap_or(120.0);
            widget.insert(key.to_string(), Value::from(at + offset));
        }
    }
    engine.upsert_widget(&copy, &shifted, monitor_scale())?;
    // A memória guarda o projeto real: o deslocamento é do desktop, não uma edição.
    engine.remember_widget(&copy, project);
    Ok(())
}

pub(crate) fn unpin_project(engine: &NativeEngine, project_id: &str) -> Result<(), String> {
    for id in instances_of(project_id) {
        engine.remove_widget(&id)?;
    }
    Ok(())
}

/// Início do Studio: fixa no motor o que a sessão antiga (WebView) tinha e memoriza o que já
/// está no ar. Devolve os ids que não puderam migrar (voltam para a sessão).
pub(crate) fn restore_pinned(engine: &NativeEngine, legacy: Vec<String>) -> Vec<String> {
    for (id, _) in instances() {
        if let Some(project) = load_project_from_disk(project_of(&id)) {
            engine.remember_widget(&id, &project);
        }
    }
    let mut failed = Vec::new();
    for id in legacy {
        let Some(project) = load_project_from_disk(&id) else {
            continue;
        };
        if let Err(err) = pin_project(engine, &project) {
            eprintln!("[prismview-studio] migrar widget {id}: {err}");
            failed.push(id);
        }
    }
    failed
}

async fn run(
    state: tauri::State<'_, SharedState>,
    engine: tauri::State<'_, SharedEngine>,
    job: impl FnOnce(&NativeEngine) -> Result<(), String> + Send + 'static,
) -> Result<RuntimeStateDto, String> {
    let state_arc = Arc::clone(state.inner());
    let engine_arc = Arc::clone(engine.inner());
    tauri::async_runtime::spawn_blocking(move || {
        job(&engine_arc)?;
        let st = state_arc.lock().map_err(|e| e.to_string())?;
        Ok(build_runtime_state(&st))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn pin_standalone_widget(
    state: tauri::State<'_, SharedState>,
    engine: tauri::State<'_, SharedEngine>,
    project: Value,
) -> Result<RuntimeStateDto, String> {
    run(state, engine, move |e| {
        pin_project(e, &project)?;
        ensure_engine_login_autostart();
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn add_widget_copy(
    state: tauri::State<'_, SharedState>,
    engine: tauri::State<'_, SharedEngine>,
    project: Value,
) -> Result<RuntimeStateDto, String> {
    run(state, engine, move |e| add_copy(e, &project)).await
}

#[tauri::command]
pub(crate) async fn unpin_standalone_widget(
    state: tauri::State<'_, SharedState>,
    engine: tauri::State<'_, SharedEngine>,
    widget_id: String,
) -> Result<RuntimeStateDto, String> {
    run(state, engine, move |e| unpin_project(e, &widget_id)).await
}

#[tauri::command]
pub(crate) async fn set_widget_locked(
    state: tauri::State<'_, SharedState>,
    engine: tauri::State<'_, SharedEngine>,
    widget_id: String,
    locked: bool,
) -> Result<RuntimeStateDto, String> {
    run(state, engine, move |e| {
        if let Some(mut project) = load_project_from_disk(&widget_id) {
            if let Some(widget) = project.get_mut("widget").and_then(Value::as_object_mut) {
                widget.insert("locked".to_string(), Value::Bool(locked));
            }
            save_project_inner(project)?;
        }
        for id in instances_of(&widget_id) {
            e.set_widget_locked(&id, locked)?;
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_ids_round_trip() {
        assert_eq!(project_of("a.b.copy12"), "a.b");
        assert_eq!(project_of("my.copy"), "my.copy");
        assert_eq!(next_copy_id("w", &[]), "w");
        assert_eq!(next_copy_id("w", &["w".into(), "w.copy2".into()]), "w.copy3");
    }
}
