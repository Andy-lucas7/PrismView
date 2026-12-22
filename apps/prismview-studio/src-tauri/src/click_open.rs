//! Cliques `OPEN_URL` / `OPEN_APP` da prévia do Studio. Mesmas regras do motor
//! (`prismview-engine`, `platform/windows/shell.rs`): URL só `http(s)`/`mailto`; app só
//! `exe|lnk|appref-ms` local e absoluto.

use std::path::Path;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const OPEN_APP_EXTENSIONS: [&str; 3] = ["exe", "lnk", "appref-ms"];

fn validate(target: &str, is_url: bool) -> Result<(), String> {
    if target.is_empty() {
        return Err("alvo vazio".into());
    }
    if is_url {
        let lower = target.to_ascii_lowercase();
        return ["http://", "https://", "mailto:"]
            .iter()
            .any(|p| lower.starts_with(p))
            .then_some(())
            .ok_or_else(|| "URL recusada".into());
    }
    let normalized = target.replace('/', "\\");
    let path = Path::new(&normalized);
    let ext_ok = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| OPEN_APP_EXTENSIONS.iter().any(|ok| e.eq_ignore_ascii_case(ok)));
    if normalized.starts_with("\\\\") || !path.is_absolute() || !ext_ok || !path.is_file() {
        return Err("aplicativo recusado".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn open_click_target(target: String, is_url: bool) -> Result<(), String> {
    let target = target.trim();
    validate(target, is_url)?;
    let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` termina em NUL e vive até o fim da chamada.
    let result = unsafe {
        ShellExecuteW(HWND::default(), w!("open"), PCWSTR(wide.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW falhou ({})", result.0 as isize))
    }
}

#[cfg(test)]
mod tests {
    use super::validate;

    #[test]
    fn rejects_scripts_unc_and_odd_schemes() {
        assert!(validate("https://example.com", true).is_ok());
        assert!(validate("file:///c:/x", true).is_err());
        assert!(validate("javascript:1", true).is_err());
        assert!(validate("\\\\host\\share\\a.exe", false).is_err());
        assert!(validate("a.exe", false).is_err());
        assert!(validate("C:/Windows/x.bat", false).is_err());
    }
}
