//! Esme — barra dinámica para Windows 10/11.
//! Fase 1: ventana transparente, render GPU (Direct2D + DirectComposition), hover y bandeja.
//! Fase 2: multimedia (SMTC), letras sincronizadas (LRCLIB) y mascota animada.

#![windows_subsystem = "windows"]

// Recursos de Windows (ícono, manifiesto, versión) generados por tools/build-res.ps1.
#[link(name = "esme_res", kind = "static", modifiers = "+whole-archive")]
extern "C" {}

mod anim;
mod app;
mod ask_esme;
mod calc;
mod wndproc;
mod clipboard;
mod ical;
mod ocr;
mod productivity;
mod weather;
mod shelf;
mod system;
mod config;
mod fullscreen;
mod http;
mod lyrics;
mod mascot;
mod mixer;
mod media;
mod render;
mod settings;
mod todo;
mod tray;
mod update;
mod ui;
mod wifi;

use anim::{clamp01, Spring};
use config::Config;
use lyrics::Lyrics;
use mascot::{Mascot, Mood};
use media::{Cmd, MediaInfo};
use render::{AskView, ClipView, CollapsedSnap, Expanded, Frame, LyricsView, MediaView, MixerView, PrevSub, Renderer, ShelfView, TodayView};
use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use tray::*;
use ui::{Btn, Dims, Layout, CANVAS_H, CANVAS_W};
use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Ole::{OleInitialize, RegisterDragDrop};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{SetProcessWorkingSetSizeEx, SETPROCESSWORKINGSETSIZEEX_FLAGS};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, TrackMouseEvent, LASTINPUTINFO, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_MOUSELEAVE: u32 = 0x02A3;
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;
const WM_LYRICS: u32 = WM_APP + 3;

const T_EXPAND: usize = 1;
const T_COLLAPSE: usize = 2;
const T_CLOCK: usize = 3;
const T_TRIM: usize = 4;
const T_PROGRESS: usize = 5;
const T_LYRIC: usize = 6;
const T_BLINK: usize = 7;
const T_IDLE: usize = 8;
const T_GREET: usize = 9;
const T_BLINK_STEP: usize = 10;
/// Respaldo de WM_MOUSELEAVE (Windows a veces no lo manda si la región cambia): solo durante el hover.
const T_HOVERCHECK: usize = 11;
const T_FS: usize = 12;
const T_COPIED: usize = 13;
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
const T_TOAST: usize = 14;
const T_DROPCLOSE: usize = 15;
const HOTKEY_OCR: i32 = 1;
const HOTKEY_ASK: i32 = 2;
const T_OVERLAY: usize = 16;
const T_POMO: usize = 17;
const T_DATA: usize = 18;
/// Cursor parpadeante del input Direct2D (solo activo cuando `ask_on && ask.focus`).
const T_CARET: usize = 19;
/// Temporizador rápido lanzado desde el input (`timer 10m`).
const T_QTIMER: usize = 20;
/// Animaciones vivas (~12.5 FPS, máx. 15 FPS): ecualizador, Esme pensando y Pomodoro respirando. Solo corre mientras hacen falta.
const T_ANIM: usize = 21;
/// Clima y calendario se actualizan cada una hora.
const DATA_REFRESH_MS: u32 = 60 * 60 * 1000;
const WM_DATA: u32 = WM_APP + 9;

/// Resultados de los hilos de clima, calendario y tasas de cambio.
#[derive(Default)]
struct DataInbox {
    weather: Option<std::result::Result<weather::Weather, String>>,
    events: Option<std::result::Result<Vec<ical::Event>, String>>,
    rates: Option<calc::RatesCache>,
}
const OVERLAY_MS: u32 = 1600;
const CHARGER_OVERLAY_MS: u32 = 2200;
const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_POWERSETTINGCHANGE: usize = 0x8013;
const HSHELL_LANGUAGE: usize = 8;

/// Overlay del sistema que se está mostrando en la píldora.
struct SysOverlay {
    glyph: &'static str,
    text: String,
    level: Option<f32>,
    /// `Some(true)` = cargador conectado, `Some(false)` = con batería (dibuja anillo + porcentaje animado).
    charger: Option<bool>,
}

/// Salto pedido desde Esme (barra de progreso o línea de la letra).
struct SeekHold {
    /// Segundos pedidos y momento (FILETIME) del pedido; si está en pausa, la posición fija.
    pos: f64,
    stamp: i64,
    /// Lo que informaba la app justo antes del salto: mientras no cambie, sigue sin enterarse.
    base_pos: f64,
    base_stamp: i64,
    track: String,
}

/// Identifica el estado semántico de la píldora contraída para detectar transiciones (morph).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CollapsedKey {
    OverlayVol,
    OverlayBright,
    OverlayText(&'static str),
    Charger,
    Toast,
    QuickTimer,
    Pomo,
    Lyric,
    Minimal,
    Media,
    Mascot,
    Clock,
}
const WM_APPBAR: u32 = WM_APP + 4;
const ABN_FULLSCREENAPP: usize = 2;

/// Ventana principal, para los callbacks de eventos de Windows.
static MAIN_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Windows avisa: cambió la ventana en primer plano o se minimizó/restauró algo.
/// Agrupamos ráfagas de eventos con un timer corto y recién ahí revisamos pantallas completas.
unsafe extern "system" fn on_win_event(
    _: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let h = HWND(MAIN_HWND.load(std::sync::atomic::Ordering::Relaxed) as *mut _);
    SetTimer(Some(h), T_FS, 120, None);
}

const EXPAND_DELAY_MS: u32 = 90;
const COLLAPSE_DELAY_MS: u32 = 320;
/// 15 segundos de reposo absoluto antes de compactar superficie y devolver páginas a Windows.
const TRIM_DELAY_MS: u32 = 15_000;
/// Primer recorte tras arrancar (en un arranque de Windows todo carga lento, así que hay
/// otro a los 15 s y uno más a los 60 s).
const STARTUP_TRIM_MS: u32 = 5_000;
const LATE_TRIM_MS: u32 = 60_000;
const IDLE_CHECK_AWAKE_MS: u32 = 15_000;
const IDLE_CHECK_ASLEEP_MS: u32 = 1_000;

struct App {
    hwnd: HWND,
    /// Ventana de Ajustes (solo existe mientras está abierta).
    settings: Option<settings::Settings>,
    renderer: Option<Renderer>,
    tray: Tray,
    cfg: Config,
    // Animaciones.
    sw: Spring,
    sh: Spring,
    expand: Spring,
    /// Visibilidad del contenido expandido (cierre en dos tiempos: primero 1→0 en ~120 ms, luego se encoge la forma).
    content_vis: Spring,
    closing_content: bool,
    /// Morph de contenido en la píldora contraída (0→1 en ~220 ms).
    pill_morph: Spring,
    last_collapsed_key: CollapsedKey,
    last_collapsed_snap: CollapsedSnap,
    prev_collapsed: Option<CollapsedSnap>,
    /// Morph + deslizamiento entre páginas del panel expandido (0→1 en ~220 ms).
    page_morph: Spring,
    page_dir: f32,
    last_page: usize,
    last_has_media: bool,
    prev_page: Option<usize>,
    /// Copia liviana de filas del mezclador solo mientras dura su fundido saliente (~220 ms).
    prev_mixer_rows: Vec<(String, f32, bool)>,
    /// Rebote "gelatina" horizontal al llegar un overlay o toast (0 = reposo, pico ~+0.06).
    jelly: Spring,
    /// Tareas: progreso del tachado/relleno por ítem, "pop" del círculo y contador deslizante.
    todo_strike: Vec<Spring>,
    todo_pop: Spring,
    todo_pop_idx: Option<usize>,
    todo_done_prev: usize,
    todo_count_dir: f32,
    todo_count_anim: Spring,
    /// Agua: entrada escalonada de las 24 barritas al abrir Hoy, rebote de la hora actual y número deslizante.
    water_bars_open: Spring,
    water_bars_shown: bool,
    water_bar_bump: Spring,
    water_bump_hour: Option<usize>,
    water_prev: u32,
    water_dir: f32,
    water_num_anim: Spring,
    /// Cargador: conteo suave del porcentaje anterior al nuevo y barrido del anillo.
    charge_pct: Spring,
    charge_ring: Spring,
    /// Estante: entrada del archivo recién soltado (escala 0.9 → 1.0 + enfoque).
    shelf_enter: Spring,
    shelf_new_count: usize,
    /// Botones: compresión al apretar (~92 %) y retorno con resorte.
    pressed_btn: Option<Btn>,
    btn_down: bool,
    btn_scale: Spring,
    mascot_vis: Spring,
    lyric_scroll: Spring,
    last_tick: i64,
    qpf: i64,
    trim_pending: bool,
    // Interacción.
    hover: bool,
    pinned: bool,
    hover_btn: Option<Btn>,
    // Ventana y superficie gráfica dinámica (Fase 7).
    monitor: HMONITOR,
    hidden: bool,
    /// Modo juego manual (bandeja / Ajustes): no se guarda, al reiniciar Esme vuelve a verse.
    game_manual: bool,
    anim_timer: bool,
    anim_start: std::time::Instant,
    scale: f32,
    surf_w: f32,
    surf_h: f32,
    surf_compact: bool,
    win_w: i32,
    win_h: i32,
    last_region: (i32, i32, i32),
    taskbar_created: u32,
    // Reloj.
    time_text: String,
    date_text: String,
    // Multimedia.
    media_tx: Sender<Cmd>,
    media_shared: media::Shared,
    media: Option<MediaInfo>,
    progress_timer: bool,
    // Letras (inicialización diferida de canal compartido).
    lyrics_on: bool,
    lyrics: Option<Lyrics>,
    lyrics_key: String,
    lyrics_req: u64,
    lyrics_shared: Option<Arc<Mutex<Option<(u64, Lyrics)>>>>,
    lyric_current: Option<usize>,
    // Portapapeles.
    clip: clipboard::History,
    clip_on: bool,
    clip_copied: Option<usize>,
    // Estante de archivos.
    shelf: shelf::Shelf,
    shelf_on: bool,
    /// Hay archivos arrastrándose sobre el notch (o recién soltados).
    drop_open: bool,
    drop_hover: bool,
    /// Ítem del estante presionado: (índice, x, y) para detectar el arrastre hacia afuera.
    press: Option<(usize, f32, f32)>,
    _drop_target: Option<windows::Win32::System::Ole::IDropTarget>,
    // Aviso temporal en la píldora (ej. "Texto copiado").
    toast: Option<String>,
    // Panel "Hoy" (Fase 5 — carga diferida al abrir "Hoy" por primera vez).
    today_on: bool,
    today_loaded: bool,
    pomo: productivity::Pomodoro,
    water: productivity::Water,
    todo: todo::TodoList,
    mixer_on: bool,
    mixer: mixer::Mixer,
    /// Barritas del mezclador animadas (lo que se dibuja; el valor real está en `mixer`).
    mixer_vis: Vec<Spring>,
    /// Fila que se está arrastrando.
    mixer_drag: Option<usize>,
    todo_input: String,
    todo_focus: bool,
    todo_caret: bool,
    todo_scroll: usize,
    weather: Option<weather::Weather>,
    weather_msg: String,
    events: Vec<ical::Event>,
    cal_msg: String,
    inbox: Option<Arc<Mutex<DataInbox>>>,
    // Fase 6: Ask Esme, Traductor Rápido, Calculadora/Conversor Inline (carga diferida).
    ask_on: bool,
    ask: Option<ask_esme::AskState>,
    rates: Option<calc::RatesCache>,
    quick_timer: Option<(std::time::Instant, std::time::Duration, String)>,
    // Overlays del sistema (Fase 4).
    overlay: Option<SysOverlay>,
    /// Nivel animado de la barra del overlay (el volumen se desliza al valor nuevo).
    level: Spring,
    /// "¡Oh!" de los ojos: se agrandan un instante y vuelven con un rebotito.
    eye_pop: Spring,
    /// Posición pedida al adelantar/retroceder, que se mantiene mientras la app no informe
    /// otra (los navegadores como Chrome/Brave/Edge no actualizan la línea de tiempo tras un salto).
    seek_hold: Option<SeekHold>,
    /// Desfase animado de la barra de progreso tras un salto (va de la posición vieja a 0).
    seek_anim: Spring,
    /// Recortes de memoria extra en el arranque (la PC recién prendida carga todo tarde).
    startup_trims: u8,
    /// Aura del borde (R, G, B): va suave (sobreamortiguado) hacia el color de la carátula.
    aura: [Spring; 3],
    /// Al terminar el saludo de bienvenida, la mascota saluda con un saltito.
    greet_after_toast: bool,
    audio: Option<system::Audio>,
    _wifi: Option<wifi::Wifi>,
    shell_msg: u32,
    last_ac: Option<u32>,
    /// Último brillo informado (el primer aviso es el estado inicial y no se muestra).
    last_brightness: Option<u32>,
    /// Último porcentaje de batería (para avisar al cruzar 20 % y 10 %).
    last_battery: Option<u32>,
    // Mascota.
    mascot: Mascot,
    /// Última mascota elegida (para el fundido al desactivarla).
    last_pet: config::Pet,
    blink_timer: bool,
}

/// Contadores de diagnóstico (se vuelcan a noosa-debug.txt en TEMP si existe NOOSA_DEBUG).
static DBG_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static DBG_MEDIA: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Ejecuta `f` con el estado de la app si no está prestado (evita pánicos por reentrada).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn main() -> Result<()> {
    unsafe {
        // Una sola instancia.
        let _mutex = CreateMutexW(None, true, w!("Local\\EsmeSingleInstance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // OLE (STA): drag & drop del estante, WIC para las carátulas.
        let _ = OleInitialize(None);

        let hinst = GetModuleHandleW(None)?;
        let class = w!("EsmeNotch");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc::wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
            class,
            w!("Esme"),
            WS_POPUP,
            0,
            0,
            100,
            100,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;

        config::migrate_from_noosa();
        // Si el exe se movió o se actualizó en otra carpeta, el acceso directo de Inicio apunta al exe actual.
        // Solo se reescribe cuando apunta a otro lado: nunca en cada arranque.
        config::fix_autostart_target();
        let cfg = Config::load();
        let mut qpf = 0i64;
        let _ = QueryPerformanceFrequency(&mut qpf);
        let (media_tx, media_shared) = media::start(hwnd);
        let start = if cfg.notch_minimo { ui::MINIMAL } else { ui::PILL };
        let start_key = if cfg.notch_minimo {
            CollapsedKey::Minimal
        } else if cfg.pet().is_some() {
            CollapsedKey::Mascot
        } else {
            CollapsedKey::Clock
        };
        let pomo = productivity::Pomodoro::new(cfg.pomo_foco, cfg.pomo_descanso);
        let water = productivity::Water::load();
        let water_prev = water.glasses;
        let todo = todo::TodoList::load();
        let todo_strike: Vec<Spring> = todo
            .items
            .iter()
            .map(|it| Spring::new(if it.done { 1.0 } else { 0.0 }, 320.0, 0.0).with_eps(0.004))
            .collect();
        let todo_done_prev = todo.items.iter().filter(|it| it.done).count();
        let app = App {
            hwnd,
            settings: None,
            renderer: None,
            tray: Tray::new(hwnd),
            sw: Spring::new(start.w, 380.0, 0.28).with_eps(0.05),
            sh: Spring::new(start.h, 380.0, 0.28).with_eps(0.05),
            expand: Spring::new(0.0, 380.0, 0.28),
            content_vis: Spring::new(0.0, 1350.0, 0.0).with_eps(0.005),
            closing_content: false,
            pill_morph: Spring::new(1.0, 560.0, 0.0).with_eps(0.004),
            last_collapsed_key: start_key,
            last_collapsed_snap: CollapsedSnap::Minimal,
            prev_collapsed: None,
            page_morph: Spring::new(1.0, 560.0, 0.0).with_eps(0.004),
            page_dir: 0.0,
            last_page: 0,
            last_has_media: false,
            prev_page: None,
            prev_mixer_rows: Vec::new(),
            jelly: Spring::new(0.0, 480.0, 0.42).with_eps(0.001),
            todo_strike,
            todo_pop: Spring::new(1.0, 420.0, 0.45).with_eps(0.002),
            todo_pop_idx: None,
            todo_done_prev,
            todo_count_dir: 1.0,
            todo_count_anim: Spring::new(1.0, 420.0, 0.0).with_eps(0.004),
            water_bars_open: Spring::new(1.0, 120.0, 0.0).with_eps(0.004),
            water_bars_shown: false,
            water_bar_bump: Spring::new(1.0, 320.0, 0.25).with_eps(0.003),
            water_bump_hour: None,
            water_prev,
            water_dir: 1.0,
            water_num_anim: Spring::new(1.0, 420.0, 0.0).with_eps(0.004),
            charge_pct: Spring::new(0.0, 140.0, 0.0).with_eps(0.05),
            charge_ring: Spring::new(0.0, 160.0, 0.0).with_eps(0.003),
            shelf_enter: Spring::new(1.0, 340.0, 0.14).with_eps(0.003),
            shelf_new_count: 0,
            pressed_btn: None,
            btn_down: false,
            btn_scale: Spring::new(1.0, 520.0, 0.25).with_eps(0.002),
            // La mascota aparece con un rebote notorio.
            mascot_vis: Spring::new(0.0, 230.0, 0.38).with_eps(0.002),
            lyric_scroll: Spring::new(0.0, 220.0, 0.0).with_eps(0.002),
            cfg,
            last_tick: 0,
            qpf,
            trim_pending: false,
            hover: false,
            pinned: false,
            hover_btn: None,
            monitor: MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),
            hidden: false,
            game_manual: false,
            anim_timer: false,
            anim_start: std::time::Instant::now(),
            scale: 1.0,
            surf_w: CANVAS_W,
            surf_h: CANVAS_H,
            surf_compact: false,
            win_w: 0,
            win_h: 0,
            last_region: (-1, -1, -1),
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            time_text: String::new(),
            date_text: String::new(),
            media_tx,
            media_shared,
            media: None,
            progress_timer: false,
            lyrics_on: false,
            lyrics: None,
            lyrics_key: String::new(),
            lyrics_req: 0,
            lyrics_shared: None,
            lyric_current: None,
            clip: clipboard::History::load(),
            clip_on: false,
            clip_copied: None,
            shelf: shelf::Shelf::load(),
            shelf_on: false,
            drop_open: false,
            drop_hover: false,
            press: None,
            _drop_target: None,
            toast: None,
            today_on: false,
            today_loaded: false,
            pomo,
            water,
            todo,
            mixer_on: false,
            mixer: mixer::Mixer::default(),
            mixer_vis: Vec::new(),
            mixer_drag: None,
            todo_input: String::new(),
            todo_focus: false,
            todo_caret: false,
            todo_scroll: 0,
            weather: None,
            weather_msg: "Abrí «Hoy» para cargar el clima".into(),
            events: Vec::new(),
            cal_msg: String::new(),
            inbox: None,
            ask_on: false,
            ask: None,
            rates: None,
            quick_timer: None,
            overlay: None,
            level: Spring::new(0.0, 320.0, 0.05).with_eps(0.002),
            eye_pop: Spring::new(1.0, 260.0, 0.45).with_eps(0.002),
            seek_hold: None,
            seek_anim: Spring::new(0.0, 210.0, 0.0).with_eps(0.0008),
            startup_trims: 2,
            aura: [
                Spring::new(1.0, 60.0, -0.4).with_eps(0.003),
                Spring::new(0.72, 60.0, -0.4).with_eps(0.003),
                Spring::new(0.32, 60.0, -0.4).with_eps(0.003),
            ],
            greet_after_toast: false,
            audio: None,
            _wifi: None,
            shell_msg: 0,
            last_ac: None,
            last_brightness: None,
            last_battery: None,
            mascot: Mascot::new(),
            last_pet: config::Pet::Esme,
            blink_timer: false,
        };
        APP.with(|a| *a.borrow_mut() = Some(app));

        with_app(|a| {
            a.update_clock();
            a.layout();
            a.retarget();
            a.redraw();
            SetTimer(Some(a.hwnd), T_TRIM, STARTUP_TRIM_MS, None);
            SetTimer(Some(a.hwnd), T_IDLE, IDLE_CHECK_AWAKE_MS, None);
        });
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        // Modo juego / pantalla completa: eventos de Windows + aviso del shell (sin polling).
        MAIN_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
        use windows::Win32::UI::Accessibility::SetWinEventHook;
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let _ = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_win_event), 0, 0, flags);
        let _ = SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, None, Some(on_win_event), 0, 0, flags);
        let mut abd = windows::Win32::UI::Shell::APPBARDATA {
            cbSize: std::mem::size_of::<windows::Win32::UI::Shell::APPBARDATA>() as u32,
            hWnd: hwnd,
            uCallbackMessage: WM_APPBAR,
            ..Default::default()
        };
        windows::Win32::UI::Shell::SHAppBarMessage(windows::Win32::UI::Shell::ABM_NEW, &mut abd);
        with_app(|a| a.check_fullscreen());
        with_app(|a| a.say_hello());
        let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(hwnd);
        // Estante: el notch acepta archivos arrastrados.
        // Atajos globales: Ctrl+Alt+T (OCR) y Ctrl+Alt+Space (Ask Esme / Traductor), sin hooks globales.
        let target = shelf::DropTarget::new(hwnd);
        let _ = RegisterDragDrop(hwnd, &target);
        with_app(|a| a._drop_target = Some(target));
        use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_SPACE};
        let _ = RegisterHotKey(Some(hwnd), HOTKEY_OCR, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'T' as u32);
        let _ = RegisterHotKey(Some(hwnd), HOTKEY_ASK, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32);

        // Overlays del sistema: audio, Wi-Fi, idioma del teclado y cargador (todo por eventos).
        let audio = system::Audio::new(hwnd);
        let wifi = wifi::Wifi::new(hwnd);
        let _ = RegisterShellHookWindow(hwnd);
        let shell_msg = RegisterWindowMessageW(w!("SHELLHOOK"));
        let _ = windows::Win32::System::Power::RegisterPowerSettingNotification(
            HANDLE(hwnd.0),
            &windows::Win32::System::SystemServices::GUID_ACDC_POWER_SOURCE,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
        // Notebooks: brillo de la pantalla y porcentaje de batería (también son avisos de Windows).
        for guid in [
            windows::Win32::System::SystemServices::GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS,
            windows::Win32::System::SystemServices::GUID_BATTERY_PERCENTAGE_REMAINING,
        ] {
            let _ = windows::Win32::System::Power::RegisterPowerSettingNotification(HANDLE(hwnd.0), &guid, DEVICE_NOTIFY_WINDOW_HANDLE);
        }
        // Clima, calendario y tasas de cambio: carga 100% diferida (Fase 7) al abrir "Hoy" o "Ask Esme"
        // por primera vez, evitando inicializar WinRT Geolocation y WinHTTP/TLS al arrancar Esme.exe.
        with_app(|a| {
            a.audio = audio;
            a._wifi = wifi;
            a.shell_msg = shell_msg;
        });

        run_loop();
        APP.with(|a| a.borrow_mut().take());
        Ok(())
    }
}

/// Bucle de mensajes orientado a eventos: bloquea en GetMessage (0% CPU) salvo
/// mientras hay una animación, donde Present(vsync) marca el ritmo de los frames.
fn run_loop() {
    let mut msg = MSG::default();
    unsafe {
        loop {
            let animating = with_app(|a| a.is_animating()).unwrap_or(false);
            if animating {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        return;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                with_app(|a| a.tick());
            } else {
                let r = GetMessageW(&mut msg, None, 0, 0);
                if r.0 <= 0 {
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
