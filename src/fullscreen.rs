//! Detección de pantalla completa (juegos, videos) por monitor.
//! No hace polling: se consulta solo cuando Windows avisa un cambio de ventana en primer
//! plano, minimizado/restaurado, o el aviso ABN_FULLSCREENAPP del shell.

use windows::core::{BOOL, PWSTR};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

/// Juegos que cuentan como "modo juego" aunque estén maximizados con barra de título.
pub const JUEGOS_BASE: &[&str] = &["robloxplayerbeta.exe", "robloxplayer.exe", "windows10universal.exe"];
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

struct Scan<'a> {
    games: &'a [String],
    own: HWND,
    fg: HWND,
    decided: Vec<isize>,
    full: Vec<isize>,
}

/// Monitores cuyo contenido de arriba es una ventana a pantalla completa.
pub fn fullscreen_monitors(own: HWND, games: &[String]) -> Vec<isize> {
    let mut s = Scan { games, own, fg: unsafe { GetForegroundWindow() }, decided: Vec::new(), full: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut s as *mut Scan as isize));
    }
    s.full
}

unsafe extern "system" fn visit(hwnd: HWND, lp: LPARAM) -> BOOL {
    let s = &mut *(lp.0 as *mut Scan);
    if hwnd == s.own || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return true.into();
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    // Overlays (NVIDIA, Discord, etc.), ventanas de herramientas y "siempre visibles" que no
    // tienen el foco no cuentan: son capas transparentes encima del escritorio.
    if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) != 0 {
        return true.into();
    }
    if ex & WS_EX_TOPMOST.0 != 0 && hwnd != s.fg {
        return true.into();
    }
    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4).is_ok() && cloaked != 0 {
        return true.into();
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut cls) as usize;
    let class = String::from_utf16_lossy(&cls[..n]);
    if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        return true.into();
    }
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() || r.right - r.left < 50 || r.bottom - r.top < 50 {
        return true.into();
    }
    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let key = mon.0 as isize;
    if s.decided.contains(&key) {
        return true.into();
    }
    // La primera ventana real (en orden Z) sobre cada monitor decide.
    s.decided.push(key);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(mon, &mut mi).as_bool() {
        let m = mi.rcMonitor;
        let covers = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
        // Una ventana maximizada normal tiene barra de título: esa no es "modo juego".
        let has_caption = style & WS_CAPTION.0 == WS_CAPTION.0;
        let is_game = (IsZoomed(hwnd).as_bool() || covers) && s.games.iter().any(|g| *g == process_name(hwnd));
        if (covers && !has_caption) || is_game {
            s.full.push(key);
        }
    }
    true.into()
}

/// Carpetas donde se instalan los juegos (Steam, Epic, Riot, Xbox/Game Pass, EA, GOG, Ubisoft).
const GAME_DIRS: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\xboxgames\\",
    "\\ea games\\",
    "\\gog galaxy\\games\\",
    "\\ubisoft game launcher\\games\\",
    "\\minecraft launcher\\",
];
/// Lanzadores, clientes y ayudantes que viven en esas carpetas pero no son el juego.
const NOT_GAME: &[&str] = &["launcher", "client", "crash", "helper", "setup", "install", "update", "unins", "anticheat", "battleye", "redist"];
const BROWSERS: &[&str] = &["brave.exe", "chrome.exe", "msedge.exe", "firefox.exe", "opera.exe", "opera_gx.exe", "vivaldi.exe", "explorer.exe"];

/// Juegos que Windows ya reconoce (la Barra de juegos los anota en GameConfigStore).
/// Se lee cada 10 minutos como mucho, y solo cuando hace falta.
fn windows_known_games() -> Vec<String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap();
    if let Some((t, v)) = c.as_ref() {
        if t.elapsed() < Duration::from_secs(600) {
            return v.clone();
        }
    }
    let v = read_game_config_store();
    *c = Some((Instant::now(), v.clone()));
    v
}

fn read_game_config_store() -> Vec<String> {
    use windows::core::w;
    use windows::Win32::System::Registry::*;
    let mut out = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!("System\\GameConfigStore\\Children"), None, KEY_READ, &mut key).is_err() {
            return out;
        }
        let mut i = 0u32;
        loop {
            let mut name = [0u16; 128];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            i += 1;
            let mut buf = [0u16; 520];
            let mut size = (buf.len() * 2) as u32;
            let ok = RegGetValueW(
                key,
                windows::core::PCWSTR(name.as_ptr()),
                w!("MatchedExeFullPath"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut _),
                Some(&mut size),
            )
            .is_ok();
            if ok {
                let n = (size as usize / 2).saturating_sub(1).min(buf.len());
                let p = String::from_utf16_lossy(&buf[..n]).to_lowercase();
                let exe = p.rsplit('\\').next().unwrap_or("");
                if !p.is_empty() && !BROWSERS.contains(&exe) {
                    out.push(p);
                }
            }
            if i > 2000 {
                break;
            }
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// ¿Este ejecutable (ruta completa, en minúsculas) es un juego?
fn is_game_path(path: &str, games: &[String]) -> bool {
    let exe = path.rsplit('\\').next().unwrap_or("");
    if exe.is_empty() || BROWSERS.contains(&exe) {
        return false;
    }
    if games.iter().any(|g| g == exe) {
        return true;
    }
    let stem = exe.trim_end_matches(".exe");
    if GAME_DIRS.iter().any(|d| path.contains(d)) && !NOT_GAME.iter().any(|n| stem.contains(n)) {
        return true;
    }
    windows_known_games().iter().any(|g| g == path)
}

/// Juego en ventana o maximizado (sin F11): si la ventana en primer plano es de un juego,
/// devuelve su monitor. El resultado se recuerda por ventana para no abrir el proceso cada vez.
pub fn foreground_game_monitor(own: HWND, games: &[String]) -> Option<isize> {
    use std::sync::Mutex;
    static LAST: Mutex<(isize, bool)> = Mutex::new((0, false));
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == own || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return None;
        }
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() || r.right - r.left < 320 || r.bottom - r.top < 240 {
            return None;
        }
        let is_game = {
            let mut last = LAST.lock().unwrap();
            if last.0 == fg.0 as isize {
                last.1
            } else {
                let g = is_game_path(&process_path(fg), games);
                *last = (fg.0 as isize, g);
                g
            }
        };
        if is_game {
            Some(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST).0 as isize)
        } else {
            None
        }
    }
}

/// Nombre del ejecutable de la ventana, en minúsculas (ej. "robloxplayerbeta.exe").
fn process_name(hwnd: HWND) -> String {
    process_path(hwnd).rsplit('\\').next().unwrap_or("").to_string()
}

/// Ruta completa del ejecutable de la ventana, en minúsculas.
fn process_path(hwnd: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(h);
        if !ok {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize]).to_lowercase()
    }
}

/// Todos los monitores, el principal primero.
pub fn monitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn cb(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        (*(lp.0 as *mut Vec<HMONITOR>)).push(m);
        true.into()
    }
    let mut v: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
        let primary = MonitorFromPoint(windows::Win32::Foundation::POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        v.sort_by_key(|m| m.0 != primary.0);
    }
    v
}
