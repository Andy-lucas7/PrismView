//! Thread de fundo: visibilidade por eventos, telemetria, cursor/sensores e recuperação do WorkerW.

#[allow(unused_imports)]
use super::*;

/// Thread `prism-bg-monitor` (dorme em `park` quando não há trabalho; ver `wake_background`).
pub(crate) static BG_THREAD: OnceLock<thread::Thread> = OnceLock::new();

/// Acorda a thread de fundo (evento de visibilidade, widget novo/movido, saída, recuperação).
pub(crate) fn wake_background() {
    if let Some(t) = BG_THREAD.get() {
        t.unpark();
    }
}

pub(crate) fn build_telemetry_snapshot(
    hostname: &str,
    media_cache: &Arc<Mutex<LiveMediaDto>>,
) -> LiveTelemetryDto {
    let (cpu, bat, charging) = desktop_host::sample_cpu_and_battery();
    let (ram_pct, used_gb, total_gb) = desktop_host::sample_memory_usage();
    let media = media_cache
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    LiveTelemetryDto {
        cpu_percent: cpu,
        ram_percent: ram_pct,
        ram_used_gb: used_gb,
        ram_total_gb: total_gb,
        hostname: hostname.to_string(),
        battery_percent: bat,
        battery_charging: charging,
        media,
        meters: sample_meters(),
        weather: prism_core::weather::cached(),
    }
}

/// GPU, VRAM, rede e disco para as fórmulas da prévia (mesma medição do motor).
fn sample_meters() -> prism_core::sysmetrics::Meters {
    static METERS: std::sync::Mutex<Option<prism_core::sysmetrics::SystemMeters>> = std::sync::Mutex::new(None);
    let Ok(mut meters) = METERS.lock() else {
        return Default::default();
    };
    if meters.is_none() {
        *meters = prism_core::sysmetrics::SystemMeters::open();
    }
    meters.as_mut().map(|m| m.sample()).unwrap_or_default()
}

pub(crate) fn reconcile_monitors(app: &AppHandle, state: &SharedState) {
    let fresh_monitors = desktop_host::enumerate_monitors();
    {
        let Ok(mut st) = state.lock() else {
            return;
        };
        st.monitors = fresh_monitors.clone();
        st.monitor_visibility
            .retain(|mid, _| fresh_monitors.iter().any(|m| &m.id == mid));
        for m in &fresh_monitors {
            st.monitor_visibility.entry(m.id.clone()).or_insert(true);
        }
    }
    if app.get_webview_window("main").is_some() {
        let _ = app.emit_to("main", "prism://monitors-changed", &fresh_monitors);
    }
}

/// Telemetria para a janela principal visível.
pub(crate) const TELEMETRY_INTERVAL: Duration = Duration::from_millis(1500);

/// Intervalo mínimo entre recálculos de cobertura (arrastos geram muitos eventos).
pub(crate) const VIS_MIN_INTERVAL: Duration = Duration::from_millis(100);

/// Rede de segurança para eventos perdidos (só com o Hub visível).
pub(crate) const VIS_SAFETY_INTERVAL: Duration = Duration::from_secs(5);

pub(crate) fn spawn_background_monitors(app: AppHandle, state: SharedState, stop: Arc<AtomicBool>) {
    thread::Builder::new()
        .name("prism-bg-monitor".to_string())
        .spawn(move || {
            if BG_THREAD.set(thread::current()).is_err() {
                eprintln!("[prismview-studio] prism-bg-monitor já registrado");
            }
            vis_events::set_waker(Box::new(wake_background));
            let mut last_global_vis = true;
            let boot_past = Instant::now()
                .checked_sub(Duration::from_secs(5))
                .unwrap_or_else(Instant::now);
            let mut last_telemetry = boot_past;
            let mut last_vis_check = boot_past;
            let mut last_reactive_quiet = true;
            let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows".to_string());

            while !stop.load(Ordering::Relaxed) {
                let now = Instant::now();

                // Recuperação com debounce (WM_DISPLAYCHANGE / TaskbarCreated)
                let (due_recovery, need_resync) = if let Ok(mut st) = state.lock() {
                    let due = st
                        .pending_recovery_at
                        .is_some_and(|ts| now.duration_since(ts) >= Duration::from_millis(600));
                    if due {
                        st.pending_recovery_at = None;
                    }
                    (due, std::mem::take(&mut st.force_vis_resync))
                } else {
                    (false, false)
                };
                if due_recovery {
                    reconcile_monitors(&app, &state);
                }

                let main_win = app.get_webview_window("main");
                let main_visible = main_win
                    .as_ref()
                    .and_then(|w| w.is_visible().ok())
                    .unwrap_or(false);

                // Cobertura do desktop só sob evento (`vis_events`), no máx. 1×/100 ms durante
                // arrastos; rede de segurança a cada 5 s.
                let vis_due = now.duration_since(last_vis_check) >= VIS_MIN_INTERVAL
                    && (vis_events::take_dirty()
                        || now.duration_since(last_vis_check) >= VIS_SAFETY_INTERVAL);
                if main_visible && (need_resync || vis_due) {
                    last_vis_check = now;
                    let studio_hwnd = main_win
                        .as_ref()
                        .and_then(|w| w.hwnd().ok())
                        .map(|h| h.0 as isize);
                    let monitors = state
                        .lock()
                        .map(|mut st| ensure_monitors_loaded(&mut st))
                        .unwrap_or_default();
                    let per_mon_vis = desktop_host::compute_monitors_visibility(&monitors, studio_hwnd);
                    let any_desktop_vis = per_mon_vis.values().any(|&v| v);
                    let manual_paused = state
                        .lock()
                        .map(|mut st| {
                            st.monitor_visibility = per_mon_vis;
                            st.desktop_visible = any_desktop_vis;
                            st.manual_paused
                        })
                        .unwrap_or(false);
                    let global_eff = any_desktop_vis && !manual_paused;
                    if global_eff != last_global_vis {
                        last_global_vis = global_eff;
                        let _ = app.emit_to(
                            "main",
                            "prism://visibility-changed",
                            VisibilityEventPayload {
                                visible: global_eff,
                                reason: if global_eff { "desktop_visible" } else { "occluded_or_paused" }.to_string(),
                            },
                        );
                    }
                }

                let (need_audio, need_keyboard, media_cache, sensors) = state
                    .lock()
                    .map(|st| {
                        (
                            main_visible && st.studio_audio_active,
                            main_visible && st.studio_keyboard_active,
                            Arc::clone(&st.media_cache),
                            st.reactive_sensors.clone(),
                        )
                    })
                    .unwrap_or_else(|_| (false, false, Arc::new(Mutex::new(LiveMediaDto::default())), None));

                if main_visible && now.duration_since(last_telemetry) >= TELEMETRY_INTERVAL {
                    last_telemetry = now;
                    let dto = build_telemetry_snapshot(&hostname, &media_cache);
                    let _ = app.emit_to("main", "prism://telemetry", &dto);
                }

                // WASAPI/teclado só quando o editor pede (0% ocioso quando em silêncio).
                if let Some(sensors) = &sensors {
                    sensors.set_active(need_audio, need_keyboard);
                    if need_audio || need_keyboard {
                        let sig = sensors.snapshot(need_audio, need_keyboard);
                        let is_quiet = sig.is_quiet();
                        if !is_quiet || !last_reactive_quiet {
                            last_reactive_quiet = is_quiet;
                            let _ = app.emit_to("main", "prism://reactive", &sig);
                        }
                    } else {
                        last_reactive_quiet = true;
                    }
                }

                let recovering = state.lock().map(|st| st.pending_recovery_at.is_some()).unwrap_or(false);
                let wait = if need_audio || need_keyboard {
                    Some(Duration::from_millis(24))
                } else if recovering {
                    Some(Duration::from_millis(250))
                } else if main_visible {
                    Some(TELEMETRY_INTERVAL.saturating_sub(now.duration_since(last_telemetry)).max(Duration::from_millis(50)))
                } else {
                    Some(VIS_SAFETY_INTERVAL)
                };
                match wait {
                    Some(d) => thread::park_timeout(d),
                    None => thread::park(),
                }
            }
        })
        .ok();
}
