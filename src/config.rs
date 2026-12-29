// Dimensi kanvas transparan maksimum (cukup untuk kapsul expanded screenshot + shadow)
pub const CANVAS_W: u32 = 464;
pub const CANVAS_H: u32 = 288;
pub const TOP_MARGIN: f32 = 10.0;

// Dimensi tiap state kapsul
pub const IDLE_W: f32 = 136.0;
pub const IDLE_H: f32 = 34.0;
pub const IDLE_RADIUS: f32 = 17.0;

pub const IDLE_HOVER_W: f32 = 160.0;
pub const IDLE_HOVER_H: f32 = 38.0;

pub const PEEK_W: f32 = 392.0;
pub const PEEK_H: f32 = 84.0;
pub const PEEK_RADIUS: f32 = 24.0;

pub const EXPANDED_W: f32 = 424.0;
pub const EXPANDED_H: f32 = 136.0;
pub const EXPANDED_RADIUS: f32 = 26.0;

pub const SCREENSHOT_EXPANDED_W: f32 = 424.0;
pub const SCREENSHOT_EXPANDED_H: f32 = 252.0;
pub const SCREENSHOT_EXPANDED_RADIUS: f32 = 26.0;
pub const SCREENSHOT_DURATION_SECS: f32 = 6.0;
pub const SCREENSHOT_MAX_DIM: u32 = 640;

// Animasi & timer
pub const ANIM_SPEED: f32 = 13.5;
pub const TIMER_INTERVAL_MS: u32 = 16; // ~60 FPS
pub const NOTIFICATION_DURATION_SECS: f32 = 5.0;
pub const POLL_INTERVAL_MS: u64 = 750;

// Perilaku default penghapusan notifikasi dari Action Center
pub const AUTO_REMOVE_DEFAULT: bool = false;

// Warna tema (RGBA)
pub const PILL_BG: [u8; 4] = [12, 12, 16, 242];
pub const PILL_BORDER: [u8; 4] = [58, 60, 74, 150];
pub const TEXT_PRIMARY: [u8; 4] = [248, 249, 252, 255];
pub const TEXT_SECONDARY: [u8; 4] = [202, 206, 220, 255];
pub const TEXT_MUTED: [u8; 4] = [148, 153, 172, 255];
pub const PROGRESS_BG: [u8; 4] = [255, 255, 255, 28];

pub const STATUS_OK_COLOR: [u8; 4] = [52, 211, 153, 255];      // Hijau
pub const STATUS_WARN_COLOR: [u8; 4] = [251, 191, 36, 255];    // Oranye (akses belum/ditolak)
pub const STATUS_PENDING_COLOR: [u8; 4] = [148, 163, 184, 255]; // Abu-abu

// Path font sistem Windows
pub const FONT_REGULAR_PATHS: &[&str] = &[
    r"C:\Windows\Fonts\segoeui.ttf",
    r"C:\Windows\Fonts\arial.ttf",
];
pub const FONT_BOLD_PATHS: &[&str] = &[
    r"C:\Windows\Fonts\segoeuib.ttf",
    r"C:\Windows\Fonts\arialbd.ttf",
];
