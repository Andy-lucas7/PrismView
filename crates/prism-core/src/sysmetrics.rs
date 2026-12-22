//! Medidores do sistema além de CPU/RAM: GPU, VRAM, rede e disco. Windows apenas, só FFI
//! (pdh + kernel32), usado pelo motor e pelo Studio.

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Meters {
    /// Utilização 3D da GPU (%).
    pub gpu_percent: Option<f32>,
    /// Memória dedicada da GPU em uso, todos os processos (GB).
    pub vram_used_gb: Option<f32>,
    /// Download / upload somados das interfaces (MB/s).
    pub net_down_mbps: f32,
    pub net_up_mbps: f32,
    /// Disco do sistema: ocupação (%) e espaço livre (GB).
    pub disk_percent: f32,
    pub disk_free_gb: f32,
    /// Volume mestre (%); 0 quando mudo.
    pub volume_percent: Option<f32>,
    /// Brilho da tela (%); `None` = o monitor não aceita controle.
    pub brightness_percent: Option<f32>,
}

#[cfg(windows)]
pub use windows_impl::SystemMeters;

#[cfg(windows)]
mod windows_impl {
    use super::Meters;

    const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
    const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
    const PDH_MORE_DATA: u32 = 0x8000_07D2;
    const BYTES_PER_MB: f64 = 1024.0 * 1024.0;
    const BYTES_PER_GB: f64 = 1024.0 * 1024.0 * 1024.0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Value {
        status: u32,
        double: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Item {
        name: *mut u16,
        value: Value,
    }

    #[link(name = "pdh", kind = "raw-dylib")]
    extern "system" {
        fn PdhOpenQueryW(source: *const u16, user: usize, query: *mut isize) -> u32;
        fn PdhAddEnglishCounterW(query: isize, path: *const u16, user: usize, counter: *mut isize) -> u32;
        fn PdhCollectQueryData(query: isize) -> u32;
        fn PdhGetFormattedCounterArrayW(counter: isize, format: u32, size: *mut u32, count: *mut u32, items: *mut Item) -> u32;
        fn PdhCloseQuery(query: isize) -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(dir: *const u16, free_to_caller: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Uma query PDH com os contadores curinga; somas por contador, buffer reaproveitado.
    pub struct SystemMeters {
        query: isize,
        /// GPU 3D, VRAM dedicada, bytes recebidos, bytes enviados (0 = indisponível).
        counters: [isize; 4],
        primed: bool,
        items: Vec<Item>,
        disk_root: Vec<u16>,
    }

    // SAFETY: handles do PDH e o buffer não têm afinidade de thread.
    unsafe impl Send for SystemMeters {}

    impl SystemMeters {
        pub fn open() -> Option<Self> {
            const PATHS: [&str; 4] = [
                "\\GPU Engine(*engtype_3D)\\Utilization Percentage",
                "\\GPU Adapter Memory(*)\\Dedicated Usage",
                "\\Network Interface(*)\\Bytes Received/sec",
                "\\Network Interface(*)\\Bytes Sent/sec",
            ];
            let mut query = 0isize;
            // SAFETY: handle de saída válido; fechado no `Drop`.
            if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut query) } != 0 {
                return None;
            }
            let counters = PATHS.map(|path| {
                let mut counter = 0isize;
                let path = wide(path);
                // SAFETY: `path` termina em zero e vive durante a chamada.
                match unsafe { PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) } {
                    0 => counter,
                    _ => 0,
                }
            });
            let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            let mut meters = Self {
                query,
                counters,
                primed: false,
                items: Vec::with_capacity(64),
                disk_root: wide(&format!("{drive}\\")),
            };
            // Contadores de taxa: a 1ª coleta só prepara a referência.
            // SAFETY: query aberta acima.
            meters.primed = unsafe { PdhCollectQueryData(meters.query) } == 0;
            Some(meters)
        }

        fn sum(&mut self, counter: isize) -> Option<f64> {
            if counter == 0 {
                return None;
            }
            let item_size = std::mem::size_of::<Item>();
            for _ in 0..3 {
                let mut bytes = (self.items.capacity() * item_size) as u32;
                let mut count = 0u32;
                // SAFETY: o buffer tem `bytes` bytes reservados.
                let status = unsafe {
                    PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, &mut bytes, &mut count, self.items.as_mut_ptr())
                };
                if status == PDH_MORE_DATA {
                    // O buffer inclui os nomes depois dos itens.
                    self.items.reserve((bytes as usize).div_ceil(item_size) + 8);
                    continue;
                }
                if status != 0 {
                    return None;
                }
                let count = (count as usize).min(self.items.capacity());
                // SAFETY: o PDH escreveu `count` itens.
                let items = unsafe { std::slice::from_raw_parts(self.items.as_ptr(), count) };
                return Some(
                    items
                        .iter()
                        // 0 = dado válido, 1 = dado novo.
                        .filter(|i| i.value.status <= 1 && i.value.double.is_finite() && i.value.double > 0.0)
                        .map(|i| i.value.double)
                        .sum(),
                );
            }
            None
        }

        fn disk(&self) -> (f32, f32) {
            let (mut caller, mut total, mut free) = (0u64, 0u64, 0u64);
            // SAFETY: raiz termina em zero; ponteiros de saída válidos.
            if unsafe { GetDiskFreeSpaceExW(self.disk_root.as_ptr(), &mut caller, &mut total, &mut free) } == 0 || total == 0 {
                return (0.0, 0.0);
            }
            (
                (total.saturating_sub(free) as f64 / total as f64 * 100.0).round() as f32,
                (caller as f64 / BYTES_PER_GB).round() as f32,
            )
        }

        pub fn sample(&mut self) -> Meters {
            let (disk_percent, disk_free_gb) = self.disk();
            let volume_percent = crate::volume::get();
            let brightness_percent = crate::brightness::get();
            let mut out = Meters { disk_percent, disk_free_gb, volume_percent, brightness_percent, ..Meters::default() };
            // SAFETY: query aberta.
            if unsafe { PdhCollectQueryData(self.query) } != 0 || !std::mem::replace(&mut self.primed, true) {
                return out;
            }
            let round1 = |v: f64| ((v * 10.0).round() / 10.0) as f32;
            let [gpu, vram, down, up] = self.counters;
            out.gpu_percent = self.sum(gpu).map(|v| round1(v.min(100.0)));
            out.vram_used_gb = self.sum(vram).map(|v| round1(v / BYTES_PER_GB));
            out.net_down_mbps = self.sum(down).map_or(0.0, |v| round1(v / BYTES_PER_MB));
            out.net_up_mbps = self.sum(up).map_or(0.0, |v| round1(v / BYTES_PER_MB));
            out
        }
    }

    impl Drop for SystemMeters {
        fn drop(&mut self) {
            // SAFETY: query própria, fechada uma vez.
            unsafe { PdhCloseQuery(self.query) };
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn samples_the_system_disk() {
            let mut meters = super::SystemMeters::open().expect("PDH disponível");
            let first = meters.sample();
            assert!(first.disk_percent > 0.0 && first.disk_percent <= 100.0);
        }
    }
}
