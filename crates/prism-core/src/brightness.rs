//! Brilho da tela: painel interno (`\\.\LCD`) e monitores externos por DDC/CI (dxva2).
//! `get` guarda a leitura por 10 s: o DDC/CI é um barramento lento.

use std::sync::Mutex;
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(10);
static CACHE: Mutex<Option<(Instant, Option<f32>)>> = Mutex::new(None);

/// Brilho 0..=100. `None` = nenhum monitor aceita controle.
pub fn get() -> Option<f32> {
    let mut cache = CACHE.lock().ok()?;
    if let Some((at, value)) = *cache {
        if at.elapsed() < TTL {
            return value;
        }
    }
    let value = imp::read();
    *cache = Some((Instant::now(), value));
    value
}

/// Aplica 0..=1 nos monitores que aceitam, sem travar quem chama.
pub fn set(level: f32) {
    let percent = (level.clamp(0.0, 1.0) * 100.0).round();
    if let Ok(mut cache) = CACHE.lock() {
        if matches!(*cache, Some((_, None))) {
            return;
        }
        *cache = Some((Instant::now(), Some(percent)));
    }
    std::thread::spawn(move || imp::write(percent as u32));
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;

    const IOCTL_QUERY_BRIGHTNESS: u32 = 0x0023_0498;
    const IOCTL_SET_BRIGHTNESS: u32 = 0x0023_049C;
    const INVALID: isize = -1;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PhysicalMonitor {
        handle: isize,
        description: [u16; 128],
    }

    type MonitorProc = unsafe extern "system" fn(isize, isize, *mut c_void, isize) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, security: *const c_void, disposition: u32, flags: u32, template: isize) -> isize;
        fn DeviceIoControl(h: isize, code: u32, input: *const c_void, in_len: u32, out: *mut c_void, out_len: u32, returned: *mut u32, overlapped: *mut c_void) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumDisplayMonitors(dc: isize, clip: *const c_void, proc_: MonitorProc, data: isize) -> i32;
    }

    #[link(name = "dxva2", kind = "raw-dylib")]
    extern "system" {
        fn GetNumberOfPhysicalMonitorsFromHMONITOR(monitor: isize, count: *mut u32) -> i32;
        fn GetPhysicalMonitorsFromHMONITOR(monitor: isize, count: u32, out: *mut PhysicalMonitor) -> i32;
        fn GetMonitorBrightness(monitor: isize, min: *mut u32, current: *mut u32, max: *mut u32) -> i32;
        fn SetMonitorBrightness(monitor: isize, value: u32) -> i32;
        fn DestroyPhysicalMonitor(monitor: isize) -> i32;
    }

    /// Executa `f` no painel interno, se existir.
    fn with_panel<T>(f: impl FnOnce(isize) -> Option<T>) -> Option<T> {
        let name: Vec<u16> = "\\\\.\\LCD".encode_utf16().chain(Some(0)).collect();
        // SAFETY: nome termina em zero; OPEN_EXISTING, leitura/escrita compartilhadas.
        let handle = unsafe { CreateFileW(name.as_ptr(), 0, 3, std::ptr::null(), 3, 0, 0) };
        if handle == INVALID {
            return None;
        }
        let out = f(handle);
        // SAFETY: handle aberto acima.
        unsafe { CloseHandle(handle) };
        out
    }

    fn panel_read() -> Option<f32> {
        with_panel(|handle| {
            // DISPLAY_BRIGHTNESS { política, na tomada, na bateria }.
            let mut data = [0u8; 3];
            let mut returned = 0u32;
            // SAFETY: saída de 3 bytes.
            let ok = unsafe {
                DeviceIoControl(handle, IOCTL_QUERY_BRIGHTNESS, std::ptr::null(), 0, data.as_mut_ptr().cast(), 3, &mut returned, std::ptr::null_mut())
            };
            (ok != 0 && returned == 3).then(|| f32::from(if data[0] == 2 { data[2] } else { data[1] }))
        })
    }

    fn panel_write(percent: u32) {
        with_panel(|handle| {
            let data = [3u8, percent as u8, percent as u8];
            let mut returned = 0u32;
            // SAFETY: entrada de 3 bytes.
            unsafe {
                DeviceIoControl(handle, IOCTL_SET_BRIGHTNESS, data.as_ptr().cast(), 3, std::ptr::null_mut(), 0, &mut returned, std::ptr::null_mut());
            }
            Some(())
        });
    }

    unsafe extern "system" fn collect(monitor: isize, _dc: isize, _rect: *mut c_void, data: isize) -> i32 {
        // SAFETY: `data` é o `Vec` de `external`, vivo durante a enumeração.
        unsafe { (*(data as *mut Vec<isize>)).push(monitor) };
        1
    }

    /// Executa `f` em cada monitor físico (DDC/CI).
    fn external(mut f: impl FnMut(isize)) {
        let mut monitors: Vec<isize> = Vec::new();
        // SAFETY: o callback só escreve em `monitors`.
        unsafe { EnumDisplayMonitors(0, std::ptr::null(), collect, std::ptr::addr_of_mut!(monitors) as isize) };
        for monitor in monitors {
            let mut count = 0u32;
            // SAFETY: ponteiro de saída válido.
            if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count) } == 0 {
                continue;
            }
            let mut physical = vec![PhysicalMonitor { handle: 0, description: [0; 128] }; count as usize];
            // SAFETY: buffer com `count` entradas.
            if unsafe { GetPhysicalMonitorsFromHMONITOR(monitor, count, physical.as_mut_ptr()) } == 0 {
                continue;
            }
            for entry in &physical {
                let handle = entry.handle;
                f(handle);
                // SAFETY: handle obtido acima, liberado uma vez.
                unsafe { DestroyPhysicalMonitor(handle) };
            }
        }
    }

    fn range(handle: isize) -> Option<(u32, u32, u32)> {
        let (mut min, mut current, mut max) = (0, 0, 0);
        // SAFETY: saídas válidas.
        let ok = unsafe { GetMonitorBrightness(handle, &mut min, &mut current, &mut max) };
        (ok != 0 && max > min).then_some((min, current, max))
    }

    pub(super) fn read() -> Option<f32> {
        if let Some(value) = panel_read() {
            return Some(value);
        }
        let mut value = None;
        external(|handle| {
            if let (None, Some((min, current, max))) = (value, range(handle)) {
                value = Some((current.saturating_sub(min) as f32 / (max - min) as f32 * 100.0).round());
            }
        });
        value
    }

    pub(super) fn write(percent: u32) {
        panel_write(percent);
        external(|handle| {
            if let Some((min, _, max)) = range(handle) {
                // SAFETY: handle válido.
                unsafe { SetMonitorBrightness(handle, min + (max - min) * percent / 100) };
            }
        });
    }
}

#[cfg(not(windows))]
mod imp {
    pub(super) fn read() -> Option<f32> {
        None
    }
    pub(super) fn write(_percent: u32) {}
}
