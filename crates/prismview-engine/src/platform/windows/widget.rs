//! Janela de widget nativo (Entrega 3): popup sem borda, fora da barra de tarefas, nunca ativa,
//! com conteúdo 100% DirectComposition (`WS_EX_NOREDIRECTIONBITMAP`: sem bitmap GDI por trás,
//! o alpha pré-multiplicado da cadeia é composto direto sobre o desktop).
//!
//! - destravado: arrastar move (com encaixe em bordas de monitor e outros widgets); puxar o
//!   canto inferior direito redimensiona (Shift = proporção livre); ambos sem ativar a janela;
//! - clique (sem arrasto), travado ou não → `SIG_WIDGET_CLICK` (toques 2D / CLICK_MESH);
//! - botão direito → `SIG_WIDGET_MENU`;
//! - `click_through`: `WS_EX_TRANSPARENT | WS_EX_LAYERED` (alpha 255): o clique atravessa para o
//!   desktop e volta ao motor pelo toque observado (`DESKTOP_TAP`) testado contra o widget;
//! - `always_on_top`: `HWND_TOPMOST`; senão fica no fundo da pilha (`HWND_BOTTOM`), sobre o
//!   wallpaper e atrás das janelas normais.
//!
//! O wndproc só lê flags do `GWLP_USERDATA` e seta sinais (sem `RefCell`, sem alocação).

use ::windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, DragQueryPoint, HDROP};
use ::windows::Win32::UI::WindowsAndMessaging::WM_DROPFILES;
use ::windows::core::{w, PCWSTR};
use ::windows::Win32::Foundation::{
    GetLastError, BOOL, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use ::windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, ScreenToClient, ValidateRect, HDC, HMONITOR, MONITORINFO,
};
use ::windows::Win32::UI::HiDpi::GetDpiForWindow;
use ::windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, VK_SHIFT};
use ::windows::Win32::UI::WindowsAndMessaging::WindowFromPoint;
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, GetClientRect, GetCursorPos, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowRect, IsWindow, LoadCursorW, RegisterClassExW, SetCursor,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA, GWL_EXSTYLE, HMENU,
    HTCLIENT, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDC_SIZENWSE, LWA_ALPHA, MA_NOACTIVATE,
    SM_CXDRAG, SM_CYDRAG, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WM_CAPTURECHANGED, WM_DPICHANGED, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use super::signals::{self, SIG_REPAINT, SIG_WIDGET_MOVED};
use super::widget_drag::{self, Guides, RESIZE_GRIP, SNAP_DISTANCE};
use super::util::{id_from_hwnd, last_os_error, os_error};
use crate::platform::{NativeWindowId, PlatformResult};

const FLAG_LOCKED: isize = 1 << 0;
const FLAG_CLICK_THROUGH: isize = 1 << 1;

#[inline]
fn widget_class() -> PCWSTR {
    w!("PrismViewNativeWidget")
}

/// Estado inicial/novo da janela (px físicos do desktop virtual).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WidgetWindowConfig {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub always_on_top: bool,
    pub locked: bool,
    pub click_through: bool,
}

/// Dono do HWND: destruída no `Drop` (soltar a superfície/presenter antes).
pub struct WidgetWindow {
    hwnd: HWND,
}

pub(crate) fn register_class(hinstance: HINSTANCE) -> PlatformResult<()> {
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(widget_wndproc),
        hInstance: hinstance,
        lpszClassName: widget_class(),
        ..Default::default()
    };
    unsafe {
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(last_os_error("RegisterClassExW(widget)"));
        }
    }
    Ok(())
}

fn ex_style(cfg: &WidgetWindowConfig) -> u32 {
    let mut ex = WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_NOREDIRECTIONBITMAP.0;
    if cfg.always_on_top {
        ex |= WS_EX_TOPMOST.0;
    }
    if cfg.click_through {
        ex |= WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0;
    }
    ex
}

fn flag_bits(cfg: &WidgetWindowConfig) -> isize {
    (if cfg.locked { FLAG_LOCKED } else { 0 }) | (if cfg.click_through { FLAG_CLICK_THROUGH } else { 0 })
}

impl WidgetWindow {
    pub(crate) fn create(hinstance: HINSTANCE, cfg: &WidgetWindowConfig) -> PlatformResult<Self> {
        unsafe {
            let hwnd = CreateWindowExW(
                ::windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(ex_style(cfg)),
                widget_class(),
                w!("PrismView Widget"),
                WS_POPUP,
                cfg.x,
                cfg.y,
                i32::try_from(cfg.width.max(1)).unwrap_or(i32::MAX),
                i32::try_from(cfg.height.max(1)).unwrap_or(i32::MAX),
                HWND::default(),
                HMENU::default(),
                hinstance,
                None,
            )
            .map_err(|e| os_error("CreateWindowExW(widget)", e))?;
            let this = Self { hwnd };
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, flag_bits(cfg));
            if cfg.click_through {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            }
            this.apply_z_order(cfg.always_on_top);
            DragAcceptFiles(hwnd, true);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(this)
        }
    }

    pub fn id(&self) -> NativeWindowId {
        id_from_hwnd(self.hwnd)
    }

    /// Esta janela é a que está à frente no ponto (px do desktop virtual).
    pub fn is_top_at(&self, x: i32, y: i32) -> bool {
        unsafe { WindowFromPoint(POINT { x, y }) == self.hwnd() }
    }

    pub(crate) fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn is_alive(&self) -> bool {
        unsafe { IsWindow(self.hwnd).as_bool() }
    }

    fn apply_z_order(&self, always_on_top: bool) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        unsafe {
            if always_on_top {
                let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
            } else {
                let _ = SetWindowPos(self.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                let _ = SetWindowPos(self.hwnd, HWND_BOTTOM, 0, 0, 0, 0, flags);
            }
        }
    }

    /// Move/redimensiona (px físicos). Não muda z-order nem ativa.
    pub fn set_bounds(&self, x: i32, y: i32, width: u32, height: u32) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND::default(),
                x,
                y,
                i32::try_from(width.max(1)).unwrap_or(i32::MAX),
                i32::try_from(height.max(1)).unwrap_or(i32::MAX),
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }

    /// Aplica travado/sempre-no-topo/click-through sem recriar a janela.
    pub fn set_flags(&self, always_on_top: bool, locked: bool, click_through: bool) {
        let cfg = WidgetWindowConfig {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            always_on_top,
            locked,
            click_through,
        };
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, flag_bits(&cfg));
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex_style(&cfg) as isize);
            if click_through {
                let _ = SetLayeredWindowAttributes(self.hwnd, COLORREF(0), 255, LWA_ALPHA);
            }
            let _ = SetWindowPos(
                self.hwnd,
                HWND::default(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        self.apply_z_order(always_on_top);
    }

    /// Retângulo atual `(x, y, w, h)` em px físicos (após arrasto/DPI).
    pub fn bounds(&self) -> Option<(i32, i32, u32, u32)> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut r) }.ok()?;
        let w = u32::try_from((r.right - r.left).max(1)).unwrap_or(1);
        let h = u32::try_from((r.bottom - r.top).max(1)).unwrap_or(1);
        Some((r.left, r.top, w, h))
    }

    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for WidgetWindow {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

/// Arrasto em curso (só a thread do loop tem janelas; `Cell` evita reentrância do `RefCell`).
#[derive(Clone, Copy)]
struct Drag {
    hwnd: isize,
    /// Cursor (tela) ao apertar.
    from: (i32, i32),
    start: (i32, i32, i32, i32),
    resize: bool,
    moved: bool,
    xs: Guides,
    ys: Guides,
    snap: i32,
}

thread_local! {
    static DRAG: std::cell::Cell<Option<Drag>> = const { std::cell::Cell::new(None) };
}

/// Há um widget sendo movido/redimensionado agora (o motor só persiste ao soltar).
pub fn dragging() -> bool {
    DRAG.get().is_some_and(|d| d.moved)
}

fn scaled(px: i32, hwnd: HWND) -> i32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    px * dpi as i32 / 96
}

fn lparam_point(lparam: LPARAM) -> (i32, i32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

unsafe fn in_grip(hwnd: HWND, client: (i32, i32)) -> bool {
    let mut r = RECT::default();
    if GetClientRect(hwnd, &mut r).is_err() {
        return false;
    }
    let grip = scaled(RESIZE_GRIP, hwnd);
    client.0 >= r.right - grip && client.1 >= r.bottom - grip
}

fn locked(hwnd: HWND) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) & FLAG_LOCKED != 0 }
}

unsafe extern "system" fn add_monitor_guides(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let drag = &mut *(data.0 as *mut Drag);
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        for r in [info.rcMonitor, info.rcWork] {
            drag.xs.push(r.left);
            drag.xs.push(r.right);
            drag.ys.push(r.top);
            drag.ys.push(r.bottom);
        }
    }
    true.into()
}

unsafe fn begin_drag(hwnd: HWND, client: (i32, i32)) {
    let mut cursor = POINT::default();
    let mut rect = RECT::default();
    if GetCursorPos(&mut cursor).is_err() || GetWindowRect(hwnd, &mut rect).is_err() {
        return;
    }
    let mut drag = Drag {
        hwnd: hwnd.0 as isize,
        from: (cursor.x, cursor.y),
        start: (rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top),
        resize: !locked(hwnd) && in_grip(hwnd, client),
        moved: false,
        xs: Guides::default(),
        ys: Guides::default(),
        snap: scaled(SNAP_DISTANCE, hwnd),
    };
    let _ = EnumDisplayMonitors(HDC::default(), None, Some(add_monitor_guides), LPARAM(&mut drag as *mut Drag as isize));
    let mut other = HWND::default();
    while let Ok(found) = FindWindowExW(HWND::default(), other, widget_class(), PCWSTR::null()) {
        if found.is_invalid() {
            break;
        }
        other = found;
        let mut r = RECT::default();
        if found != hwnd && GetWindowRect(found, &mut r).is_ok() {
            drag.xs.push(r.left);
            drag.xs.push(r.right);
            drag.ys.push(r.top);
            drag.ys.push(r.bottom);
        }
    }
    DRAG.set(Some(drag));
    SetCapture(hwnd);
}

unsafe fn update_drag(hwnd: HWND) {
    let Some(mut drag) = DRAG.get().filter(|d| d.hwnd == hwnd.0 as isize) else {
        return;
    };
    let mut cursor = POINT::default();
    if GetCursorPos(&mut cursor).is_err() {
        return;
    }
    let (dx, dy) = (cursor.x - drag.from.0, cursor.y - drag.from.1);
    if !drag.moved {
        if locked(hwnd) || (dx.abs() < GetSystemMetrics(SM_CXDRAG) && dy.abs() < GetSystemMetrics(SM_CYDRAG)) {
            return;
        }
        drag.moved = true;
        DRAG.set(Some(drag));
    }
    let (x, y, w, h) = drag.start;
    if drag.resize {
        let free = GetKeyState(i32::from(VK_SHIFT.0)) < 0;
        let (nw, nh) = widget_drag::resize((w, h), (dx, dy), !free);
        let _ = SetWindowPos(hwnd, HWND::default(), x, y, nw, nh, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        signals::raise(SIG_WIDGET_MOVED);
    } else {
        let nx = drag.xs.snap(x + dx, w, drag.snap);
        let ny = drag.ys.snap(y + dy, h, drag.snap);
        let _ = SetWindowPos(hwnd, HWND::default(), nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

unsafe extern "system" fn widget_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTCLIENT as isize),
        WM_SETCURSOR => {
            let mut p = POINT::default();
            let resizing = DRAG.get().is_some_and(|d| d.moved && d.resize);
            let over = GetCursorPos(&mut p).is_ok()
                && ScreenToClient(hwnd, &mut p).as_bool()
                && !locked(hwnd)
                && in_grip(hwnd, (p.x, p.y));
            let shape = if over || resizing { IDC_SIZENWSE } else { IDC_ARROW };
            if let Ok(cursor) = LoadCursorW(None, shape) {
                SetCursor(cursor);
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            begin_drag(hwnd, lparam_point(lparam));
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            update_drag(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let drag = DRAG.take();
            let _ = ReleaseCapture();
            match drag {
                Some(d) if d.moved => signals::raise(SIG_WIDGET_MOVED),
                _ => {
                    let (x, y) = lparam_point(lparam);
                    signals::widget_clicked(hwnd, x, y);
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            // Captura perdida no meio do arrasto (Alt+Tab, menu): grava onde parou.
            if DRAG.take().is_some_and(|d| d.moved) {
                signals::raise(SIG_WIDGET_MOVED);
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            let drop = HDROP(wparam.0 as *mut _);
            let mut point = POINT::default();
            let _ = DragQueryPoint(drop, &mut point);
            // Só o 1º arquivo: um botão abre um arquivo por vez.
            let mut name = [0u16; 32768];
            let len = DragQueryFileW(drop, 0, Some(&mut name)) as usize;
            DragFinish(drop);
            if len > 0 {
                let path = std::path::PathBuf::from(String::from_utf16_lossy(&name[..len]));
                signals::widget_dropped(hwnd, point.x, point.y, path);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            signals::widget_menu(hwnd);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let _ = ValidateRect(hwnd, None);
            signals::raise(SIG_REPAINT);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // PMv2: adota o retângulo sugerido (mantém o tamanho lógico no monitor novo).
            let suggested = lparam.0 as *const RECT;
            if let Some(r) = suggested.as_ref() {
                let _ = SetWindowPos(
                    hwnd,
                    HWND::default(),
                    r.left,
                    r.top,
                    (r.right - r.left).max(1),
                    (r.bottom - r.top).max(1),
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
            signals::raise(SIG_WIDGET_MOVED);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
