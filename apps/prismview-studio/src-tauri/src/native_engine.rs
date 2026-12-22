//! Controle do motor nativo (`prismview-engine.exe --native`, wgpu + WorkerW).
//!
//! O Studio só inicia/para o processo e conversa por named pipe (JSON, 1 mensagem por
//! pedido, mesmo protocolo de `prism-core::schema::IpcRequest/IpcResponse`). Este crate não
//! depende de `prism-core`: os pedidos são montados como `serde_json::Value`.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::State;

const PIPE_PATH: &str = r"\\.\pipe\prismview_ipc";
const ENGINE_EXE: &str = "prismview-engine.exe";
/// O motor sobrevive ao Studio: processo destacado, sem console e em grupo próprio.
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const ACTIVE_SCENE_FILE: &str = "active_scene.json";
/// Widgets nativos persistidos pelo motor (mesmo formato de `prism-core::ActiveWidgetsFile`).
const ACTIVE_WIDGETS_FILE: &str = "active_widgets.json";
/// Cenas dos widgets nativos (`native/widgets/<id>.json`).
const WIDGET_SCENES_DIR: &str = "widgets";
/// Preferência de energia lida pelo motor ao iniciar (mesmo arquivo que ele grava no IPC).
const POWER_PREFERENCE_FILE: &str = "power_preference.txt";
/// Preferência de exibição da engine na bandeja do sistema (`"1"` / `"0"`, padrão: `"1"`).
const TRAY_ENABLED_FILE: &str = "tray_enabled.txt";
/// Sincronizar papel de parede real do Windows (imagem limpa sem HUD) ao aplicar (`"1"` / `"0"`, padrão: `"0"`).
const SYNC_WINDOWS_WALLPAPER_FILE: &str = "sync_windows_wallpaper.txt";
/// Marcador: o usuário desligou o início com o Windows (não reativar sozinho no "Aplicar").
const AUTOSTART_OPT_OUT_FILE: &str = "autostart_disabled";
/// Valor em `HKCU\...\Run` que sobe o motor no login.
pub const ENGINE_RUN_VALUE: &str = "PrismViewEngine";
const POWER_PREFERENCES: [&str; 5] = ["AUTO", "NORMAL", "ECO", "ULTRA", "FROZEN"];
/// Win32 `ERROR_PIPE_BUSY`: o servidor está vivo e reciclando a instância do pipe.
const ERROR_PIPE_BUSY: i32 = 231;
const PIPE_CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
/// Espera máxima por uma instância livre quando o pipe responde BUSY (motor vivo, ocupado).
const PIPE_BUSY_WAIT: Duration = Duration::from_millis(2000);
/// Prefixo de erro: motor vivo porém ocupado. Nunca justifica subir outro processo.
const ENGINE_BUSY: &str = "engine_busy";
const PIPE_RETRY_INTERVAL: Duration = Duration::from_millis(12);
const START_POLL_INTERVAL: Duration = Duration::from_millis(15);
const START_TIMEOUT: Duration = Duration::from_secs(8);
const STOP_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct NativeEngine {
    child: Mutex<Option<Child>>,
    /// Serializa escrita de `active_scene.json` + `LOAD_SCENE_FILE` (evita corrida entre autosave e clique).
    apply_lock: Mutex<()>,
    /// Export `.prism` em background coalescido (último projeto vence, sem travar "Aplicar").
    pending_export: Mutex<Option<Value>>,
    export_worker_active: AtomicBool,
    /// Último lugar pedido pelo **projeto** para cada widget: decide, campo a campo, se vale a
    /// edição no Studio ou o que o usuário fez no desktop (arrasto, tamanho, menu do widget).
    widget_sent: Mutex<HashMap<String, WidgetPlacement>>,
}

/// Lugar e opções de um widget. No projeto: `x/y` físicos e `width/height` lógicos; no motor,
/// tudo físico.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetPlacement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub always_on_top: bool,
    pub locked: bool,
    pub click_through: bool,
}

/// Menor/maior lado lógico de um widget fixado.
pub const WIDGET_MIN_SIDE: f64 = 48.0;
pub const WIDGET_MAX_SIDE: f64 = 2000.0;

impl WidgetPlacement {
    pub fn from_project(project: &Value) -> Self {
        let num = |key: &str, default: f64| {
            project.pointer(&format!("/widget/{key}")).and_then(Value::as_f64).unwrap_or(default)
        };
        let flag = |key: &str| {
            project.pointer(&format!("/widget/{key}")).and_then(Value::as_bool).unwrap_or(false)
        };
        Self {
            x: num("posX", 120.0).round() as i32,
            y: num("posY", 120.0).round() as i32,
            width: num("width", 460.0).clamp(WIDGET_MIN_SIDE, WIDGET_MAX_SIDE).round() as u32,
            height: num("height", 240.0).clamp(WIDGET_MIN_SIDE, WIDGET_MAX_SIDE).round() as u32,
            always_on_top: flag("alwaysOnTop"),
            locked: flag("locked"),
            click_through: flag("clickThrough"),
        }
    }

    fn from_engine(v: &Value) -> Option<Self> {
        let int = |key: &str| v.get(key).and_then(Value::as_i64);
        let flag = |key: &str| v.get(key).and_then(Value::as_bool).unwrap_or(false);
        Some(Self {
            x: int("x")? as i32,
            y: int("y")? as i32,
            width: int("width")? as u32,
            height: int("height")? as u32,
            always_on_top: flag("always_on_top"),
            locked: flag("locked"),
            click_through: flag("click_through"),
        })
    }
}

/// Junta o que o projeto pede com o que está no desktop. Um campo do projeto só vence se mudou
/// desde o último envio (ou se o widget ainda não existe). `scale` = DPI do monitor de destino.
pub fn merge_placement(
    project: &WidgetPlacement,
    sent: Option<&WidgetPlacement>,
    current: Option<&WidgetPlacement>,
    scale: f64,
) -> WidgetPlacement {
    let physical = |v: u32| (f64::from(v) * scale.max(0.5)).round() as u32;
    let Some(current) = current else {
        return WidgetPlacement { width: physical(project.width), height: physical(project.height), ..*project };
    };
    let changed = |f: fn(&WidgetPlacement) -> (i64, i64)| sent.is_some_and(|s| f(s) != f(project));
    let mut out = *current;
    if changed(|p| (p.x.into(), p.y.into())) {
        (out.x, out.y) = (project.x, project.y);
    }
    if changed(|p| (p.width.into(), p.height.into())) {
        (out.width, out.height) = (physical(project.width), physical(project.height));
    }
    if changed(|p| (p.always_on_top.into(), 0)) {
        out.always_on_top = project.always_on_top;
    }
    if changed(|p| (p.locked.into(), 0)) {
        out.locked = project.locked;
    }
    if changed(|p| (p.click_through.into(), 0)) {
        out.click_through = project.click_through;
    }
    out
}

pub type SharedEngine = Arc<NativeEngine>;

fn exchange_pipe(mut pipe: fs::File, payload: &[u8]) -> Result<Value, String> {
    pipe.write_all(payload).map_err(|e| format!("pipe_write: {e}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let read = pipe.read(&mut buf).map_err(|e| format!("pipe_read: {e}"))?;
    if read == 0 {
        return Err("pipe_closed".into());
    }
    let response: Value =
        serde_json::from_slice(&buf[..read]).map_err(|e| format!("invalid_response: {e}"))?;
    if response.get("status").and_then(Value::as_str) == Some("ERROR") {
        let message = response
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("engine_error");
        return Err(message.to_string());
    }
    Ok(response)
}

#[link(name = "kernel32")]
extern "system" {
    fn WaitNamedPipeW(name: *const u16, timeout_ms: u32) -> i32;
}

/// Bloqueia até haver instância livre do pipe (ou `timeout`). `false` = continua ocupado/ausente.
fn wait_named_pipe(pipe_path: &str, timeout: Duration) -> bool {
    let wide: Vec<u16> = pipe_path.encode_utf16().chain(std::iter::once(0)).collect();
    let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX).max(1);
    // SAFETY: `wide` termina em NUL e vive até o fim da chamada.
    unsafe { WaitNamedPipeW(wide.as_ptr(), ms) != 0 }
}

/// `true` se o erro indica motor vivo porém ocupado (não subir outro processo).
fn is_engine_busy(err: &str) -> bool {
    err.starts_with(ENGINE_BUSY)
}

/// Tentativa instantânea em `pipe_path`: falha imediatamente (< 1ms) se o pipe não existe.
/// `ERROR_PIPE_BUSY` = motor vivo: espera instância livre com `WaitNamedPipeW` (até 2 s) e, se
/// continuar ocupado, devolve `engine_busy` (nunca "fora do ar").
fn pipe_try_once_at(pipe_path: &str, request: &Value) -> Result<Value, String> {
    let payload = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + PIPE_BUSY_WAIT;
    let pipe = loop {
        match OpenOptions::new().read(true).write(true).open(pipe_path) {
            Ok(file) => break file,
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() || !wait_named_pipe(pipe_path, remaining) {
                    return Err(format!("{ENGINE_BUSY}: {err}"));
                }
            }
            Err(err) => return Err(format!("engine_unreachable: {err}")),
        }
    };
    exchange_pipe(pipe, &payload)
}

fn pipe_try_once(request: &Value) -> Result<Value, String> {
    pipe_try_once_at(PIPE_PATH, request)
}

/// Envia um pedido com retentativa curta (usar quando o motor já deveria estar respondendo).
fn pipe_request(request: &Value) -> Result<Value, String> {
    let payload = serde_json::to_vec(request).map_err(|e| e.to_string())?;

    // Entre uma conexão e outra o servidor recria a instância do pipe: tenta com polling curto.
    let deadline = Instant::now() + PIPE_CONNECT_TIMEOUT;
    let pipe = loop {
        match OpenOptions::new().read(true).write(true).open(PIPE_PATH) {
            Ok(file) => break file,
            Err(err) if Instant::now() >= deadline => {
                return Err(format!("engine_unreachable: {err}"));
            }
            Err(_) => sleep(PIPE_RETRY_INTERVAL),
        }
    };

    exchange_pipe(pipe, &payload)
}

/// Data de modificação de um executável (s desde 1970), como o motor reporta em `exe_stamp`.
fn exe_stamp_of(path: &Path) -> Result<u64, String> {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .map_err(|e| e.to_string())?
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|e| e.to_string())
}

fn engine_exe() -> Result<PathBuf, String> {
    if let Some(custom) = std::env::var_os("PRISMVIEW_ENGINE_EXE") {
        let path = PathBuf::from(custom);
        return if path.is_file() {
            Ok(path)
        } else {
            Err(format!("PRISMVIEW_ENGINE_EXE inválido: {}", path.display()))
        };
    }
    // Dev e release compartilham a pasta `target/<perfil>/` com o Studio.
    let sibling = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .map(|dir| dir.join(ENGINE_EXE));
    match sibling {
        Some(path) if path.is_file() => Ok(path),
        _ => Err(format!(
            "{ENGINE_EXE} não encontrado ao lado do Studio (rode `cargo build -p prismview-engine`)"
        )),
    }
}

/// `%APPDATA%\PrismView\native`: estado lido pelo próprio motor (cena ativa, preferência de energia).
fn state_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("APPDATA").ok_or("APPDATA ausente")?;
    let dir = PathBuf::from(base).join("PrismView").join("native");
    fs::create_dir_all(&dir).map_err(|e| format!("native_state_dir: {e}"))?;
    Ok(dir)
}

/// Linha de comando do login: `--login` faz o motor sair na hora se não houver cena ativa
/// (não cobre o wallpaper do Windows com preto).
pub fn login_command() -> Result<String, String> {
    Ok(format!("\"{}\" --native --login", engine_exe()?.display()))
}

pub fn autostart_opted_out() -> bool {
    state_dir().map(|d| d.join(AUTOSTART_OPT_OUT_FILE).is_file()).unwrap_or(false)
}

pub fn set_autostart_opt_out(opt_out: bool) {
    let Ok(dir) = state_dir() else {
        return;
    };
    let marker = dir.join(AUTOSTART_OPT_OUT_FILE);
    if opt_out {
        if let Err(e) = crate::atomic_fs::write_atomic(&marker, b"1", false) {
            eprintln!("[native_engine] autostart_opt_out: {e}");
        }
    } else {
        crate::atomic_fs::log_io("remove_file", fs::remove_file(marker));
    }
}

/// Há cena aplicada que o motor relê sozinho (login / reinício).
pub fn has_active_scene() -> bool {
    state_dir().map(|d| d.join(ACTIVE_SCENE_FILE).is_file()).unwrap_or(false)
}

/// Widgets fixados, como o motor os persistiu (posição após arrasto incluída).
pub fn persisted_widgets() -> Vec<Value> {
    state_dir()
        .ok()
        .and_then(|d| fs::read_to_string(d.join(ACTIVE_WIDGETS_FILE)).ok())
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.get("widgets").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

pub fn has_active_widgets() -> bool {
    !persisted_widgets().is_empty()
}

/// Mesmo critério do motor (`NativeWidgetSpec::is_valid_id`): vira nome de arquivo/janela.
pub fn is_valid_widget_id(id: &str) -> bool {
    !id.trim().is_empty()
        && id.len() <= 128
        && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && id != "."
        && id != ".."
}

/// Tira `id` do `active_widgets.json` (motor fora do ar) e apaga a cena dele.
fn remove_persisted_widget(id: &str) -> Result<(), String> {
    let dir = state_dir()?;
    let path = dir.join(ACTIVE_WIDGETS_FILE);
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(mut v) = serde_json::from_str::<Value>(&raw) {
            if let Some(list) = v.get_mut("widgets").and_then(Value::as_array_mut) {
                list.retain(|w| w.get("id").and_then(Value::as_str) != Some(id));
                let empty = list.is_empty();
                if empty {
                    crate::atomic_fs::log_io("remove_file", fs::remove_file(&path));
                } else {
                    let bytes = serde_json::to_vec_pretty(&v).map_err(|e| e.to_string())?;
                    crate::atomic_fs::write_atomic(&path, &bytes, false)
                        .map_err(|e| format!("active_widgets_write: {e}"))?;
                }
            }
        }
    }
    crate::atomic_fs::log_io("remove_file", fs::remove_file(dir.join(WIDGET_SCENES_DIR).join(format!("{id}.json"))));
    Ok(())
}

/// Remove o wallpaper nativo (`CLEAR_WALLPAPER`: widgets nativos seguem no ar; sem eles o motor
/// encerra e o Windows volta a pintar o próprio fundo) e apaga a cena ativa para o login seguinte
/// não reaplicar. Não precisa do handle do processo filho.
pub fn clear_desktop() -> Result<(), String> {
    if pipe_try_once(&json!({ "cmd": "CLEAR_WALLPAPER" })).is_err() {
        // Motor antigo (sem o comando) ou fora do ar.
        let _ = pipe_try_once(&json!({ "cmd": "SHUTDOWN" }));
    }
    let dir = state_dir()?;
    match fs::remove_file(dir.join(ACTIVE_SCENE_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("native_scene_remove: {e}")),
    }
}

/// Pausa ou retoma o motor nativo se estiver rodando (tentativa instantânea, sem bloquear).
pub fn set_paused(paused: bool) {
    let _ = pipe_try_once(&json!({ "cmd": "SET_PAUSED", "paused": paused }));
}

/// Lê a preferência persistida de ícone da engine na bandeja (padrão: `true`).
pub fn get_tray_enabled() -> bool {
    let Ok(dir) = state_dir() else {
        return true;
    };
    match fs::read_to_string(dir.join(TRAY_ENABLED_FILE)) {
        Ok(raw) => {
            let t = raw.trim();
            !(t == "0" || t.eq_ignore_ascii_case("false") || t.eq_ignore_ascii_case("off"))
        }
        Err(_) => true,
    }
}

/// Persiste a visibilidade da bandeja da engine e sincroniza em tempo real via IPC se rodando.
pub fn set_tray_visible(visible: bool) -> Result<bool, String> {
    let path = state_dir()?.join(TRAY_ENABLED_FILE);
    crate::atomic_fs::write_atomic(&path, if visible { b"1" } else { b"0" }, false)
        .map_err(|e| format!("tray_enabled_write: {e}"))?;
    let _ = pipe_try_once(&json!({ "cmd": "SET_TRAY_VISIBLE", "visible": visible }));
    Ok(visible)
}

/// Lê a preferência persistida de atualizar o papel de parede real do Windows (padrão: `false`).
pub fn sync_windows_wallpaper_enabled() -> bool {
    let Ok(dir) = state_dir() else {
        return false;
    };
    match fs::read_to_string(dir.join(SYNC_WINDOWS_WALLPAPER_FILE)) {
        Ok(raw) => {
            let t = raw.trim();
            t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("on")
        }
        Err(_) => false,
    }
}

/// Persiste a preferência de atualizar o papel de parede real do Windows e notifica a engine via IPC.
pub fn save_sync_windows_wallpaper(enabled: bool) -> Result<bool, String> {
    let path = state_dir()?.join(SYNC_WINDOWS_WALLPAPER_FILE);
    crate::atomic_fs::write_atomic(&path, if enabled { b"1" } else { b"0" }, false)
        .map_err(|e| format!("sync_windows_wallpaper_write: {e}"))?;
    let _ = pipe_try_once(&json!({
        "cmd": "SET_SYNC_WINDOWS_WALLPAPER",
        "enabled": enabled,
    }));
    Ok(enabled)
}

/// Agenda a atualização do `.prism` em `packages/` numa única thread em background (coalescida:
/// aplicações rápidas em sequência só compactam o estado mais recente, sem bloquear o "Aplicar").
fn schedule_background_archive(engine: &SharedEngine, project: Value) {
    if let Ok(mut slot) = engine.pending_export.lock() {
        *slot = Some(project);
    }
    if engine
        .export_worker_active
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let engine_bg = Arc::clone(engine);
    std::thread::spawn(move || loop {
        let next = engine_bg
            .pending_export
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        match next {
            Some(proj) => {
                if let Err(err) = crate::export_prism_archive_sync(proj, None) {
                    eprintln!("[native_engine] export background .prism: {err}");
                }
            }
            None => {
                engine_bg.export_worker_active.store(false, Ordering::Release);
                // Re-checa após baixar a flag para não perder item enfileirado na janela.
                let has_more = engine_bg
                    .pending_export
                    .lock()
                    .map(|slot| slot.is_some())
                    .unwrap_or(false);
                if has_more
                    && engine_bg
                        .export_worker_active
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    continue;
                }
                break;
            }
        }
    });
}

impl NativeEngine {
    /// Fluxo "Aplicar no Desktop": converte o projeto, materializa assets (hardlink/cache), grava a
    /// cena ativa atomicamente, garante o motor no ar e manda `LOAD_SCENE_FILE` na hora (< 300ms).
    /// O pacote `.prism` em `packages/` é atualizado depois em background sem travar a UI, só
    /// quando `archive` (Aplicar explícito; o autosave não re-zipa). Devolve avisos para a UI.
    pub fn apply_project(self: &Arc<Self>, project: &Value, archive: bool) -> Result<Vec<String>, String> {
        let _guard = self
            .apply_lock
            .lock()
            .map_err(|_| "native_engine_apply_poisoned".to_string())?;
        // 1) Converte antes de qualquer efeito colateral (todo tipo de camada é suportado).
        let mut scene = crate::native_scene::project_to_scene(project)?;
        // 1b) Mídia/fontes/modelos → caminhos absolutos reais, espelhados em `native/assets/`
        //     (a cena ativa não depende de onde o Estúdio guardou os arquivos).
        let state = state_dir()?;
        let data_root = state.parent().map(Path::to_path_buf).unwrap_or_else(|| state.clone());
        let warnings = crate::native_scene::materialize_assets(&mut scene, &data_root, &state.join("assets"));
        for warning in &warnings {
            eprintln!("[native_engine] {warning}");
        }
        // 2) Cena ativa: escrita atômica (tmp + rename) para o motor nunca ler pela metade.
        let final_path = state.join(ACTIVE_SCENE_FILE);
        let json = serde_json::to_vec(&scene).map_err(|e| e.to_string())?;
        crate::atomic_fs::write_atomic(&final_path, &json, false)
            .map_err(|e| format!("native_scene_write: {e}"))?;
        // 3) Motor no ar (check instantâneo sem sleep de 1,5s) + recarga imediata.
        self.ensure_started()?;
        pipe_request(&json!({
            "cmd": "LOAD_SCENE_FILE",
            "path": final_path.to_string_lossy(),
            "sync_windows": archive,
        }))?;
        drop(_guard);
        // 4) Atualiza o `.prism` otimizado em `packages/` fora do caminho crítico.
        if archive {
            schedule_background_archive(self, project.clone());
        }
        Ok(warnings)
    }

    /// Memoriza o que o projeto já pede para um widget que está no ar (início do Studio), para a
    /// próxima edição ser detectada.
    pub fn remember_widget(&self, id: &str, project: &Value) {
        if let Ok(mut m) = self.widget_sent.lock() {
            m.insert(id.to_string(), WidgetPlacement::from_project(project));
        }
    }

    /// Cria/atualiza o widget `id` (janela DirectComposition no motor): converte e materializa a
    /// cena, grava `native/widgets/<id>.json` e manda `UPSERT_WIDGET`. `scale_at` devolve o DPI
    /// do monitor em um ponto físico.
    pub fn upsert_widget(
        &self,
        id: &str,
        project: &Value,
        scale_at: impl Fn(i32, i32) -> f64,
    ) -> Result<(), String> {
        if !is_valid_widget_id(id) {
            return Err("widget_id_invalido".into());
        }
        let _guard = self
            .apply_lock
            .lock()
            .map_err(|_| "native_engine_apply_poisoned".to_string())?;
        let mut scene = crate::native_scene::project_to_scene(project)?;
        let state = state_dir()?;
        let data_root = state.parent().map(Path::to_path_buf).unwrap_or_else(|| state.clone());
        let cache = state.join("assets").join("widgets").join(id);
        for warning in crate::native_scene::materialize_assets(&mut scene, &data_root, &cache) {
            eprintln!("[native_engine] widget {id}: {warning}");
        }
        let dir = state.join(WIDGET_SCENES_DIR);
        fs::create_dir_all(&dir).map_err(|e| format!("native_widget_dir: {e}"))?;
        let final_path = dir.join(format!("{id}.json"));
        let json = serde_json::to_vec(&scene).map_err(|e| e.to_string())?;
        crate::atomic_fs::write_atomic(&final_path, &json, false)
            .map_err(|e| format!("native_widget_write: {e}"))?;

        self.ensure_started()?;
        let wanted = WidgetPlacement::from_project(project);
        let current = persisted_widgets()
            .iter()
            .find(|w| w.get("id").and_then(Value::as_str) == Some(id))
            .and_then(WidgetPlacement::from_engine);
        let sent = self.widget_sent.lock().ok().and_then(|m| m.get(id).copied());
        let place = merge_placement(&wanted, sent.as_ref(), current.as_ref(), scale_at(wanted.x, wanted.y));
        pipe_request(&json!({
            "cmd": "UPSERT_WIDGET",
            "id": id,
            "scene_path": final_path.to_string_lossy(),
            "x": place.x,
            "y": place.y,
            "width": place.width,
            "height": place.height,
            "always_on_top": place.always_on_top,
            "locked": place.locked,
            "click_through": place.click_through,
        }))?;
        self.remember_widget(id, project);
        Ok(())
    }

    /// Remove o widget (o motor apaga a cena dele e sai se não sobrar nada).
    pub fn remove_widget(&self, id: &str) -> Result<(), String> {
        if let Ok(mut m) = self.widget_sent.lock() {
            m.remove(id);
        }
        // Motor fora do ar: o estado persistido ainda pode citar o widget → limpa à mão.
        if pipe_try_once(&json!({ "cmd": "REMOVE_WIDGET", "id": id })).is_err() {
            remove_persisted_widget(id)?;
        }
        if let Ok(state) = state_dir() {
            crate::atomic_fs::log_io("remove_dir_all", fs::remove_dir_all(state.join("assets").join("widgets").join(id)));
        }
        Ok(())
    }

    /// Travar arrasto/tamanho sem reconverter a cena (motor fora do ar: nada a fazer agora, o
    /// próximo envio leva o valor do projeto).
    pub fn set_widget_locked(&self, id: &str, locked: bool) -> Result<(), String> {
        pipe_request(&json!({ "cmd": "SET_WIDGET_FLAGS", "id": id, "locked": locked })).map(|_| ())
    }

    /// Grava a preferência no arquivo que o motor lê ao iniciar e, se ele estiver no ar, aplica na
    /// hora pelo pipe (sem esperar 1,5s se o motor estiver parado).
    fn set_power(&self, preference: &str) -> Result<Value, String> {
        let preference = preference.trim().to_ascii_uppercase();
        if !POWER_PREFERENCES.contains(&preference.as_str()) {
            return Err(format!("invalid_power_preference: {preference}"));
        }
        let path = state_dir()?.join(POWER_PREFERENCE_FILE);
        crate::atomic_fs::write_atomic(&path, preference.as_bytes(), false)
            .map_err(|e| format!("power_preference_write: {e}"))?;
        if pipe_try_once(&json!({ "cmd": "SET_POWER_PREFERENCE", "preference": preference })).is_ok() {
            Ok(self.status())
        } else {
            Ok(json!({ "running": false }))
        }
    }

    /// Garante o motor no ar com a cena ativa (abertura do Studio após o motor ter caído).
    pub fn ensure_running(&self) -> Result<(), String> {
        if !has_active_scene() && !has_active_widgets() {
            return Ok(());
        }
        self.ensure_started()
    }

    fn lock_child(&self) -> Result<std::sync::MutexGuard<'_, Option<Child>>, String> {
        self.child.lock().map_err(|_| "native_engine_state_poisoned".to_string())
    }

    fn status(&self) -> Value {
        match pipe_try_once(&json!({ "cmd": "GET_STATUS" })) {
            Ok(response) => {
                let mut engine = response.get("engine").cloned().unwrap_or_else(|| json!({}));
                if let Some(map) = engine.as_object_mut() {
                    map.insert("running".into(), json!(true));
                }
                engine
            }
            Err(e) if is_engine_busy(&e) => json!({ "running": true, "busy": true }),
            Err(_) => json!({ "running": false }),
        }
    }

    /// `true` se o motor no ar é de outro build que o .exe no disco e foi encerrado (o chamador
    /// sobe o novo). Motor ocupado ou sem resposta de status: não mexe.
    fn restart_if_stale(&self) -> bool {
        let Ok(local) = engine_exe().and_then(|p| exe_stamp_of(&p)) else {
            return false;
        };
        let Ok(response) = pipe_try_once(&json!({ "cmd": "GET_STATUS" })) else {
            return false;
        };
        let running = response
            .get("engine")
            .and_then(|e| e.get("exe_stamp"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if running == local {
            return false;
        }
        eprintln!("[native_engine] motor desatualizado (build {running} ≠ {local}): reiniciando");
        let _ = pipe_try_once(&json!({ "cmd": "SHUTDOWN" }));
        let deadline = Instant::now() + STOP_TIMEOUT;
        while Instant::now() < deadline {
            if pipe_try_once(&json!({ "cmd": "PING" })).is_err() {
                break;
            }
            sleep(Duration::from_millis(50));
        }
        if let Ok(mut slot) = self.lock_child() {
            if let Some(mut child) = slot.take() {
                let _ = child.wait();
            }
        }
        true
    }

    /// Garante que existe um processo do motor respondendo no pipe (sem roundtrip extra de status).
    fn ensure_started(&self) -> Result<(), String> {
        // Responder OU estar ocupado (BUSY) = motor vivo: nunca subir um segundo processo.
        let alive = |r: Result<Value, String>| match r {
            Ok(_) => true,
            Err(e) => is_engine_busy(&e),
        };
        if alive(pipe_try_once(&json!({ "cmd": "PING" }))) {
            // Motor de um build anterior (ex.: dev recompilou): não entende a cena nova. Reinicia.
            if !self.restart_if_stale() {
                return Ok(()); // já há um engine respondendo no pipe (< 1ms)
            }
        }

        let mut child_slot = self.lock_child()?;
        // Re-checa sob o lock para evitar spawn duplo com a thread de startup.
        if alive(pipe_try_once(&json!({ "cmd": "PING" }))) {
            return Ok(());
        }
        if let Some(child) = child_slot.as_mut() {
            if matches!(child.try_wait(), Ok(Some(_))) {
                *child_slot = None; // processo anterior já morreu
            }
        }
        if child_slot.is_none() {
            let child = Command::new(engine_exe()?)
                .arg("--native")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
                .spawn()
                .map_err(|e| format!("engine_spawn_failed: {e}"))?;
            *child_slot = Some(child);
        }

        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if alive(pipe_try_once(&json!({ "cmd": "PING" }))) {
                break;
            }
            if let Some(child) = child_slot.as_mut() {
                if let Ok(Some(exit)) = child.try_wait() {
                    *child_slot = None;
                    return Err(format!("engine_exited_early: {exit}"));
                }
            }
            if Instant::now() >= deadline {
                if let Some(mut child) = child_slot.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                return Err("engine_start_timeout".into());
            }
            sleep(START_POLL_INTERVAL);
        }
        Ok(())
    }

    fn start(&self) -> Result<Value, String> {
        self.ensure_started()?;
        Ok(self.status())
    }

    fn stop(&self) -> Result<Value, String> {
        let was_running = pipe_try_once(&json!({ "cmd": "SHUTDOWN" })).is_ok();
        let mut child_slot = self.lock_child()?;
        if let Some(mut child) = child_slot.take() {
            let deadline = Instant::now() + STOP_TIMEOUT;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => sleep(Duration::from_millis(30)),
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
        Ok(json!({ "running": false, "was_running": was_running }))
    }

    fn clear(&self, color: Option<[f32; 4]>) -> Result<Value, String> {
        pipe_request(&json!({ "cmd": "CLEAR_DESKTOP", "color": color }))?;
        Ok(self.status())
    }
}

/// Estado a registrar com `.manage(native_engine::new_state())`.
pub fn new_state() -> SharedEngine {
    Arc::new(NativeEngine::default())
}

async fn blocking<T, F>(engine: &State<'_, SharedEngine>, job: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&SharedEngine) -> Result<T, String> + Send + 'static,
{
    let engine = Arc::clone(engine.inner());
    tauri::async_runtime::spawn_blocking(move || job(&engine))
        .await
        .map_err(|e| format!("native_engine_task: {e}"))?
}

/// Inicia o engine nativo (se já responde no pipe, só devolve o status).
#[tauri::command]
pub async fn native_engine_start(engine: State<'_, SharedEngine>) -> Result<Value, String> {
    blocking(&engine, |e| e.start()).await
}

/// Encerra o engine nativo e devolve o wallpaper do Windows.
#[tauri::command]
pub async fn native_engine_stop(engine: State<'_, SharedEngine>) -> Result<Value, String> {
    blocking(&engine, |e| e.stop()).await
}

/// Pinta o desktop (WorkerW) com `color` RGBA 0..1; sem `color` = preto.
#[tauri::command]
pub async fn native_engine_clear(
    engine: State<'_, SharedEngine>,
    color: Option<[f32; 4]>,
) -> Result<Value, String> {
    blocking(&engine, move |e| e.clear(color)).await
}

/// `{ running: false }` se o engine não responde; senão o `EngineStatus` + `running: true`.
#[tauri::command]
pub async fn native_engine_status(engine: State<'_, SharedEngine>) -> Result<Value, String> {
    blocking(&engine, |e| Ok(e.status())).await
}

/// "Aplicar no Desktop" pelo motor nativo (o `apply_desktop_wallpaper` já faz isso por padrão).
#[tauri::command]
pub async fn native_engine_apply(
    engine: State<'_, SharedEngine>,
    project: Value,
) -> Result<Value, String> {
    blocking(&engine, move |e| {
        e.apply_project(&project, true)?;
        Ok(e.status())
    })
    .await
}

/// Preferência de energia do motor: `AUTO|NORMAL|ECO|ULTRA|FROZEN` (persistida pelo motor).
#[tauri::command]
pub async fn native_engine_set_power(
    engine: State<'_, SharedEngine>,
    preference: String,
) -> Result<Value, String> {
    blocking(&engine, move |e| e.set_power(&preference)).await
}

/// Lê se o PrismView atualiza o papel de parede estático do Windows ao aplicar uma cena.
#[tauri::command]
pub fn get_sync_windows_wallpaper() -> Result<bool, String> {
    Ok(sync_windows_wallpaper_enabled())
}

/// Ativa/desativa a sincronização do papel de parede real do Windows (snapshot limpo sem HUD).
#[tauri::command]
pub async fn set_sync_windows_wallpaper(enabled: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || save_sync_windows_wallpaper(enabled))
        .await
        .map_err(|e| format!("sync_windows_wallpaper_task: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_ids() {
        assert!(is_valid_widget_id("w-1.copy2"));
        for bad in ["", "..", "a/b", "a\\b", "x y"] {
            assert!(!is_valid_widget_id(bad), "{bad}");
        }
    }

    #[test]
    fn placement_merge_respects_desktop_changes() {
        let project = WidgetPlacement::from_project(&json!({ "widget": { "posX": 10, "posY": 20, "width": 200, "height": 100 } }));
        let new = merge_placement(&project, None, None, 1.5);
        assert_eq!((new.x, new.width, new.height), (10, 300, 150));
        // Usuário arrastou e redimensionou no desktop: nada muda no projeto, o desktop vence.
        let moved = WidgetPlacement { x: 500, width: 600, locked: true, ..new };
        assert_eq!(merge_placement(&project, Some(&project), Some(&moved), 1.5), moved);
        // Studio reiniciado (sem memória): o desktop também vence.
        assert_eq!(merge_placement(&project, None, Some(&moved), 1.5), moved);
        // Só o campo editado no Studio é reaplicado.
        let edited = WidgetPlacement { width: 400, ..project };
        let out = merge_placement(&edited, Some(&project), Some(&moved), 1.5);
        assert_eq!((out.x, out.width, out.locked), (500, 600, true));
    }

    #[test]
    fn upsert_widget_request_matches_engine_contract() {
        // Mesmas chaves que `prism-core::IpcRequest::UpsertWidget` (snake_case, tag `cmd`).
        let req = json!({
            "cmd": "UPSERT_WIDGET", "id": "w", "scene_path": "C:/x.json", "x": -10, "y": 5,
            "width": 300, "height": 200, "always_on_top": false, "locked": true, "click_through": true,
        });
        for key in ["id", "scene_path", "x", "y", "width", "height", "always_on_top", "locked", "click_through"] {
            assert!(req.get(key).is_some(), "{key}");
        }
    }

    #[test]
    fn pipe_try_once_fails_immediately_when_pipe_missing() {
        let start = Instant::now();
        let res = pipe_try_once_at(r"\\.\pipe\prismview_ipc_nonexistent_test", &json!({ "cmd": "PING" }));
        assert!(res.is_err());
        assert!(
            start.elapsed() < Duration::from_millis(250),
            "pipe_try_once deveria falhar instantaneamente, levou {:?}",
            start.elapsed()
        );
    }
}
