use std::collections::HashSet;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::{NOTIFICATION_DURATION_SECS, POLL_INTERVAL_MS, SCREENSHOT_DURATION_SECS};
use crate::screenshot::{capture_screenshot, ScreenshotImage};

pub const WM_APP_WAKE: u32 = WM_APP + 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationKind {
    Normal,
    Screenshot,
}

#[derive(Debug, Clone)]
pub struct IslandNotification {
    pub id: u32,
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub kind: NotificationKind,
    pub image: Option<Arc<ScreenshotImage>>,
    pub image_path: Option<PathBuf>,
    /// Durasi tampil sebelum auto-dismiss (screenshot 6 detik, normal 5 detik).
    pub duration_secs: f32,
}

impl IslandNotification {
    pub fn new(id: u32, app_name: String, title: String, body: String) -> Self {
        Self {
            id,
            app_name,
            title,
            body,
            kind: NotificationKind::Normal,
            image: None,
            image_path: None,
            duration_secs: NOTIFICATION_DURATION_SECS,
        }
    }

    pub fn is_screenshot(&self) -> bool {
        self.kind == NotificationKind::Screenshot && self.image.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerStatus {
    Starting,
    Allowed,
    Denied,
    Unavailable,
}

#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Status(ListenerStatus),
    Notification(IslandNotification),
}

pub fn spawn_notification_worker(
    hwnd_raw: isize,
    tx: Sender<WorkerEvent>,
    auto_remove: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };

        let wake = || {
            let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
            let _ = unsafe { PostMessageW(hwnd, WM_APP_WAKE, WPARAM(0), LPARAM(0)) };
        };

        let listener = match UserNotificationListener::Current() {
            Ok(l) => l,
            Err(e) => {
                let _ = writeln!(
                    std::io::stderr(),
                    "[listener] Gagal membuat UserNotificationListener: {e:?}"
                );
                let _ = tx.send(WorkerEvent::Status(ListenerStatus::Unavailable));
                wake();
                return;
            }
        };

        let mut status = listener
            .GetAccessStatus()
            .unwrap_or(UserNotificationListenerAccessStatus::Unspecified);

        if status == UserNotificationListenerAccessStatus::Unspecified {
            if let Ok(op) = listener.RequestAccessAsync() {
                if let Ok(res) = op.get() {
                    status = res;
                }
            }
        }

        if status != UserNotificationListenerAccessStatus::Allowed {
            let _ = writeln!(
                std::io::stderr(),
                "[listener] Akses belum diizinkan (status: {status:?}). Mode demo tetap aktif."
            );
            let _ = tx.send(WorkerEvent::Status(ListenerStatus::Denied));
            wake();
            // Tetap cek berkala siapa tahu user mengizinkan dari Settings tanpa restart
        } else {
            let _ = writeln!(
                std::io::stdout(),
                "[listener] UserNotificationListener aktif."
            );
            let _ = tx.send(WorkerEvent::Status(ListenerStatus::Allowed));
            wake();
        }

        let mut seen_ids: HashSet<u32> = HashSet::new();
        let mut seeded = false;
        let mut last_screenshot_path: Option<PathBuf> = None;
        let mut last_allowed = status == UserNotificationListenerAccessStatus::Allowed;

        while running.load(Ordering::Relaxed) {
            let current_access = listener
                .GetAccessStatus()
                .unwrap_or(UserNotificationListenerAccessStatus::Unspecified);
            let is_allowed = current_access == UserNotificationListenerAccessStatus::Allowed;

            if is_allowed != last_allowed {
                last_allowed = is_allowed;
                let _ = tx.send(WorkerEvent::Status(if is_allowed {
                    ListenerStatus::Allowed
                } else {
                    ListenerStatus::Denied
                }));
                wake();
                if is_allowed {
                    seeded = false;
                }
            }

            if is_allowed {
                if let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) {
                    if let Ok(list) = op.get() {
                        let count = list.Size().unwrap_or(0);
                        let mut current_ids = HashSet::with_capacity(count as usize);

                        for i in 0..count {
                            let Ok(notif) = list.GetAt(i) else { continue };
                            let Ok(id) = notif.Id() else { continue };
                            current_ids.insert(id);

                            if !seeded {
                                seen_ids.insert(id);
                                continue;
                            }

                            if seen_ids.insert(id) {
                                let app_name = notif
                                    .AppInfo()
                                    .ok()
                                    .and_then(|a| a.DisplayInfo().ok())
                                    .and_then(|d| d.DisplayName().ok())
                                    .map(|s| s.to_string())
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(|| "Windows".to_string());

                                let (title, body) = extract_toast_text(&notif, &app_name);

                                let notification = if is_snipping_tool_notification(
                                    &app_name, &title, &body,
                                ) {
                                    match capture_screenshot(last_screenshot_path.as_deref()) {
                                        Some((image, path)) => {
                                            let dims =
                                                format!("{}x{}", image.width, image.height);
                                            let source = path
                                                .as_ref()
                                                .and_then(|p| p.file_name())
                                                .map(|n| n.to_string_lossy().into_owned())
                                                .unwrap_or_else(|| "clipboard".to_string());
                                            if path.is_some() {
                                                last_screenshot_path = path.clone();
                                            }
                                            IslandNotification {
                                                id,
                                                app_name,
                                                title: "Screenshot".to_string(),
                                                body: format!("{dims} - {source}"),
                                                kind: NotificationKind::Screenshot,
                                                image: Some(image),
                                                image_path: path,
                                                duration_secs: SCREENSHOT_DURATION_SECS,
                                            }
                                        }
                                        None => IslandNotification::new(
                                            id, app_name, title, body,
                                        ),
                                    }
                                } else {
                                    IslandNotification::new(id, app_name, title, body)
                                };

                                let _ =
                                    tx.send(WorkerEvent::Notification(notification));
                                wake();

                                if auto_remove.load(Ordering::Relaxed) {
                                    let _ = listener.RemoveNotification(id);
                                }
                            }
                        }

                        seeded = true;
                        seen_ids.retain(|id| current_ids.contains(id));
                    }
                }
            }

            thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));
        }
    });
}

fn extract_toast_text(
    notif: &windows::UI::Notifications::UserNotification,
    fallback_title: &str,
) -> (String, String) {
    let mut lines: Vec<String> = Vec::new();

    if let Ok(inner) = notif.Notification() {
        if let Ok(visual) = inner.Visual() {
            if let Ok(generic_key) = KnownNotificationBindings::ToastGeneric() {
                if let Ok(binding) = visual.GetBinding(&generic_key) {
                    if let Ok(elems) = binding.GetTextElements() {
                        let count = elems.Size().unwrap_or(0);
                        for i in 0..count {
                            if let Ok(elem) = elems.GetAt(i) {
                                if let Ok(txt) = elem.Text() {
                                    let s = txt.to_string();
                                    if !s.trim().is_empty() {
                                        lines.push(s);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    match lines.len() {
        0 => (fallback_title.to_string(), "Notifikasi baru diterima.".to_string()),
        1 => (lines.remove(0), String::new()),
        _ => {
            let title = lines.remove(0);
            let body = lines.join(" • ");
            (title, body)
        }
    }
}

/// Toast dari Snipping Tool: nama aplikasi mengandung "snipping",
/// atau teksnya menyebut screenshot/snip yang jelas berasal dari Snipping Tool.
fn is_snipping_tool_notification(app_name: &str, title: &str, body: &str) -> bool {
    let app = app_name.to_ascii_lowercase();
    if app.contains("snipping") || app.contains("snip") {
        return true;
    }
    let text = format!("{title} {body}").to_ascii_lowercase();
    text.contains("snipping tool")
}

/// Notifikasi demo screenshot: memakai ikon aplikasi sendiri sebagai gambar contoh,
/// agar jalur render thumbnail/preview bisa diuji dari menu tray.
pub fn create_demo_screenshot(counter: u32) -> IslandNotification {
    use crate::screenshot::image_from_file;
    use std::path::Path;

    let icon_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("icon-512.png");
    let image = image_from_file(&icon_path);
    IslandNotification {
        id: 200_000 + counter,
        app_name: "Snipping Tool".to_string(),
        title: "Screenshot".to_string(),
        body: image
            .as_ref()
            .map(|img| format!("{}x{} - icon-512.png (demo)", img.width, img.height))
            .unwrap_or_else(|| "Demo screenshot".to_string()),
        kind: NotificationKind::Screenshot,
        image,
        image_path: None,
        duration_secs: SCREENSHOT_DURATION_SECS,
    }
}

pub fn create_demo_notification(counter: u32) -> IslandNotification {
    let samples = [
        ("WhatsApp", "Budi Santoso", "Malam ini jadi ngopi atau lanjut ngoding Rust bareng?"),
        ("VS Code", "Build Selesai", "cargo build --release berhasil tanpa warning (1.42s)."),
        ("Discord", "#general", "Raka membagikan link dokumentasi Windows API baru."),
        ("System", "Pembaruan Sistem", "Winsland berjalan normal dan menggantikan banner toast."),
    ];
    let (app, title, body) = samples[(counter as usize) % samples.len()];
    IslandNotification::new(
        100_000 + counter,
        app.to_string(),
        title.to_string(),
        body.to_string(),
    )
}
