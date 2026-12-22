//! Clima para `$wi(...)$` pela Open-Meteo (sem chave). Desligado até o usuário informar uma cidade;
//! consulta só quando alguma cena lê o clima, no máximo a cada 30 min, e guarda em disco.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::fx::WeatherTelemetry;

const FRESH_SECS: u64 = 30 * 60;
const RETRY: Duration = Duration::from_secs(5 * 60);

#[derive(Serialize, Deserialize, Default)]
struct Config {
    city: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct Cache {
    query: String,
    city: String,
    temp_c: f32,
    code: i32,
    is_day: bool,
    fetched_unix: u64,
}

fn file(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("PrismView").join("native").join(name))
}

fn read<T: for<'a> Deserialize<'a>>(name: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(file(name)?).ok()?).ok()
}

fn write<T: Serialize>(name: &str, value: &T) -> std::io::Result<()> {
    let path = file(name).ok_or(std::io::ErrorKind::NotFound)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(value)?)?;
    std::fs::rename(tmp, path)
}

/// Cidade configurada (`None` = clima desligado).
pub fn city() -> Option<String> {
    read::<Config>("weather.json").map(|c| c.city).filter(|c| !c.trim().is_empty())
}

/// Liga (com a cidade) ou desliga; desligar apaga o cache.
pub fn set_city(city: Option<&str>) -> std::io::Result<()> {
    if let Ok(mut last) = LAST_TRY.lock() {
        *last = None;
    }
    match city.map(str::trim).filter(|c| !c.is_empty()) {
        Some(city) => write("weather.json", &Config { city: city.into() }),
        None => {
            for name in ["weather.json", "weather_cache.json"] {
                if let Some(path) = file(name) {
                    let _ = std::fs::remove_file(path);
                }
            }
            Ok(())
        }
    }
}

static FETCHING: AtomicBool = AtomicBool::new(false);
static LAST_TRY: Mutex<Option<Instant>> = Mutex::new(None);

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Último clima guardado, sem consultar a rede.
pub fn cached() -> Option<WeatherTelemetry> {
    let query = city()?;
    load_cache(&query).map(Into::into)
}

fn load_cache(query: &str) -> Option<Cache> {
    read::<Cache>("weather_cache.json").filter(|c| c.query == query)
}

impl From<Cache> for WeatherTelemetry {
    fn from(c: Cache) -> Self {
        Self {
            temp_c: Some(c.temp_c),
            condition: condition(c.code).to_string(),
            code: c.code,
            city: c.city,
            is_day: c.is_day,
        }
    }
}

/// Último clima conhecido; se estiver velho, busca em segundo plano. `None` = desligado ou sem dado.
pub fn current() -> Option<WeatherTelemetry> {
    let query = city()?;
    let cache = load_cache(&query);
    if cache.as_ref().map_or(true, |c| now_unix().saturating_sub(c.fetched_unix) >= FRESH_SECS) {
        let due = LAST_TRY.lock().is_ok_and(|mut last| {
            let due = last.map_or(true, |t| t.elapsed() >= RETRY);
            if due {
                *last = Some(Instant::now());
            }
            due
        });
        if due && !FETCHING.swap(true, Ordering::AcqRel) {
            std::thread::spawn(move || {
                match fetch(&query) {
                    Some(cache) => {
                        if let Err(err) = write("weather_cache.json", &cache) {
                            eprintln!("[prism-core] clima: {err}");
                        }
                    }
                    None => eprintln!("[prism-core] clima: sem resposta para a cidade"),
                }
                FETCHING.store(false, Ordering::Release);
            });
        }
    }
    cache.map(Into::into)
}

/// Códigos WMO usados pela Open-Meteo.
fn condition(code: i32) -> &'static str {
    match code {
        0 => "Céu limpo",
        1 | 2 => "Parcialmente nublado",
        3 => "Nublado",
        45 | 48 => "Neblina",
        51..=57 => "Garoa",
        61..=67 | 80..=82 => "Chuva",
        71..=77 | 85 | 86 => "Neve",
        95..=99 => "Tempestade",
        _ => "Indefinido",
    }
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn fetch(query: &str) -> Option<Cache> {
    let found = get_json(
        "geocoding-api.open-meteo.com",
        &format!("/v1/search?count=1&language=pt&name={}", encode(query)),
    )?;
    let place = found.get("results")?.get(0)?;
    let (lat, lon) = (place.get("latitude")?.as_f64()?, place.get("longitude")?.as_f64()?);
    let data = get_json(
        "api.open-meteo.com",
        &format!("/v1/forecast?latitude={lat:.3}&longitude={lon:.3}&current=temperature_2m,weather_code,is_day"),
    )?;
    let current = data.get("current")?;
    Some(Cache {
        query: query.to_string(),
        city: place.get("name")?.as_str()?.to_string(),
        temp_c: current.get("temperature_2m")?.as_f64()? as f32,
        code: current.get("weather_code")?.as_i64()? as i32,
        is_day: current.get("is_day")?.as_i64()? != 0,
        fetched_unix: now_unix(),
    })
}

#[cfg(not(windows))]
fn get_json(_host: &str, _path: &str) -> Option<serde_json::Value> {
    None
}

#[cfg(windows)]
fn get_json(host: &str, path: &str) -> Option<serde_json::Value> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;

    struct Handle(*mut std::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: handle WinHTTP não nulo, fechado uma vez.
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
    let open = |raw: *mut std::ffi::c_void| (!raw.is_null()).then(|| Handle(raw));
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (host, path) = (wide(host), wide(path));
    // SAFETY: strings terminadas em zero e vivas durante as chamadas; buffer com o tamanho informado.
    unsafe {
        let session = open(WinHttpOpen(w!("weather-client"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 5000).ok()?;
        let connection = open(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = open(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let mut body = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut read).ok()?;
            if read == 0 || body.len() > 64 * 1024 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
        serde_json::from_slice(&body).ok()
    }
}
