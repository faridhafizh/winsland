#![windows_subsystem = "windows"]

mod config;
mod notification;
mod renderer;
mod screenshot;
mod tray;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

use windows::core::w;
use windows::Win32::Foundation::{
    COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetSystemMetrics, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassExW, SetTimer,
    SetWindowPos, TranslateMessage, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HMENU, HTCLIENT,
    HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW, MSG, SM_CXSCREEN, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    ULW_ALPHA, WM_CLOSE, WM_DESTROY, WM_ENDSESSION, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCHITTEST, WM_QUERYENDSESSION, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use config::*;
use notification::{
    create_demo_notification, create_demo_screenshot, spawn_notification_worker,
    IslandNotification, ListenerStatus, WorkerEvent, WM_APP_WAKE,
};
use renderer::{RenderFrame, Renderer};
use tray::{
    add_tray_icon, open_windows_uri, remove_tray_icon, show_context_menu, CMD_DEMO,
    CMD_DEMO_SCREENSHOT, CMD_DISMISS, CMD_EXIT, CMD_OPEN_DND, CMD_OPEN_PRIVACY,
    CMD_TOGGLE_AUTO_REMOVE, WM_APP_TRAY,
};

const TIMER_ID: usize = 1;

struct LayeredSurface {
    hdc_mem: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
}

impl LayeredSurface {
    fn new(width: u32, height: u32) -> Result<Self, String> {
        unsafe {
            let hdc_screen = GetDC(HWND::default());
            let hdc_mem = CreateCompatibleDC(hdc_screen);
            ReleaseDC(HWND::default(), hdc_screen);

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits_ptr: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                hdc_mem,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_ptr,
                HANDLE::default(),
                0,
            )
            .map_err(|e| format!("CreateDIBSection gagal: {e}"))?;

            let old_obj = SelectObject(hdc_mem, HGDIOBJ(bitmap.0));

            Ok(Self {
                hdc_mem,
                bitmap,
                old_obj,
                bits: bits_ptr as *mut u8,
                width,
                height,
            })
        }
    }

    fn buffer_mut(&mut self) -> &mut [u8] {
        let len = (self.width * self.height * 4) as usize;
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }

    fn present(&self, hwnd: HWND, win_x: i32, win_y: i32) {
        let pt_dst = POINT { x: win_x, y: win_y };
        let size = SIZE {
            cx: self.width as i32,
            cy: self.height as i32,
        };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };

        unsafe {
            let _ = UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size),
                self.hdc_mem,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.hdc_mem, self.old_obj);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.hdc_mem);
        }
    }
}

struct AppState {
    hwnd: HWND,
    win_x: i32,
    win_y: i32,
    surface: LayeredSurface,
    renderer: Renderer,
    rx: Receiver<WorkerEvent>,
    auto_remove: Arc<AtomicBool>,
    running: Arc<AtomicBool>,

    status: ListenerStatus,
    queue: VecDeque<IslandNotification>,
    expanded: bool,
    hovered: bool,
    demo_counter: u32,

    cur_w: f32,
    cur_h: f32,
    cur_r: f32,
    remaining_secs: f32,
    last_tick: Instant,
}

impl AppState {
    fn target_geometry(&self) -> (f32, f32, f32) {
        if self.queue.is_empty() {
            if self.hovered {
                (IDLE_HOVER_W, IDLE_HOVER_H, IDLE_HOVER_H * 0.5)
            } else {
                (IDLE_W, IDLE_H, IDLE_RADIUS)
            }
        } else if self.expanded {
            if self.queue.front().map_or(false, |n| n.is_screenshot()) {
                (
                    SCREENSHOT_EXPANDED_W,
                    SCREENSHOT_EXPANDED_H,
                    SCREENSHOT_EXPANDED_RADIUS,
                )
            } else {
                (EXPANDED_W, EXPANDED_H, EXPANDED_RADIUS)
            }
        } else {
            (PEEK_W, PEEK_H, PEEK_RADIUS)
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                WorkerEvent::Status(s) => self.status = s,
                WorkerEvent::Notification(n) => self.push_notification(n),
            }
        }
    }

    fn front_duration(&self) -> f32 {
        self.queue
            .front()
            .map(|n| n.duration_secs)
            .unwrap_or(NOTIFICATION_DURATION_SECS)
            .max(0.1)
    }

    fn push_notification(&mut self, notif: IslandNotification) {
        let was_empty = self.queue.is_empty();
        let duration = notif.duration_secs.max(0.1);
        self.queue.push_back(notif);
        if was_empty {
            self.expanded = false;
            self.remaining_secs = duration;
        }
    }

    fn dismiss_current(&mut self) {
        self.queue.pop_front();
        self.expanded = false;
        self.remaining_secs = if self.queue.is_empty() {
            0.0
        } else {
            self.front_duration()
        };
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().clamp(0.0, 0.05);
        self.last_tick = now;

        // Countdown notifikasi aktif (pause jika sedang di-hover atau mode expanded)
        if !self.queue.is_empty() && !self.hovered && !self.expanded {
            self.remaining_secs -= dt;
            if self.remaining_secs <= 0.0 {
                self.dismiss_current();
            }
        }

        // Smooth lerp independen frame rate
        let (tw, th, tr) = self.target_geometry();
        let alpha = 1.0 - (-ANIM_SPEED * dt).exp();
        self.cur_w += (tw - self.cur_w) * alpha;
        self.cur_h += (th - self.cur_h) * alpha;
        self.cur_r += (tr - self.cur_r) * alpha;

        if (tw - self.cur_w).abs() < 0.2 {
            self.cur_w = tw;
        }
        if (th - self.cur_h).abs() < 0.2 {
            self.cur_h = th;
        }
        if (tr - self.cur_r).abs() < 0.2 {
            self.cur_r = tr;
        }

        self.render();
    }

    fn render(&mut self) {
        let progress = if self.queue.is_empty() {
            0.0
        } else {
            (self.remaining_secs / self.front_duration()).clamp(0.0, 1.0)
        };

        let frame = RenderFrame {
            pill_w: self.cur_w,
            pill_h: self.cur_h,
            pill_radius: self.cur_r,
            notification: self.queue.front(),
            queue_len: self.queue.len(),
            expanded: self.expanded,
            hovered: self.hovered,
            progress,
            status: self.status,
        };

        let dst = self.surface.buffer_mut();
        self.renderer.render_into_bgra(&frame, dst);
        self.surface.present(self.hwnd, self.win_x, self.win_y);
    }

    fn is_point_inside_pill(&self, screen_x: i32, screen_y: i32) -> bool {
        let lx = (screen_x - self.win_x) as f32;
        let ly = (screen_y - self.win_y) as f32;
        let (px, py, pw, ph) = Renderer::pill_rect(self.cur_w, self.cur_h);
        lx >= px && lx <= px + pw && ly >= py && ly <= py + ph
    }
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn handle_menu_command(hwnd: HWND, cmd: u32) {
    match cmd {
        CMD_DEMO => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    // Setiap demo ke-4 menjadi demo screenshot, sisanya notifikasi teks biasa.
                    let notif = if app.demo_counter % 4 == 3 {
                        create_demo_screenshot(app.demo_counter)
                    } else {
                        create_demo_notification(app.demo_counter)
                    };
                    app.demo_counter += 1;
                    app.push_notification(notif);
                    app.render();
                }
            });
        }
        CMD_DEMO_SCREENSHOT => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let notif = create_demo_screenshot(app.demo_counter);
                    app.demo_counter += 1;
                    app.push_notification(notif);
                    app.render();
                }
            });
        }
        CMD_DISMISS => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.dismiss_current();
                    app.render();
                }
            });
        }
        CMD_TOGGLE_AUTO_REMOVE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow().as_ref() {
                    let prev = app.auto_remove.load(Ordering::Relaxed);
                    app.auto_remove.store(!prev, Ordering::Relaxed);
                }
            });
        }
        CMD_OPEN_PRIVACY => open_windows_uri(hwnd, w!("ms-settings:privacy-notifications")),
        CMD_OPEN_DND => open_windows_uri(hwnd, w!("ms-settings:quiethours")),
        CMD_EXIT => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        _ => {}
    }
}

fn open_popup_menu(hwnd: HWND) {
    let auto_on = APP.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|a| a.auto_remove.load(Ordering::Relaxed))
            .unwrap_or(false)
    });
    let cmd = show_context_menu(hwnd, auto_on);
    if cmd != 0 {
        handle_menu_command(hwnd, cmd);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let hit = APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|a| a.is_point_inside_pill(sx, sy))
                    .unwrap_or(false)
            });
            return if hit {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            };
        }
        WM_MOUSEMOVE => {
            let need_track = APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if !app.hovered {
                        app.hovered = true;
                        return true;
                    }
                }
                false
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.hovered = false;
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if !app.queue.is_empty() {
                        if app.expanded {
                            app.dismiss_current();
                        } else {
                            app.expanded = true;
                        }
                        app.render();
                    }
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            open_popup_menu(hwnd);
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let ev = lparam.0 as u32;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                open_popup_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_WAKE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.drain_events();
                    app.render();
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ID {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.tick();
                    }
                });
            }
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow().as_ref() {
                        app.running.store(false, Ordering::Relaxed);
                    }
                });
                unsafe {
                    PostQuitMessage(0);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow().as_ref() {
                    app.running.store(false, Ordering::Relaxed);
                }
            });
            let _ = KillTimer(hwnd, TIMER_ID);
            remove_tray_icon(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() -> Result<(), String> {
    // Single-instance: batalkan peluncuran kedua (mis. autostart + shortcut).
    let _instance_mutex = unsafe {
        let handle = CreateMutexW(None, true, w!("Local\\WinslandSingleInstance"))
            .map_err(|e| format!("CreateMutexW gagal: {e}"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        handle
    };

    let class_name = w!("WinslandClass");
    let hmodule = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("{e}"))?;
    let hinstance = HINSTANCE(hmodule.0);

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance,
        hCursor: unsafe { LoadCursorW(HINSTANCE::default(), IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: class_name,
        ..Default::default()
    };

    if unsafe { RegisterClassExW(&wc) } == 0 {
        return Err("RegisterClassExW gagal.".to_string());
    }

    let screen_w = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let win_x = (screen_w - CANVAS_W as i32) / 2;
    let win_y = 0;

    let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class_name,
            w!("Winsland"),
            WS_POPUP,
            win_x,
            win_y,
            CANVAS_W as i32,
            CANVAS_H as i32,
            HWND::default(),
            HMENU::default(),
            hinstance,
            None,
        )
    }
    .map_err(|e| format!("CreateWindowExW gagal: {e}"))?;

    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            win_x,
            win_y,
            CANVAS_W as i32,
            CANVAS_H as i32,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }

    let surface = LayeredSurface::new(CANVAS_W, CANVAS_H)?;
    let renderer = Renderer::new()?;

    let (tx, rx) = mpsc::channel();
    let auto_remove = Arc::new(AtomicBool::new(AUTO_REMOVE_DEFAULT));
    let running = Arc::new(AtomicBool::new(true));

    let mut initial_state = AppState {
        hwnd,
        win_x,
        win_y,
        surface,
        renderer,
        rx,
        auto_remove: Arc::clone(&auto_remove),
        running: Arc::clone(&running),
        status: ListenerStatus::Starting,
        queue: VecDeque::new(),
        expanded: false,
        hovered: false,
        demo_counter: 0,
        cur_w: IDLE_W,
        cur_h: IDLE_H,
        cur_r: IDLE_RADIUS,
        remaining_secs: 0.0,
        last_tick: Instant::now(),
    };

    initial_state.render();

    APP.with(|cell| {
        *cell.borrow_mut() = Some(initial_state);
    });

    add_tray_icon(hwnd);
    spawn_notification_worker(hwnd.0 as isize, tx, auto_remove, running);
    unsafe {
        SetTimer(hwnd, TIMER_ID, TIMER_INTERVAL_MS, None);
    }

    let _ = writeln!(
        std::io::stdout(),
        "Winsland berjalan. Klik kanan kapsul atau tray icon untuk menu demo/pengaturan."
    );

    let mut msg = MSG::default();
    loop {
        let ret = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) };
        if ret.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    Ok(())
}
