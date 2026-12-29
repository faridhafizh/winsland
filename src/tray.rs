use std::io::Write as _;
use std::thread;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, LR_DEFAULTCOLOR,
    MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, WM_APP, WM_NULL,
};

const APP_ICON_BYTES: &[u8] = include_bytes!("../assets/app.ico");

pub const WM_APP_TRAY: u32 = WM_APP + 2;

pub const CMD_DEMO: u32 = 1001;
pub const CMD_DISMISS: u32 = 1002;
pub const CMD_TOGGLE_AUTO_REMOVE: u32 = 1003;
pub const CMD_OPEN_PRIVACY: u32 = 1004;
pub const CMD_OPEN_DND: u32 = 1005;
pub const CMD_EXIT: u32 = 1006;
pub const CMD_DEMO_SCREENSHOT: u32 = 1007;

// Ambil gambar terbesar dari app.ico (semua entri PNG) menjadi HICON tanpa perlu resource compiler.
fn icon_from_ico(data: &[u8]) -> Option<HICON> {
    if data.len() < 6 || u16::from_le_bytes([data[2], data[3]]) != 1 {
        return None;
    }
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    let mut best: Option<(u32, usize, usize)> = None;
    for i in 0..count {
        let off = 6 + i * 16;
        if off + 16 > data.len() {
            break;
        }
        let w = if data[off] == 0 { 256 } else { data[off] as u32 };
        let h = if data[off + 1] == 0 { 256 } else { data[off + 1] as u32 };
        let size = u32::from_le_bytes(data[off + 8..off + 12].try_into().ok()?) as usize;
        let img_off = u32::from_le_bytes(data[off + 12..off + 16].try_into().ok()?) as usize;
        if img_off.checked_add(size)? > data.len() {
            continue;
        }
        let area = w * h;
        if best.map_or(true, |(best_area, _, _)| area > best_area) {
            best = Some((area, img_off, size));
        }
    }
    let (_, img_off, size) = best?;
    let image = &data[img_off..img_off + size];
    unsafe {
        CreateIconFromResourceEx(image, true, 0x0003_0000, 0, 0, LR_DEFAULTCOLOR).ok()
    }
}

fn load_app_icon() -> HICON {
    icon_from_ico(APP_ICON_BYTES)
        .or_else(|| unsafe { LoadIconW(HINSTANCE::default(), IDI_APPLICATION) }.ok())
        .unwrap_or_default()
}

pub fn add_tray_icon(hwnd: HWND) {
    let icon = load_app_icon();
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY,
        hIcon: icon,
        ..Default::default()
    };

    let tip: Vec<u16> = "Winsland\0".encode_utf16().collect();
    let len = tip.len().min(nid.szTip.len());
    nid.szTip[..len].copy_from_slice(&tip[..len]);

    // Saat autostart/logon, Explorer (taskbar) bisa belum siap; coba ulang hingga ~10 detik.
    for attempt in 0..40 {
        if unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
            return;
        }
        if attempt < 39 {
            thread::sleep(Duration::from_millis(250));
        }
    }
    let _ = writeln!(
        std::io::stderr(),
        "[tray] Gagal menambahkan icon system tray."
    );
}

pub fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
}

pub fn show_context_menu(hwnd: HWND, auto_remove_on: bool) -> u32 {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return 0;
    };

    let auto_label: Vec<u16> = if auto_remove_on {
        "Auto-Hapus dari Action Center: AKTIF\0"
    } else {
        "Auto-Hapus dari Action Center: NONAKTIF\0"
    }
    .encode_utf16()
    .collect();

    unsafe {
        let _ = AppendMenuW(menu, MF_STRING, CMD_DEMO as usize, w!("Kirim Notifikasi Uji (Demo)"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_DEMO_SCREENSHOT as usize,
            w!("Demo Screenshot"),
        );
        let _ = AppendMenuW(menu, MF_STRING, CMD_DISMISS as usize, w!("Tutup Notifikasi Saat Ini"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_TOGGLE_AUTO_REMOVE as usize,
            PCWSTR(auto_label.as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_OPEN_PRIVACY as usize,
            w!("Buka Izin Notifikasi Windows"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_OPEN_DND as usize,
            w!("Buka Pengaturan Do Not Disturb"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_EXIT as usize, w!("Keluar"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);

        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );

        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        selected.0 as u32
    }
}

pub fn open_windows_uri(hwnd: HWND, uri: PCWSTR) {
    unsafe {
        ShellExecuteW(
            hwnd,
            w!("open"),
            uri,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
