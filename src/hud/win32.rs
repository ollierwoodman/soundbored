//! Win32 HUD window: a layered, topmost, click-through popup that never
//! takes focus (so fullscreen games don't minimise).
//!
//! It's drawn like a piece of the main window: the same palette, Board keys,
//! keycaps, list rows and icons. Shapes come from the anti-aliased rasteriser
//! in [`super::raster`]; text from GDI (font linking for CJK names, ellipsis
//! truncation, ClearType); the frame is shown with per-pixel alpha
//! (`UpdateLayeredWindow`), so the rounded corners are smooth too.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use anyhow::Context;
use crossbeam_channel::{Receiver, Sender};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, AddFontMemResourceEx, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CENTER,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FF_DONTCARE, FW_NORMAL,
    FW_SEMIBOLD, GdiFlush, GetCurrentObject, GetDC, GetMonitorInfoW, GetTextExtentPoint32W, HBITMAP, HDC, HFONT, HGDIOBJ,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, OBJ_FONT, OUT_DEFAULT_PRECIS, ReleaseDC, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow, GetMessageW, HTTRANSPARENT, HWND_TOPMOST,
    KillTimer, MA_NOACTIVATE, MSG, PostQuitMessage, PostThreadMessageW, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetTimer, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_APP, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_TIMER, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use super::model::{self, HudLayout, OverlayLayout, Rect, SearchLayout};
use super::raster::{self, Canvas, RectF};
use super::{FeedView, HudContent, OverlayView, SearchView};
use crate::config::HudPosition;
use crate::palette::{self, Palette, Rgb, UNTAGGED};
use egui_phosphor::regular as icon;

const WM_HUD_COMMAND: u32 = WM_APP + 10;

const PREVIEW_TIMER: usize = 1;
const PREVIEW_MS: u32 = 3_000;

const fn colorref(c: Rgb) -> COLORREF {
    COLORREF(c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16)
}

pub enum HudCommand {
    Show(Arc<HudContent>),
    /// Show the key grid briefly (Settings preview), then hide.
    Preview(Arc<HudContent>),
    /// Show (or update) the library-search view.
    Search(Arc<SearchView>),
    /// Show (or update) the player-clip feed view.
    Feed(Arc<FeedView>),
    /// Show/update (`Some`) or hide (`None`) the corner overlay.
    Overlay(Option<Arc<OverlayView>>),
    Hide,
    Shutdown,
}

/// What the HUD is showing.
enum View {
    Grid(Arc<HudContent>),
    Search(Arc<SearchView>),
    Feed(Arc<FeedView>),
}

impl View {
    /// (position, HUD scale, text scale, opacity)
    fn placement(&self) -> (HudPosition, f32, f32, f32) {
        match self {
            View::Grid(c) => (c.position, c.scale, c.text_scale, c.opacity),
            View::Search(v) => (v.position, v.scale, v.text_scale, v.opacity),
            View::Feed(v) => (v.position, v.scale, v.text_scale, v.opacity),
        }
    }
}

// ----- fonts -----------------------------------------------------------------

/// The icon font (Phosphor, as in the main window) loaded into GDI.
static ICON_FONT: AtomicBool = AtomicBool::new(false);

fn load_icon_font() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let bytes = egui_phosphor::Variant::Regular.font_bytes();
        let mut count = 0u32;
        // An out parameter, though the binding types it `*const`.
        let count_out: *mut u32 = &mut count;
        let handle = unsafe { AddFontMemResourceEx(bytes.as_ptr().cast(), bytes.len() as u32, None, count_out) };
        if handle.is_invalid() || count == 0 {
            tracing::warn!("couldn't load the icon font for the HUD; it will draw without icons");
        } else {
            ICON_FONT.store(true, Ordering::Relaxed);
        }
    });
}

struct Fonts {
    title: HFONT,
    heading: HFONT,
    key: HFONT,
    name: HFONT,
    name_bold: HFONT,
    small: HFONT,
    keycap: HFONT,
    icon: HFONT,
    icon_large: HFONT,
    /// Pixel sizes these fonts were made for (to know when to rebuild).
    sizes: [i32; 6],
}

impl Fonts {
    fn new(layout: &HudLayout) -> Fonts {
        load_icon_font();
        let make = |px: i32, weight: i32, face: windows::core::PCWSTR| unsafe {
            CreateFontW(
                -px,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                FF_DONTCARE.0 as u32,
                face,
            )
        };
        let (normal, semi) = (FW_NORMAL.0 as i32, FW_SEMIBOLD.0 as i32);
        Fonts {
            title: make(layout.title_font_px, semi, w!("Segoe UI")),
            heading: make(layout.title_font_px, normal, w!("Segoe UI")),
            key: make(layout.key_font_px, semi, w!("Segoe UI")),
            name: make(layout.name_font_px, normal, w!("Segoe UI")),
            name_bold: make(layout.name_font_px, semi, w!("Segoe UI")),
            small: make(layout.small_font_px, normal, w!("Segoe UI")),
            keycap: make(layout.keycap_font_px, semi, w!("Segoe UI")),
            icon: make(layout.icon_font_px, normal, w!("Phosphor")),
            icon_large: make(layout.icon_font_px * 2, normal, w!("Phosphor")),
            sizes: Self::sizes_for(layout),
        }
    }

    fn sizes_for(l: &HudLayout) -> [i32; 6] {
        [l.title_font_px, l.key_font_px, l.name_font_px, l.small_font_px, l.keycap_font_px, l.icon_font_px]
    }

    /// Reuse `old` if it was made for the same sizes.
    fn reuse_or_new(old: Option<Fonts>, layout: &HudLayout) -> Fonts {
        match old {
            Some(f) if f.sizes == Fonts::sizes_for(layout) => f,
            Some(f) => {
                f.delete();
                Fonts::new(layout)
            }
            None => Fonts::new(layout),
        }
    }

    fn delete(&self) {
        for f in [self.title, self.heading, self.key, self.name, self.name_bold, self.small, self.keycap, self.icon, self.icon_large] {
            unsafe {
                let _ = DeleteObject(f.into());
            }
        }
    }
}

// ----- window state ------------------------------------------------------------

struct HudState {
    view: View,
    layout: HudLayout,
    search: SearchLayout,
    fonts: Option<Fonts>,
    /// Shown by "Preview HUD": hide when the preview timer fires.
    preview: bool,
    /// The key grid as last painted, shown again as is while nothing it
    /// depends on has changed (the HUD opens without repainting).
    grid: Option<(GridKey, Surface)>,
}

/// What a painted key grid depends on.
struct GridKey {
    content: Arc<HudContent>,
    scale: f32,
    text_scale: f32,
    high_contrast: bool,
}

impl GridKey {
    fn of(view: &View, scale: f32, text_scale: f32) -> Option<GridKey> {
        match view {
            View::Grid(content) => Some(GridKey { content: Arc::clone(content), scale, text_scale, high_contrast: super::high_contrast() }),
            _ => None,
        }
    }

    fn same(&self, other: &GridKey) -> bool {
        // The content is rebuilt whenever the board or settings change.
        Arc::ptr_eq(&self.content, &other.content)
            && self.scale == other.scale
            && self.text_scale == other.text_scale
            && self.high_contrast == other.high_contrast
    }
}

/// The corner overlay's window state.
struct OverlayState {
    view: Arc<OverlayView>,
    layout: OverlayLayout,
    /// The key-grid layout at the same scale (font sizes).
    grid: HudLayout,
    fonts: Fonts,
}

thread_local! {
    static STATE: RefCell<Option<HudState>> = const { RefCell::new(None) };
    static OVERLAY: RefCell<Option<OverlayState>> = const { RefCell::new(None) };
}

/// Cheap, cloneable way to drive the HUD from any thread.
#[derive(Clone)]
pub struct HudSender {
    thread_id: u32,
    tx: Sender<HudCommand>,
}

impl HudSender {
    pub fn show(&self, content: Arc<HudContent>) {
        self.send(HudCommand::Show(content));
    }

    pub fn search(&self, view: Arc<SearchView>) {
        self.send(HudCommand::Search(view));
    }

    pub fn preview(&self, content: Arc<HudContent>) {
        self.send(HudCommand::Preview(content));
    }

    pub fn feed(&self, view: Arc<FeedView>) {
        self.send(HudCommand::Feed(view));
    }

    pub fn overlay(&self, view: Option<Arc<OverlayView>>) {
        self.send(HudCommand::Overlay(view));
    }

    pub fn hide(&self) {
        self.send(HudCommand::Hide);
    }

    fn send(&self, cmd: HudCommand) {
        if self.tx.send(cmd).is_ok() {
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_HUD_COMMAND, WPARAM(0), LPARAM(0)) };
        }
    }
}

/// Handle to the HUD thread. Dropping it closes the window.
pub struct Hud {
    thread_id: u32,
    tx: Sender<HudCommand>,
    join: Option<JoinHandle<()>>,
}

impl Hud {
    pub fn start() -> anyhow::Result<Hud> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (ready_tx, ready_rx) = crossbeam_channel::bounded::<anyhow::Result<u32>>(1);
        let join = std::thread::Builder::new()
            .name("hud".into())
            .spawn(move || match create_window().and_then(|h| Ok((h, create_overlay_window()?))) {
                Ok((hwnd, overlay)) => {
                    let _ = ready_tx.send(Ok(unsafe { GetCurrentThreadId() }));
                    run_loop(hwnd, overlay, &rx);
                    unsafe {
                        let _ = DestroyWindow(overlay);
                        let _ = DestroyWindow(hwnd);
                    }
                    STATE.with(|s| {
                        if let Some(f) = s.borrow_mut().take().and_then(|st| st.fonts) {
                            f.delete();
                        }
                    });
                    OVERLAY.with(|o| {
                        if let Some(st) = o.borrow_mut().take() {
                            st.fonts.delete();
                        }
                    });
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })
            .context("spawning HUD thread")?;
        let thread_id = ready_rx.recv().context("HUD thread exited")??;
        Ok(Hud { thread_id, tx, join: Some(join) })
    }

    pub fn sender(&self) -> HudSender {
        HudSender { thread_id: self.thread_id, tx: self.tx.clone() }
    }

    pub fn show(&self, content: Arc<HudContent>) {
        self.sender().show(content);
    }

    pub fn hide(&self) {
        self.sender().hide();
    }
}

impl Drop for Hud {
    fn drop(&mut self) {
        self.sender().send(HudCommand::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// A layered (per-pixel alpha), topmost, click-through tool window that
/// never activates.
fn create_layered_window(
    class_name: windows::core::PCWSTR,
    title: windows::core::PCWSTR,
    proc: windows::Win32::UI::WindowsAndMessaging::WNDPROC,
) -> anyhow::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).context("GetModuleHandleW")?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc,
            hInstance: instance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class_name,
            title,
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .context("creating a HUD window")?;
        Ok(hwnd)
    }
}

fn create_window() -> anyhow::Result<HWND> {
    create_layered_window(w!("soundbored_hud"), w!("soundbored HUD"), Some(wnd_proc))
}

/// The overlay: same styles as the HUD, its own class and painter.
fn create_overlay_window() -> anyhow::Result<HWND> {
    create_layered_window(w!("soundbored_overlay"), w!("soundbored player clips"), Some(overlay_wnd_proc))
}

/// Work area and DPI scale of the monitor the user is looking at.
fn foreground_monitor() -> (Rect, f32) {
    unsafe {
        let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let rc = info.rcWork;
        (Rect { x: rc.left, y: rc.top, w: rc.right - rc.left, h: rc.bottom - rc.top }, dpi_x as f32 / 96.0)
    }
}

fn run_loop(hwnd: HWND, overlay: HWND, rx: &Receiver<HudCommand>) {
    let mut msg = MSG::default();
    loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        if msg.message == WM_HUD_COMMAND && msg.hwnd.is_invalid() {
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    HudCommand::Show(content) => show(hwnd, View::Grid(content), false),
                    HudCommand::Preview(content) => {
                        show(hwnd, View::Grid(content), true);
                        unsafe { SetTimer(Some(hwnd), PREVIEW_TIMER, PREVIEW_MS, None) };
                    }
                    HudCommand::Search(view) => show(hwnd, View::Search(view), false),
                    HudCommand::Feed(view) => show(hwnd, View::Feed(view), false),
                    HudCommand::Overlay(view) => show_overlay(overlay, view),
                    HudCommand::Hide => unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    },
                    HudCommand::Shutdown => unsafe { PostQuitMessage(0) },
                }
            }
        } else {
            unsafe { DispatchMessageW(&msg) };
        }
    }
}

fn show(hwnd: HWND, view: View, preview: bool) {
    let (position, scale, text_scale, opacity) = view.placement();
    let (work, dpi) = foreground_monitor();
    let scale = model::fit_scale(dpi * scale, text_scale, work.w * 96 / 100);
    let layout = model::layout(scale, text_scale);
    let search = model::search_layout(scale, text_scale);
    let (w, h) = (layout.width, layout.height);
    let (x, y) = model::place(work, (w, h), position);

    // `wnd_proc` only ever `try_borrow`s the state, so presenting while
    // it's borrowed here is safe.
    STATE.with(|s| {
        let Ok(mut s) = s.try_borrow_mut() else { return };
        let (fonts, grid) = match s.take() {
            Some(old) => (old.fonts, old.grid),
            None => (None, None),
        };
        let fonts = Fonts::reuse_or_new(fonts, &layout);
        let key = GridKey::of(&view, scale, text_scale);
        let st = s.insert(HudState { view, layout, search, fonts: Some(fonts), preview, grid });
        let cached = matches!((&key, &st.grid), (Some(k), Some((old, _))) if k.same(old));
        if cached {
            if let Some((_, surface)) = &st.grid {
                surface.present(hwnd, x, y, opacity);
            }
            return;
        }
        let Some(fonts) = st.fonts.as_ref() else { return };
        let surface = paint_surface(st.layout.width, st.layout.height, st.layout.radius, st.layout.border, |p| {
            paint_view(p, &st.view, &st.layout, &st.search, fonts)
        });
        let Some(surface) = surface else { return };
        surface.present(hwnd, x, y, opacity);
        if let Some(key) = key {
            st.grid = Some((key, surface));
        }
    });
}

fn show_overlay(hwnd: HWND, view: Option<Arc<OverlayView>>) {
    let Some(view) = view else {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        return;
    };
    let (work, dpi) = foreground_monitor();
    let scale = dpi * view.scale;
    let layout = model::overlay_layout(scale, view.text_scale, view.items.len(), view.notice.is_some());
    let (x, y) = model::place_overlay(work, (layout.width, layout.height), view.position);
    let opacity = view.opacity;
    let surface = OVERLAY.with(|o| {
        let mut o = o.borrow_mut();
        let grid = model::layout(scale, view.text_scale);
        let fonts = Fonts::reuse_or_new(o.take().map(|old| old.fonts), &grid);
        let st = o.insert(OverlayState { view, layout, grid, fonts });
        paint_surface(st.layout.width, st.layout.height, st.layout.radius, st.grid.border, |p| paint_overlay(p, st))
    });
    if let Some(surface) = surface {
        surface.present(hwnd, x, y, opacity);
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_TIMER if wparam.0 == PREVIEW_TIMER => {
            unsafe {
                let _ = KillTimer(Some(hwnd), PREVIEW_TIMER);
            }
            // Only hide if nothing real (hotkey HUD, search) replaced the preview.
            let still_preview = STATE.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|st| st.preview)));
            if still_preview == Some(true) {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn overlay_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

// ----- surfaces ------------------------------------------------------------------

/// An off-screen, top-down 32-bit DIB with a DC for GDI text.
struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    /// The DC's own font, put back after painting so ours can be deleted.
    old_font: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

impl Surface {
    fn new(w: i32, h: i32) -> Option<Surface> {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            if bits.is_null() {
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp.into());
            let old_font = GetCurrentObject(dc, OBJ_FONT);
            SetBkMode(dc, TRANSPARENT);
            Some(Surface { dc, bmp, old, old_font, bits: bits.cast(), w, h })
        }
    }

    /// The pixels (BGRA). Flushes pending GDI drawing first.
    fn pixels(&mut self) -> &mut [u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize)
        }
    }

    /// Show these pixels as the window's content at (`x`, `y`), at
    /// `opacity`, on top of everything, without taking focus.
    fn present(&self, hwnd: HWND, x: i32, y: i32, opacity: f32) {
        unsafe {
            let _ = GdiFlush();
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: (opacity.clamp(0.3, 1.0) * 255.0).round() as u8,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let (pos, size, src) = (POINT { x, y }, SIZE { cx: self.w, cy: self.h }, POINT { x: 0, y: 0 });
        unsafe {
            let screen = GetDC(None);
            if let Err(e) = UpdateLayeredWindow(
                hwnd,
                Some(screen),
                Some(&pos),
                Some(&size),
                Some(self.dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            ) {
                tracing::warn!("couldn't draw the HUD: {e}");
            }
            ReleaseDC(None, screen);
            // Re-assert topmost on every show: borderless games are often
            // topmost too, and the last window to claim it wins.
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, self.w, self.h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    /// The pixels as straight-alpha RGBA.
    fn read_rgba(&mut self) -> Vec<u8> {
        raster::bgra_premultiplied_to_rgba(self.pixels())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old_font);
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Paint a HUD panel: page background, `draw`, a hairline frame, and
/// transparent rounded corners.
fn paint_surface(w: i32, h: i32, radius: i32, border: f32, draw: impl FnOnce(&mut Painter)) -> Option<Surface> {
    let mut surface = Surface::new(w, h)?;
    let p = super::palette();
    Canvas::new(surface.pixels(), w as usize, h as usize).clear(p.page);
    let mut painter = Painter { surface: &mut surface, p };
    draw(&mut painter);
    unsafe {
        SelectObject(painter.surface.dc, painter.surface.old_font);
    }
    let frame = RectF::new(0.0, 0.0, w as f32, h as f32);
    let mut canvas = painter.canvas();
    canvas.round_rect(frame, radius as f32, None, Some((border, p.border_strong)));
    canvas.mask_premultiplied(frame, radius as f32);
    Some(surface)
}

// ----- painter -----------------------------------------------------------------

/// Hints as the main window writes them: keycaps, then what they do.
struct Hint<'a> {
    keys: &'a [&'a str],
    label: &'a str,
}

const fn hint<'a>(keys: &'a [&'a str], label: &'a str) -> Hint<'a> {
    Hint { keys, label }
}

/// Shapes and text into one surface.
struct Painter<'a> {
    surface: &'a mut Surface,
    p: &'static Palette,
}

impl Painter<'_> {
    fn canvas(&mut self) -> Canvas<'_> {
        let (w, h) = (self.surface.w as usize, self.surface.h as usize);
        Canvas::new(self.surface.pixels(), w, h)
    }

    fn shape(&mut self, r: RectF, radius: f32, fill: Option<Rgb>, stroke: Option<(f32, Rgb)>) {
        self.canvas().round_rect(r, radius, fill, stroke);
    }

    fn text(&mut self, text: &str, rect: Rect, font: HFONT, color: Rgb, flags: DRAW_TEXT_FORMAT) {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        if wide.is_empty() || rect.w <= 0 {
            return;
        }
        let mut rc = RECT { left: rect.x, top: rect.y, right: rect.right(), bottom: rect.bottom() };
        unsafe {
            SelectObject(self.surface.dc, font.into());
            SetTextColor(self.surface.dc, colorref(color));
            DrawTextW(self.surface.dc, &mut wide, &mut rc, flags | DT_NOPREFIX);
        }
    }

    /// One line, vertically centred, cut short with "…" if it doesn't fit.
    fn line(&mut self, text: &str, rect: Rect, font: HFONT, color: Rgb, align: DRAW_TEXT_FORMAT) {
        self.text(text, rect, font, color, align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    }

    fn width(&self, text: &str, font: HFONT) -> i32 {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mut size = SIZE::default();
        unsafe {
            SelectObject(self.surface.dc, font.into());
            let _ = GetTextExtentPoint32W(self.surface.dc, &wide, &mut size);
        }
        size.cx
    }

    /// An icon glyph, centred in `rect` (skipped if the icon font is missing).
    fn icon(&mut self, glyph: &str, rect: Rect, font: HFONT, color: Rgb) {
        if ICON_FONT.load(Ordering::Relaxed) {
            self.text(glyph, rect, font, color, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
    }

    fn keycap_width(&self, label: &str, l: &HudLayout, fonts: &Fonts) -> i32 {
        let pad = (12.0 * l.scale).round() as i32;
        (self.width(label, fonts.keycap) + pad).max(l.keycap_h - l.keycap_edge)
    }

    /// A keycap like the main window's: raised face, thicker bottom edge.
    /// Drawn at `x`, centred on `cy`; returns its width.
    fn keycap(&mut self, label: &str, x: i32, cy: i32, l: &HudLayout, fonts: &Fonts) -> i32 {
        let w = self.keycap_width(label, l, fonts);
        let h = l.keycap_h;
        let rect = Rect { x, y: cy - h / 2, w, h };
        let (p, r) = (self.p, l.keycap_radius);
        self.shape(RectF::from(rect), r, Some(p.border_strong), None);
        let face = RectF::new(rect.x as f32, rect.y as f32, w as f32, (h - l.keycap_edge) as f32).shrink(l.border);
        self.shape(face, (r - l.border).max(0.0), Some(p.raised), None);
        let face_px = Rect { x: rect.x, y: rect.y, w, h: h - l.keycap_edge };
        self.line(label, face_px, fonts.keycap, p.text, DT_CENTER);
        w
    }

    /// The width of a line of hints, as [`Painter::hints`] draws it.
    fn hints_width(&self, hints: &[Hint], l: &HudLayout, fonts: &Fonts) -> i32 {
        let gap = l.space;
        let dot = self.width("·", fonts.small) + 2 * gap;
        let mut total = 0;
        for (i, h) in hints.iter().enumerate() {
            if i > 0 {
                total += dot;
            }
            for (k, key) in h.keys.iter().enumerate() {
                total += self.keycap_width(key, l, fonts) + if k + 1 < h.keys.len() { gap / 2 } else { gap };
            }
            total += self.width(h.label, fonts.small);
        }
        total
    }

    /// "[Enter] search · [Esc] close", centred in `rect` (or starting at
    /// its left edge if it's too long to centre).
    fn hints(&mut self, hints: &[Hint], rect: Rect, l: &HudLayout, fonts: &Fonts) {
        let total = self.hints_width(hints, l, fonts);
        let mut x = rect.x + ((rect.w - total) / 2).max(0);
        let cy = rect.y + rect.h / 2;
        let gap = l.space;
        let p = self.p;
        for (i, h) in hints.iter().enumerate() {
            if i > 0 {
                let w = self.width("·", fonts.small);
                self.line("·", Rect { x: x + gap, y: rect.y, w, h: rect.h }, fonts.small, p.decoration, DT_LEFT);
                x += w + 2 * gap;
            }
            for (k, key) in h.keys.iter().enumerate() {
                x += self.keycap(key, x, cy, l, fonts) + if k + 1 < h.keys.len() { gap / 2 } else { gap };
            }
            let w = self.width(h.label, fonts.small);
            let room = (rect.right() - x).max(0);
            self.line(h.label, Rect { x, y: rect.y, w: w.min(room), h: rect.h }, fonts.small, p.text_secondary, DT_LEFT);
            x += w;
        }
    }

    /// The header: logo, "soundbored", the view's name. Returns the space
    /// left on the right for `extra`.
    fn header(&mut self, view_name: &str, rect: Rect, l: &HudLayout, fonts: &Fonts) -> Rect {
        let p = self.p;
        let logo = l.logo;
        let pixels = crate::icon::rgba(logo as u32);
        let ly = rect.y + (rect.h - logo) / 2;
        self.canvas().blit_rgba(rect.x, ly, logo as usize, logo as usize, &pixels);
        let mut x = rect.x + logo + l.space + l.space / 2;
        let name = "soundbored";
        let w = self.width(name, fonts.title);
        self.line(name, Rect { x, w, ..rect }, fonts.title, p.text, DT_LEFT);
        x += w + l.space;
        let dot = self.width("·", fonts.heading);
        self.line("·", Rect { x, w: dot, ..rect }, fonts.heading, p.decoration, DT_LEFT);
        x += dot + l.space;
        let w = self.width(view_name, fonts.heading);
        self.line(view_name, Rect { x, w: w.min(rect.right() - x), ..rect }, fonts.heading, p.text_secondary, DT_LEFT);
        x += w + 2 * l.space;
        Rect { x, w: (rect.right() - x).max(0), ..rect }
    }

    /// A list row's background: the selected one is tinted, with an accent
    /// bar along its left edge (like the Library and the settings menu).
    fn row(&mut self, r: Rect, selected: bool, l: &HudLayout) {
        if !selected {
            return;
        }
        let p = self.p;
        let rect = RectF::from(r);
        self.shape(rect, l.row_radius, Some(p.page.mix(p.accent, 0.16)), None);
        let bar = RectF::new(rect.x, rect.y, (3.0 * l.scale).round().max(2.0), rect.h);
        self.canvas().round_rect_clipped(rect, l.row_radius, p.accent, bar);
    }

    /// A centred icon and message, for empty lists.
    fn empty_state(&mut self, glyph: &str, text: &str, area: Rect, fonts: &Fonts) {
        let p = self.p;
        let icon_h = area.h / 3;
        let top = area.y + area.h / 2 - icon_h;
        self.icon(glyph, Rect { y: top, h: icon_h, ..area }, fonts.icon_large, p.text_dim);
        self.line(text, Rect { y: top + icon_h, h: icon_h / 2 + 8, ..area }, fonts.name, p.text_secondary, DT_CENTER);
    }
}

// ----- views ---------------------------------------------------------------------

fn paint_view(p: &mut Painter, view: &View, l: &HudLayout, s: &SearchLayout, fonts: &Fonts) {
    match view {
        View::Grid(content) => paint_grid(p, l, content, fonts),
        View::Search(v) => paint_search(p, s, l, v, fonts),
        View::Feed(v) => paint_feed(p, s, l, v, fonts),
    }
}

fn paint_grid(pt: &mut Painter, l: &HudLayout, content: &HudContent, fonts: &Fonts) {
    let p = pt.p;
    // Header, with the shortcut that opened it on the right.
    let right = pt.header("Play a clip", l.title, l, fonts);
    let keys: Vec<&str> = content.chord.split('+').filter(|k| !k.is_empty()).collect();
    let gap = l.space / 2;
    let keys_w: i32 = keys.iter().map(|k| pt.keycap_width(k, l, fonts) + gap).sum::<i32>() - gap;
    if !keys.is_empty() && keys_w <= right.w {
        let mut x = right.right() - keys_w;
        for k in &keys {
            x += pt.keycap(k, x, right.y + right.h / 2, l, fonts) + gap;
        }
    }

    // The keys, painted like the Board's.
    for (slot, r) in &l.cells {
        let cell = content.cells.get(slot.index()).cloned().unwrap_or_default();
        let tag = cell.name.as_ref().map(|_| cell.color.map_or(UNTAGGED, Rgb::from_array));
        let (fill, edge) = match tag {
            Some(t) => (palette::key_fill(p, t), palette::key_edge(p, t)),
            None => (p.key_empty, p.border_strong),
        };
        pt.shape(RectF::from(*r), l.cell_radius, Some(fill), Some((l.border, edge)));
        let inner = Rect { x: r.x + l.cell_pad_x, y: r.y + l.cell_pad_top, w: r.w - 2 * l.cell_pad_x, h: l.key_line_h };
        pt.line(&cell.key, inner, fonts.key, tag.map_or(p.text_dim, palette::key_label), DT_LEFT);
        if let Some(name) = &cell.name {
            let (first, second) = model::wrap_two_lines(name, inner.w, |t| pt.width(t, fonts.name));
            let line = |i: i32| Rect { y: inner.bottom() + i * l.name_line_h, h: l.name_line_h, ..inner };
            pt.line(&first, line(0), fonts.name, p.text, DT_LEFT);
            pt.line(&second, line(1), fonts.name, p.text, DT_LEFT);
        }
    }

    let mut hints = vec![hint(&[], "Press a key to play its clip"), hint(&["Enter"], "search")];
    if content.feed {
        hints.push(hint(&["Tab"], "player clips"));
    }
    hints.extend([hint(&["Esc"], "close"), hint(&["Backspace"], "stop all")]);
    pt.hints(&hints, l.footer, l, fonts);
}

fn paint_search(pt: &mut Painter, s: &SearchLayout, l: &HudLayout, view: &SearchView, fonts: &Fonts) {
    let p = pt.p;
    let right = pt.header("Search your clips", s.title, l, fonts);
    if !view.items.is_empty() {
        let n = view.items.len();
        let count = if n == 1 { "1 match".to_owned() } else { format!("{n} matches") };
        pt.line(&count, right, fonts.small, p.text_dim, DT_RIGHT);
    }

    // The search field: a well with an accent edge (it has focus).
    pt.shape(RectF::from(s.query), l.row_radius, Some(p.sidebar), Some((l.border, p.accent)));
    let icon_w = l.icon_font_px + s.pad;
    pt.icon(icon::MAGNIFYING_GLASS, Rect { x: s.query.x + s.pad / 2, w: icon_w, ..s.query }, fonts.icon, p.text_dim);
    let text = Rect { x: s.query.x + s.pad / 2 + icon_w, w: s.query.w - icon_w - s.pad * 2, ..s.query };
    let typed = pt.width(&view.query, fonts.heading).min(text.w);
    if view.query.is_empty() {
        pt.line("Type to search by name or tag", Rect { x: text.x + l.space, ..text }, fonts.heading, p.text_dim, DT_LEFT);
    } else {
        pt.line(&view.query, text, fonts.heading, p.text, DT_LEFT);
    }
    // The caret.
    let caret_h = (l.title_font_px as f32 * 1.3).round();
    let caret =
        RectF::new((text.x + typed + 1) as f32, s.query.y as f32 + (s.query.h as f32 - caret_h) / 2.0, (1.5 * l.scale).max(1.0), caret_h);
    pt.shape(caret, 0.0, Some(p.text), None);

    if view.items.is_empty() {
        let area = Rect { y: s.rows[0].y, h: s.rows.last().map_or(0, |r| r.bottom()) - s.rows[0].y, ..s.rows[0] };
        let msg = if view.library_empty {
            "Your library is empty: add clips in the soundbored window.".to_owned()
        } else {
            format!("No clips match “{}”", view.query)
        };
        pt.empty_state(icon::MAGNIFYING_GLASS, &msg, area, fonts);
    }
    for (i, (item, r)) in view.items.iter().zip(&s.rows).enumerate() {
        let selected = i == view.selected;
        pt.row(*r, selected, l);
        // Tag dot, name, and the key it's on.
        let dot = (8.0 * l.scale).round();
        let dot_x = (r.x + s.pad) as f32;
        let tag = item.color.map_or(UNTAGGED, Rgb::from_array);
        pt.shape(RectF::new(dot_x, r.y as f32 + (r.h as f32 - dot) / 2.0, dot, dot), dot / 2.0, Some(tag), None);
        let name_x = r.x + s.pad + dot as i32 + l.space + l.space / 2;
        let mut key_w = 0;
        if let Some(key) = &item.key {
            key_w = pt.keycap_width(key, l, fonts);
            pt.keycap(key, r.right() - s.pad - key_w, r.y + r.h / 2, l, fonts);
            key_w += l.space * 2;
        }
        let name_rect = Rect { x: name_x, w: r.right() - s.pad - key_w - name_x, ..*r };
        pt.line(&item.name, name_rect, if selected { fonts.name_bold } else { fonts.name }, p.text, DT_LEFT);
    }

    pt.hints(
        &[hint(&[], "Type to filter"), hint(&["↑", "↓"], "select"), hint(&["Enter"], "play"), hint(&["Esc"], "close")],
        s.footer,
        l,
        fonts,
    );
}

fn paint_feed(pt: &mut Painter, s: &SearchLayout, l: &HudLayout, view: &FeedView, fonts: &Fonts) {
    let p = pt.p;
    let right = pt.header("Player clips", s.title, l, fonts);
    if !view.items.is_empty() {
        let n = view.items.len();
        let count = if n == 1 { "1 clip".to_owned() } else { format!("{n} clips") };
        pt.line(&count, right, fonts.small, p.text_dim, DT_RIGHT);
    }
    pt.line(
        "Heard in voice chat, newest first. Press a key on the board to save the selected clip there.",
        s.query,
        fonts.small,
        p.text_secondary,
        DT_LEFT,
    );
    if view.items.is_empty() {
        let area = Rect { y: s.rows[0].y, h: s.rows.last().map_or(0, |r| r.bottom()) - s.rows[0].y, ..s.rows[0] };
        pt.empty_state(icon::MICROPHONE, &view.empty_text, area, fonts);
    }
    let start = model::scroll_start(view.selected, view.items.len(), s.rows.len());
    for (r, (i, item)) in s.rows.iter().zip(view.items.iter().enumerate().skip(start)) {
        let selected = i == view.selected;
        pt.row(*r, selected, l);
        let inner = Rect { x: r.x + s.pad, w: r.w - 2 * s.pad, ..*r };
        let meta = format!("{}  ·  {:.1} s  ·  {}", item.app, item.duration_ms as f32 / 1000.0, model::age_label(item.age_s));
        let meta_w = pt.width(&meta, fonts.small) + s.pad;
        pt.line(&meta, inner, fonts.small, if selected { p.text_secondary } else { p.text_dim }, DT_RIGHT);
        pt.line(
            &format!("“{}”", item.text),
            Rect { w: (inner.w - meta_w).max(0), ..inner },
            if selected { fonts.name_bold } else { fonts.name },
            p.text,
            DT_LEFT,
        );
    }
    pt.hints(
        &[
            hint(&["↑", "↓"], "pick"),
            hint(&["Space"], "hear"),
            hint(&[], "a key on the board saves it there"),
            hint(&["Enter"], "save"),
            hint(&["Del"], "dismiss"),
            hint(&["Tab"], "keys"),
            hint(&["Esc"], "close"),
        ],
        s.footer,
        l,
        fonts,
    );
}

fn paint_overlay(pt: &mut Painter, st: &OverlayState) {
    let (o, v, l, fonts) = (&st.layout, &st.view, &st.grid, &st.fonts);
    let p = pt.p;
    // Header: microphone icon and title.
    let icon_w = l.icon_font_px + l.space / 2;
    pt.icon(icon::MICROPHONE, Rect { w: icon_w, ..o.title }, fonts.icon, p.accent);
    let title = Rect { x: o.title.x + icon_w + l.space / 2, w: o.title.w - icon_w, ..o.title };
    pt.line("Player clips", title, fonts.name_bold, p.text, DT_LEFT);

    if let (Some(r), Some(text)) = (o.notice, &v.notice) {
        // A confirmation, like the main window's success toasts.
        pt.shape(RectF::from(r), l.row_radius, Some(p.page.mix(p.ok, 0.14)), Some((l.border, p.page.mix(p.ok, 0.55))));
        let icon_r = Rect { x: r.x + o.pad / 2, w: l.icon_font_px + o.pad / 2, ..r };
        pt.icon(icon::CHECK_CIRCLE, icon_r, fonts.icon, p.ok);
        let text = text.trim_start_matches('✓').trim_start();
        let tr = Rect { x: icon_r.right() + l.space / 2, w: r.right() - o.pad - icon_r.right(), ..r };
        pt.line(text, tr, fonts.name, p.text, DT_LEFT);
    }
    for ((text, app), r) in v.items.iter().zip(&o.rows) {
        pt.shape(RectF::from(*r), l.row_radius, Some(p.card), Some((l.border, p.border)));
        let inner = Rect { x: r.x + o.pad, w: r.w - 2 * o.pad, ..*r };
        let app_w = pt.width(app, fonts.small) + o.pad;
        pt.line(app, inner, fonts.small, p.text_dim, DT_RIGHT);
        pt.line(&format!("“{text}”"), Rect { w: (inner.w - app_w).max(0), ..inner }, fonts.name, p.text, DT_LEFT);
    }
    pt.line(&v.hint, o.hint, fonts.small, p.text_secondary, DT_CENTER);
}

// ----- off-screen rendering (Settings preview, tests) ----------------------------------

/// Paint a HUD view off-screen; returns (width, height, RGBA).
fn render(view: &View, scale: f32, text_scale: f32) -> (u32, u32, Vec<u8>) {
    let l = model::layout(scale, text_scale);
    let s = model::search_layout(scale, text_scale);
    let fonts = Fonts::new(&l);
    let rgba = paint_surface(l.width, l.height, l.radius, l.border, |p| paint_view(p, view, &l, &s, &fonts))
        .map(|mut surface| surface.read_rgba())
        .unwrap_or_default();
    fonts.delete();
    (l.width as u32, l.height as u32, rgba)
}

/// The key grid exactly as the HUD draws it, for the live preview in
/// Settings → HUD. Returns (width, height, straight-alpha RGBA).
pub fn render_grid_rgba(content: Arc<HudContent>, scale: f32, text_scale: f32) -> (u32, u32, Vec<u8>) {
    render(&View::Grid(content), scale, text_scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::{FeedItem, HudCell, SearchItem};

    fn save_png(name: &str, w: u32, h: u32, rgba: &[u8]) {
        assert_eq!(rgba.len(), (w * h * 4) as usize, "{name}: wrong size");
        assert!(rgba.as_chunks::<4>().0.iter().any(|p| p[0] > 0x80), "{name} looks blank");
        // Rounded, transparent corners; opaque inside.
        assert_eq!(rgba[3], 0, "{name}: top-left corner should be transparent");
        let mid = ((h / 2 * w + w / 2) * 4 + 3) as usize;
        assert_eq!(rgba[mid], 255, "{name}: inside should be opaque");
        if let Some(dir) = std::env::var_os("SOUNDBORED_HUD_PNG") {
            let path = std::path::Path::new(&dir).join(format!("hud_{name}.png"));
            image::save_buffer(&path, rgba, w, h, image::ColorType::Rgba8).unwrap();
        }
    }

    #[test]
    fn renders_feed_view_and_overlay() {
        let item = |text: &str, app: &str, ms: u64, age: u64| FeedItem { text: text.into(), app: app.into(), duration_ms: ms, age_s: age };
        let feed = |items: Vec<FeedItem>, selected: usize| {
            View::Feed(Arc::new(FeedView {
                items,
                selected,
                empty_text: "Nothing yet — bites appear when someone talks".into(),
                position: HudPosition::Center,
                scale: 1.0,
                text_scale: 1.0,
                opacity: 1.0,
            }))
        };
        let many: Vec<FeedItem> = (0..12)
            .map(|i| item(&format!("bite number {i}, with a fairly long line of transcribed speech"), "Discord", 1_500 + i * 100, i * 17))
            .collect();
        let full = feed(
            vec![
                item("No way he just did that", "Discord", 2_100, 12),
                item("BRUH", "cs2", 600, 40),
                item("who's got the bomb", "Discord", 1_400, 75),
            ],
            0,
        );
        for (name, view) in [("feed", full), ("feed_scrolled", feed(many, 10)), ("feed_empty", feed(vec![], 0))] {
            let (w, h, rgba) = render(&view, 1.5, 1.0);
            save_png(name, w, h, &rgba);
        }

        let overlay = Arc::new(OverlayView {
            items: vec![
                ("No way he just did that".into(), "Discord".into()),
                ("BRUH".into(), "Cs2".into()),
                ("who's got the bomb and why is it in the spawn again".into(), "Discord".into()),
            ],
            hint: "Ctrl+Alt+S, Tab to save".into(),
            notice: Some("✓ “BRUH” → Q (was “vine boom”)".into()),
            position: crate::config::OverlayPosition::Right,
            scale: 1.0,
            text_scale: 1.0,
            opacity: 1.0,
        });
        let scale = 1.5;
        let layout = model::overlay_layout(scale, 1.0, overlay.items.len(), true);
        let grid = model::layout(scale, 1.0);
        let fonts = Fonts::new(&grid);
        let st = OverlayState { view: overlay, layout, grid, fonts };
        let mut surface =
            paint_surface(st.layout.width, st.layout.height, st.layout.radius, st.grid.border, |p| paint_overlay(p, &st)).unwrap();
        save_png("overlay", st.layout.width as u32, st.layout.height as u32, &surface.read_rgba());
        st.fonts.delete();
    }

    /// Renders both HUD views. Set `SOUNDBORED_HUD_PNG=<dir>` to save them.
    #[test]
    fn renders_grid_and_search_views() {
        let mut cells = vec![HudCell::default(); crate::input::keys::SLOT_COUNT];
        for (i, c) in cells.iter_mut().enumerate() {
            c.key = crate::input::keys::Slot(i as u8).name();
        }
        let mut bind = |key: &str, name: &str| {
            cells[crate::input::keys::Slot::from_name(key).unwrap().index()].name = Some(name.into());
        };
        let palette = crate::library::TAG_PALETTE;
        bind("1", "BRUH");
        bind("2", "vine boom bass boosted");
        bind("Q", "vine boom very long clip name that wraps");
        bind("W", "supercalifragilisticexpialidocious");
        bind("A", "老师你好世界我们一起来唱歌吧");
        bind("S", "ok");
        bind("[", "no way he just did that");
        bind("/", "who's got the bomb");
        bind("E", "airhorn");
        bind("R", "sad violin");
        bind("D", "emotional damage");
        for (key, color) in [
            ("1", palette[1]),
            ("2", palette[1]),
            ("[", palette[2]),
            ("/", palette[2]),
            ("E", palette[3]),
            ("R", palette[4]),
            ("D", palette[5]),
            ("S", palette[9]),
        ] {
            cells[crate::input::keys::Slot::from_name(key).unwrap().index()].color = Some(color);
        }
        let grid = View::Grid(Arc::new(HudContent { chord: "Ctrl+Alt+S".into(), cells, feed: true, ..Default::default() }));
        let item =
            |name: &str, key: Option<&str>, color: Option<[u8; 3]>| SearchItem { name: name.into(), key: key.map(Into::into), color };
        let search = View::Search(Arc::new(SearchView {
            query: "bru".into(),
            items: vec![
                item("BRUH", Some("1"), Some(palette[1])),
                item("bruh sound effect #2 (extremely loud and very long title)", None, None),
                item("Bruno Mars - 24K Magic (intro)", Some("Q"), Some(palette[4])),
                item("brush teeth", None, None),
            ],
            selected: 1,
            library_empty: false,
            position: HudPosition::Center,
            scale: 1.0,
            text_scale: 1.0,
            opacity: 1.0,
        }));
        let empty = View::Search(Arc::new(SearchView {
            query: "zzz".into(),
            items: vec![],
            selected: 0,
            library_empty: false,
            position: HudPosition::Center,
            scale: 1.0,
            text_scale: 1.0,
            opacity: 1.0,
        }));
        for (name, view, ts) in [
            ("grid", &grid, 1.0),
            ("grid_text_small", &grid, 0.7),
            ("grid_text_large", &grid, 1.6),
            ("search", &search, 1.0),
            ("search_text_large", &search, 1.6),
            ("search_empty", &empty, 1.0),
        ] {
            let (w, h, rgba) = render(view, 1.5, ts);
            save_png(name, w, h, &rgba);
        }
        // High contrast follows the main window's setting.
        crate::hud::set_high_contrast(true);
        let (w, h, rgba) = render(&grid, 1.5, 1.0);
        crate::hud::set_high_contrast(false);
        save_png("grid_high_contrast", w, h, &rgba);
    }
}
