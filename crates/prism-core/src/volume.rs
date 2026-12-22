//! Volume mestre da saída de áudio padrão (Core Audio). Usado pelo motor e pela prévia do Studio.

#[cfg(windows)]
fn endpoint() -> Option<windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume> {
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
    thread_local! {
        // 1× por thread. Se a thread já é STA, a chamada falha e o COM dela serve.
        static COM: () = {
            // SAFETY: inicialização de COM sem ponteiro reservado.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        };
    }
    COM.with(|_| {});
    // SAFETY: interfaces COM criadas e liberadas nesta thread.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        devices.GetDefaultAudioEndpoint(eRender, eConsole).ok()?.Activate(CLSCTX_ALL, None).ok()
    }
}

/// Volume 0..=100 (0 quando mudo). `None` sem dispositivo de saída.
pub fn get() -> Option<f32> {
    #[cfg(windows)]
    {
        let endpoint = endpoint()?;
        // SAFETY: interface válida.
        unsafe {
            if endpoint.GetMute().ok()?.as_bool() {
                return Some(0.0);
            }
            Some((endpoint.GetMasterVolumeLevelScalar().ok()? * 100.0).round())
        }
    }
    #[cfg(not(windows))]
    None
}

/// Define o volume (0..=1) e tira do mudo.
pub fn set(level: f32) {
    #[cfg(windows)]
    if let Some(endpoint) = endpoint() {
        // SAFETY: interface válida; contexto de evento nulo é aceito.
        unsafe {
            let _ = endpoint.SetMute(false, std::ptr::null());
            let _ = endpoint.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
        }
    }
}

pub fn toggle_mute() {
    #[cfg(windows)]
    if let Some(endpoint) = endpoint() {
        // SAFETY: idem.
        unsafe {
            if let Ok(muted) = endpoint.GetMute() {
                let _ = endpoint.SetMute(!muted.as_bool(), std::ptr::null());
            }
        }
    }
}
