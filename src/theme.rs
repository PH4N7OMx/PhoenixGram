use std::{
    borrow::Cow,
    collections::HashMap,
    io::Cursor,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui_kit::{
    App, Background, Hsla, RenderImage,
    component::{Theme, ThemeMode},
    linear_color_stop, linear_gradient, rgb, rgba,
};
use image::{ImageBuffer, Rgba, imageops::FilterType};
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};

// Official Telegram Desktop v7.5.1 animation timings (lib_ui/ui/basic.style, layers.style, dialogs.style).
pub(crate) const ANIM_BOX_MS: u64 = 200; // st::boxDuration
pub(crate) const ANIM_CLOSE_MS: u64 = 160;
pub(crate) const ANIM_SLIDE_WRAP_MS: u64 = 150; // st::slideWrapDuration
pub(crate) const ANIM_SLIDE_MS: u64 = 240; // st::slideDuration
pub(crate) const ANIM_FAST_MS: u64 = 150; // st::dialogsOnlineBadgeDuration / infoTopBarDuration

pub(crate) fn anim_duration(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Telegram Desktop's `PowerSaving::kAnimations`. GPUI Base copies the Windows
/// "Animation effects" switch into `App::reduce_motion`; Telegram ignores the system
/// switch and uses its own Battery and Animations setting, so this overrides it.
pub(crate) fn apply_interface_animations(enabled: bool, cx: &mut gpui_kit::App) {
    use gpui_kit::base::{ReduceMotionPreference, set_reduce_motion_preference};
    set_reduce_motion_preference(
        if enabled {
            ReduceMotionPreference::Allow
        } else {
            ReduceMotionPreference::Reduce
        },
        cx,
    );
}

/// Telegram Desktop's `anim::easeOutCubic` for fades and subtle lifts.
pub(crate) fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Telegram Desktop's `anim::easeOutCirc` used for drawers and slide transitions.
pub(crate) fn ease_out_circ(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0) - 1.0;
    (1.0 - x * x).max(0.0).sqrt()
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Serialize, Deserialize)]
pub(crate) enum AppTheme {
    #[default]
    Day,
    Night,
}

static IS_NIGHT_MODE: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_night_mode() -> bool {
    IS_NIGHT_MODE.load(Ordering::Relaxed)
}

pub(crate) fn current_theme() -> AppTheme {
    if is_night_mode() {
        AppTheme::Night
    } else {
        AppTheme::Day
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct UiPreferences {
    #[serde(default)]
    pub theme: AppTheme,
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    /// Telegram Desktop's rated recent emoji (`Core::Settings::_recentEmoji`).
    #[serde(default)]
    pub recent_emoji: Vec<RecentEmoji>,
    /// Chosen skin tone per base emoji (`Core::Settings::_emojiVariants`).
    #[serde(default)]
    pub emoji_variants: HashMap<String, String>,
    /// `Main::SessionSettings::archiveCollapsed`.
    #[serde(default)]
    pub archive_collapsed: bool,
    /// `Main::SessionSettings::archiveInMainMenu`.
    #[serde(default)]
    pub archive_in_main_menu: bool,
    /// `PowerSaving::kAnimations` off: Telegram ignores the system animation switch.
    #[serde(default = "default_true")]
    pub interface_animations: bool,
    /// `PowerSaving::kStickersChat` off.
    #[serde(default = "default_true")]
    pub autoplay_stickers: bool,
    /// Data and Storage autoplay for GIFs.
    #[serde(default = "default_true")]
    pub autoplay_gifs: bool,
    /// `Core::Settings::videoVolume`.
    #[serde(default = "default_video_volume")]
    pub video_volume: f64,
    /// `Core::Settings::videoPlaybackSpeed`.
    #[serde(default = "default_video_volume")]
    pub video_speed: f64,
    /// `PowerSaving::kEmojiChat` off.
    #[serde(default = "default_true")]
    pub autoplay_emoji_chat: bool,
    /// `PowerSaving::kEmojiStatus` off.
    #[serde(default = "default_true")]
    pub autoplay_emoji_status: bool,
    /// Notifications and Sounds: Allow sound (`Core::Settings::soundNotify`).
    #[serde(default = "default_true")]
    pub notify_sound: bool,
    /// Notifications and Sounds: Flash the taskbar icon (`flashBounceNotify`).
    #[serde(default = "default_true")]
    pub notify_flash: bool,
    #[serde(default)]
    pub notify_view: crate::desktop_notifications::NotifyView,
    /// Notifications and Sounds: Desktop notifications.
    #[serde(default = "default_true")]
    pub desktop_notifications: bool,
}

fn default_true() -> bool {
    true
}

fn default_video_volume() -> f64 {
    1.
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RecentEmoji {
    pub emoji: String,
    pub rating: u32,
}

fn default_sidebar_width() -> f32 {
    320.0
}

impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            theme: AppTheme::Day,
            sidebar_width: default_sidebar_width(),
            recent_emoji: Vec::new(),
            emoji_variants: HashMap::new(),
            archive_collapsed: false,
            archive_in_main_menu: false,
            interface_animations: true,
            autoplay_stickers: true,
            autoplay_gifs: true,
            autoplay_emoji_chat: true,
            autoplay_emoji_status: true,
            video_volume: default_video_volume(),
            video_speed: 1.,
            notify_sound: true,
            notify_flash: true,
            notify_view: Default::default(),
            desktop_notifications: true,
        }
    }
}

fn ui_prefs_path() -> Option<PathBuf> {
    let base = directories::BaseDirs::new()?;
    Some(
        base.data_local_dir()
            .join("Phoenixgram")
            .join("ui_prefs.json"),
    )
}

pub(crate) fn load_ui_preferences() -> UiPreferences {
    let Some(path) = ui_prefs_path() else {
        return UiPreferences::default();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return UiPreferences::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub(crate) fn save_ui_preferences(prefs: &UiPreferences) {
    let Some(path) = ui_prefs_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(prefs) {
        let _ = std::fs::write(path, json);
    }
}

#[inline]
fn pick(day: u32, night: u32) -> Hsla {
    rgb(if is_night_mode() { night } else { day }).into()
}

#[inline]
fn pick_rgba(day: u32, night: u32) -> Hsla {
    rgba(if is_night_mode() { night } else { day }).into()
}

pub(crate) const UNREAD_DIVIDER_HEIGHT: f32 = 32.;
pub(crate) const UNREAD_DIVIDER_MARGIN: f32 = 8.;
pub(crate) const WALLPAPER_DAY_ASSET_PATH: &str = "wallpaper/tg-default.png";
pub(crate) const WALLPAPER_NIGHT_ASSET_PATH: &str = "wallpaper/tg-night.png";
const BRAND_AVATAR_PNG: &[u8] = include_bytes!("../assets/phoenixgram-avatar.png");

/// Resamples the 512×512 RGBA Phoenixgram brand icon with Lanczos3 to exact physical pixels
/// (`phys_px × phys_px`) and caches the BGRA `RenderImage` so the intro logo renders 1:1 crisp
/// with transparent corners on every Windows DPI scale.
pub(crate) fn cached_brand_avatar(phys_px: u32) -> Option<Arc<RenderImage>> {
    static CACHE: OnceLock<Mutex<HashMap<u32, Arc<RenderImage>>>> = OnceLock::new();
    let phys_px = phys_px.clamp(32, 512);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(img) = guard.get(&phys_px)
    {
        return Some(Arc::clone(img));
    }
    let decoded =
        image::load_from_memory_with_format(BRAND_AVATAR_PNG, image::ImageFormat::Png).ok()?;
    let resized = if decoded.width() == phys_px && decoded.height() == phys_px {
        decoded
    } else {
        decoded.resize_exact(phys_px, phys_px, FilterType::Lanczos3)
    };
    let mut bgra = resized.into_rgba8();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let rendered = Arc::new(RenderImage::new([image::Frame::new(bgra)]));
    if let Ok(mut guard) = cache.lock() {
        guard.insert(phys_px, Arc::clone(&rendered));
    }
    Some(rendered)
}

pub(crate) fn wallpaper_asset_path() -> &'static str {
    if is_night_mode() {
        WALLPAPER_NIGHT_ASSET_PATH
    } else {
        WALLPAPER_DAY_ASSET_PATH
    }
}

const DEFAULT_PATTERN_MASK_PNG: &[u8] =
    include_bytes!("../assets/wallpaper/default-pattern-mask.png");

const PEER_PALETTE_MAP: [usize; 7] = [0, 7, 4, 1, 6, 3, 5];

const PEER_NAME_COLORS_DAY: [u32; 8] = [
    0xc0_3d33, // 1 red
    0x4f_ad2d, // 2 green
    0xd0_9306, // 3 yellow
    0x16_8acd, // 4 blue
    0x85_44d6, // 5 purple
    0xcd_4073, // 6 pink
    0x29_96ad, // 7 sea
    0xce_671b, // 8 orange
];

const PEER_NAME_COLORS_NIGHT: [u32; 8] = [
    0xff_887a, // 1 red
    0x7c_d96f, // 2 green
    0xee_c462, // 3 yellow
    0x71_bafa, // 4 blue
    0xb4_8bf2, // 5 purple
    0xf5_7ea8, // 6 pink
    0x65_d2e2, // 7 sea
    0xf7_a463, // 8 orange
];

const PEER_AVATAR_GRADIENTS: [(u32, u32); 8] = [
    (0xff_845e, 0xd4_5246), // 1 red
    (0x9a_d164, 0x46_ba43), // 2 green
    (0xe5_ca77, 0xe5_ca77), // 3 yellow
    (0x5c_affa, 0x40_8acf), // 4 blue (also Saved Messages)
    (0xb6_94f9, 0x6c_61df), // 5 purple
    (0xff_8aac, 0xd9_5574), // 6 pink
    (0x5b_cbe3, 0x35_9ad4), // 7 sea
    (0xfe_bb5b, 0xf6_8136), // 8 orange
];

/// Telegram Desktop draws every interface string with its bundled Open Sans
/// (`lib_ui/fonts`), so text metrics only match upstream with the same faces.
pub(crate) const UI_FONT_FAMILY: &str = "Open Sans";
/// `fsize` in `lib_ui/ui/basic.style`.
pub(crate) const UI_FONT_SIZE: f32 = 13.;
/// Open Sans ascent + descent (2189 + 600 of 2048 units). Telegram Desktop lays
/// text lines out at the font height (`lineHeight: 0px`).
pub(crate) const UI_LINE_HEIGHT_RATIO: f32 = 2789. / 2048.;

pub(crate) fn register_fonts(cx: &mut App) {
    let fonts = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/OpenSans-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/OpenSans-SemiBold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/OpenSans-Italic.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/OpenSans-SemiBoldItalic.ttf").as_slice()),
    ];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("Cannot register the bundled Open Sans fonts: {error}");
    }
}

/// Text line height Telegram Desktop uses for a font of `size` pixels.
pub(crate) fn line_height_for(size: f32) -> f32 {
    (size * UI_LINE_HEIGHT_RATIO).round()
}

pub(crate) fn apply_theme(mode: AppTheme, cx: &mut App) {
    let night = mode == AppTheme::Night;
    IS_NIGHT_MODE.store(night, Ordering::Relaxed);
    Theme::change(
        if night {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| {
        theme.font_family = UI_FONT_FAMILY.into();
        let colors = &mut theme.colors;
        if night {
            // Official Telegram Desktop v7.5.1 Night theme (Resources/night.tdesktop-theme).
            colors.background = rgb(0x17_212b).into();
            colors.foreground = rgb(0xf5_f5f5).into();
            colors.muted_foreground = rgb(0x70_8499).into();
            colors.primary = rgb(0x52_88c1).into();
            colors.primary_foreground = rgb(0xff_ffff).into();
            colors.button_primary = colors.primary;
            colors.button_primary_foreground = colors.primary_foreground;
            colors.button_primary_hover = rgb(0x4c_7fb5).into();
            colors.button_primary_active = rgb(0x42_71a3).into();
            colors.ring = rgb(0x52_88c1).into();
            colors.border = rgb(0x10_1921).into();
            colors.sidebar = rgb(0x17_212b).into();
            colors.sidebar_foreground = rgb(0xf5_f5f5).into();
            colors.sidebar_accent = rgb(0x2b_5278).into();
            colors.sidebar_accent_foreground = rgb(0xff_ffff).into();
            colors.list_hover = rgb(0x20_2b36).into();
            colors.popover = rgb(0x17_212b).into();
            colors.popover_foreground = rgb(0xf5_f5f5).into();
            colors.secondary = rgb(0x23_2e3c).into();
            colors.secondary_foreground = rgb(0xf5_f5f5).into();
            colors.muted = rgb(0x20_2b36).into();
            colors.accent = rgb(0x23_2e3c).into();
            colors.accent_foreground = rgb(0xf5_f5f5).into();
            colors.danger = rgb(0xec_3942).into();
            colors.title_bar = rgb(0x1f_2936).into();
            colors.title_bar_border = rgb(0x10_1921).into();
        } else {
            // Official Telegram Desktop v7.5.1 Day theme (lib_ui/ui/colors.palette).
            colors.background = rgb(0xff_ffff).into();
            colors.foreground = rgb(0x00_0000).into();
            colors.muted_foreground = rgb(0x99_9999).into();
            colors.primary = rgb(0x40_a7e3).into();
            colors.primary_foreground = rgb(0xff_ffff).into();
            colors.button_primary = colors.primary;
            colors.button_primary_foreground = colors.primary_foreground;
            colors.button_primary_hover = rgb(0x39_a5db).into();
            colors.button_primary_active = rgb(0x20_95d0).into();
            colors.ring = rgb(0x37_a1de).into();
            colors.border = rgb(0xe7_e7e7).into();
            colors.sidebar = rgb(0xff_ffff).into();
            colors.sidebar_foreground = rgb(0x00_0000).into();
            colors.sidebar_accent = rgb(0x41_9fd9).into();
            colors.sidebar_accent_foreground = rgb(0xff_ffff).into();
            colors.list_hover = rgb(0xf1_f1f1).into();
            colors.popover = rgb(0xff_ffff).into();
            colors.popover_foreground = rgb(0x00_0000).into();
            colors.secondary = rgb(0xf1_f1f1).into();
            colors.secondary_foreground = rgb(0x22_2222).into();
            colors.muted = rgb(0xf1_f1f1).into();
            colors.accent = rgb(0xf1_f1f1).into();
            colors.accent_foreground = rgb(0x22_2222).into();
            colors.danger = rgb(0xd1_4e4e).into();
            colors.title_bar = rgb(0xf1_f1f1).into();
            colors.title_bar_border = rgb(0xe7_e7e7).into();
        }
    });
}

/// `historyComposeButtonBgOver`: windowBgOver in Day, #1c2835 in Night.
pub(crate) fn compose_button_hover() -> Hsla {
    pick(0xf1_f1f1, 0x1c_2835)
}

/// `titleBg` / `titleBgActive` from `colors.palette` and `night.tdesktop-theme`.
pub(crate) fn title_bar_bg(active: bool) -> Hsla {
    if active {
        pick(0xf1_f1f1, 0x24_2f3d)
    } else {
        pick(0xf1_f1f1, 0x1f_2936)
    }
}

/// Window title button colors: (background over, icon, icon over).
pub(crate) fn title_button_colors(active: bool, close: bool) -> (Hsla, Hsla, Hsla) {
    let over_bg = if close {
        pick(0xe8_1123, 0xe9_2539)
    } else if active {
        pick(0xe5_e5e5, 0x2c_3847)
    } else {
        pick(0xe5_e5e5, 0x25_303e)
    };
    let over_fg = if close {
        rgb(0xff_ffff).into()
    } else {
        pick(0x9a_9a9a, 0xe0_e0e0)
    };
    (over_bg, pick(0xab_abab, 0x57_6673), over_fg)
}

pub(crate) fn dialog_draft_fg(selected: bool) -> Hsla {
    if selected {
        rgb(0xc6_e1f7).into()
    } else {
        pick(0xdd_4b39, 0xec_3942)
    }
}

pub(crate) fn format_views(views: i32) -> String {
    let v = views.max(0);
    if v >= 1_000_000 {
        format!("{:.1}M", v as f64 / 1_000_000.0)
    } else if v >= 1_000 {
        format!("{:.1}K", v as f64 / 1_000.0)
    } else {
        v.to_string()
    }
}

pub(crate) fn window_bg() -> Hsla {
    pick(0xff_ffff, 0x17_212b)
}

pub(crate) fn window_fg() -> Hsla {
    pick(0x00_0000, 0xf5_f5f5)
}

pub(crate) fn window_bold_foreground() -> Hsla {
    pick(0x22_2222, 0xe9_e8e8)
}

pub(crate) fn window_subtext() -> Hsla {
    pick(0x99_9999, 0x70_8499)
}

pub(crate) fn window_active() -> Hsla {
    pick(0x40_a7e3, 0x52_88c1)
}

pub(crate) fn window_active_text() -> Hsla {
    pick(0x16_8acd, 0x6a_b3f3)
}

pub(crate) fn window_hover() -> Hsla {
    pick(0xf1_f1f1, 0x20_2b36)
}

/// `emojiIconFg` (no Night override).
pub(crate) fn emoji_icon_fg() -> Hsla {
    rgb(0x99_9999).into()
}

/// `emojiSubIconFgActive: #666666 | windowBoldFg`.
pub(crate) fn emoji_icon_fg_active() -> Hsla {
    pick(0x66_6666, 0xe9_e8e8)
}

/// `emojiPanCategories: #f7f7f7 | windowBg`.
pub(crate) fn emoji_pan_categories() -> Hsla {
    pick(0xf7_f7f7, 0x17_212b)
}

/// `notifyBorder: windowShadowFgFallback`.
pub(crate) fn notify_border() -> Hsla {
    pick(0xf1_f1f1, 0x17_212b)
}

/// `smallCloseIconFg` and `smallCloseIconFgOver`.
pub(crate) fn small_close_icon_fg(over: bool) -> Hsla {
    if over {
        rgb(0xa3_a3a3).into()
    } else {
        pick(0xc7_c7c7, 0x55_616c)
    }
}

/// `lightButtonBgOver`.
pub(crate) fn light_button_bg_over() -> Hsla {
    pick(0xe3_f1fa, 0x1d_2a39)
}

pub(crate) fn border_color() -> Hsla {
    pick(0xe7_e7e7, 0x10_1921)
}

pub(crate) fn attention_button_fg() -> Hsla {
    pick(0xd1_4e4e, 0xec_3942)
}

pub(crate) fn box_text_good() -> Hsla {
    pick(0x4a_b44a, 0x62_c762)
}

pub(crate) fn box_text_error() -> Hsla {
    pick(0xd8_4d4d, 0xec_3942)
}

pub(crate) fn box_title_fg() -> Hsla {
    pick(0x40_4040, 0xeb_ebeb)
}

pub(crate) fn filter_input_inactive_bg() -> Hsla {
    pick(0xf1_f1f1, 0x24_2f3d)
}

pub(crate) fn dialog_active() -> Hsla {
    pick(0x41_9fd9, 0x2b_5278)
}

pub(crate) fn dialog_sent_icon() -> Hsla {
    pick(0x5d_c452, 0x72_bcfd)
}

pub(crate) fn dialog_online_badge() -> Hsla {
    pick(0x4d_c920, 0x4d_c920)
}

pub(crate) fn box_divider_bg() -> Hsla {
    pick(0xf1_f1f1, 0x10_1921)
}

pub(crate) fn menu_icon_fg() -> Hsla {
    pick(0x99_9999, 0x6c_7883)
}

pub(crate) fn menu_icon_color() -> Hsla {
    pick(0x22_2222, 0x8f_9da9)
}

pub(crate) fn incoming_message_background() -> Hsla {
    pick(0xff_ffff, 0x18_2533)
}

pub(crate) fn outgoing_message_background() -> Hsla {
    pick(0xef_fdde, 0x2b_5278)
}

pub(crate) fn selected_message_background(outgoing: bool) -> Hsla {
    if is_night_mode() {
        rgb(0x2e_70a5).into()
    } else if outgoing {
        rgb(0xb7_dbdb).into()
    } else {
        rgb(0xc2_dcf2).into()
    }
}

pub(crate) fn outgoing_message_shadow() -> Hsla {
    pick_rgba(0x3a_c3_46_1d, 0x00_00_00_00)
}

pub(crate) fn incoming_message_shadow() -> Hsla {
    pick_rgba(0x74_8e_a2_29, 0x00_00_00_00)
}

pub(crate) fn history_to_down_bg() -> Hsla {
    pick(0xff_ffff, 0x1d_2b3a)
}

pub(crate) fn history_to_down_fg() -> Hsla {
    pick(0x99_9999, 0xad_b4ba)
}

pub(crate) fn history_to_down_shadow() -> Hsla {
    rgba(0x00_00_00_40).into()
}

pub(crate) fn message_highlight() -> Hsla {
    pick_rgba(0x35_8c_d4_4c, 0x2e_70_a5_66)
}

pub(crate) fn outgoing_check() -> Hsla {
    pick(0x57_b84c, 0x6b_bfff)
}

pub(crate) fn msg_in_date() -> Hsla {
    pick(0xa0_acb6, 0x6d_7f8f)
}

pub(crate) fn msg_out_date() -> Hsla {
    pick(0x6d_b566, 0x7d_a8d3)
}

pub(crate) fn msg_out_service() -> Hsla {
    pick(0x45_a32d, 0x90_caff)
}

pub(crate) fn msg_out_reply_bar() -> Hsla {
    pick(0x5e_b854, 0x65_b9f4)
}

pub(crate) fn msg_in_mono() -> Hsla {
    pick(0x4e_7391, 0x5a_8cb7)
}

pub(crate) fn msg_out_mono() -> Hsla {
    pick(0x45_9866, 0xae_d1f3)
}

pub(crate) fn msg_service_bg() -> Hsla {
    pick_rgba(0x51_7c_41_7f, 0x21_30_40_d5)
}

pub(crate) fn unread_divider_colors() -> (Hsla, Hsla) {
    if is_night_mode() {
        (rgb(0x18_2433).into(), rgb(0xff_ffff).into())
    } else {
        (rgb(0xfc_fbfa).into(), rgb(0x53_8bb4).into())
    }
}

pub(crate) fn media_view_background() -> Hsla {
    rgba(0x22_22_22_eb).into()
}

pub(crate) fn media_view_foreground() -> Hsla {
    rgb(0xff_ffff).into()
}

pub(crate) fn muted_unread_badge(selected: bool) -> Hsla {
    if is_night_mode() {
        rgb(if selected { 0x7a_a3ca } else { 0x3e_546a }).into()
    } else {
        rgb(if selected { 0xc6_e1f7 } else { 0xbb_bbbb }).into()
    }
}

pub(crate) fn dialog_unread_bg(muted: bool, selected: bool) -> Hsla {
    if muted {
        muted_unread_badge(selected)
    } else if selected {
        rgb(0xff_ffff).into()
    } else {
        pick(0x40_a7e3, 0x40_82bc)
    }
}

pub(crate) fn dialog_unread_fg(selected: bool) -> Hsla {
    if selected {
        dialog_active()
    } else {
        rgb(0xff_ffff).into()
    }
}

pub(crate) fn sidebar_rail_bg() -> Hsla {
    pick(0x29_3a4c, 0x0e_1621)
}

pub(crate) fn sidebar_rail_active_bg() -> Hsla {
    pick(0x17_212b, 0x25_303e)
}

pub(crate) fn sidebar_rail_hover_bg() -> Hsla {
    pick(0x1e_2b38, 0x1e_2733)
}

pub(crate) fn sidebar_rail_text(active: bool) -> Hsla {
    if active {
        rgb(0x64_b9fa).into()
    } else {
        pick(0x88_97a6, 0x76_8c9e)
    }
}

/// `sideBarBadgeBg` / `sideBarBadgeBgMuted`; an open folder always uses the bright badge.
pub(crate) fn sidebar_badge_bg(muted: bool) -> Hsla {
    if muted {
        pick(0x83_93a3, 0x76_8c9e)
    } else {
        rgb(0x5e_b5f7).into()
    }
}

pub(crate) fn sidebar_rail_icon(active: bool) -> Hsla {
    if active {
        rgb(0x5e_b5f7).into()
    } else {
        pick(0x83_93a3, 0x76_8c9e)
    }
}

/// Telegram Desktop's peer color palette index mapping (`DecideColorIndex` + `ColorIndexToPaletteIndex`).
fn peer_palette_index(id: i64) -> usize {
    let bare = bare_telegram_peer_id(id);
    PEER_PALETTE_MAP[(bare % 7) as usize]
}

pub(crate) fn peer_palette_index_for(id: i64, custom_color: Option<i32>) -> usize {
    match custom_color {
        Some(index) if index >= 0 => PEER_PALETTE_MAP[(index as usize) % PEER_PALETTE_MAP.len()],
        _ => peer_palette_index(id),
    }
}

fn bare_telegram_peer_id(id: i64) -> u64 {
    if id > 0 {
        id as u64
    } else if id <= -1_000_000_000_000 {
        (-id - 1_000_000_000_000) as u64
    } else {
        (-id) as u64
    }
}

pub(crate) fn peer_name_color_index(id: i64, custom_color: Option<i32>) -> Hsla {
    let idx = peer_palette_index_for(id, custom_color);
    let palette = if is_night_mode() {
        &PEER_NAME_COLORS_NIGHT
    } else {
        &PEER_NAME_COLORS_DAY
    };
    rgb(palette[idx]).into()
}

pub(crate) fn peer_avatar_gradient(id: i64, is_self: bool, is_archive: bool) -> Background {
    if is_archive {
        // historyPeerArchiveUserpicBg: dialogsUnreadBgMuted.
        let color = pick(0xbb_bbbb, 0x3e_546a);
        return linear_gradient(
            180.,
            linear_color_stop(color, 0.),
            linear_color_stop(color, 1.),
        );
    }
    let (top, bottom) = if is_self {
        PEER_AVATAR_GRADIENTS[3] // historyPeerSavedMessagesBg / Bg2
    } else {
        PEER_AVATAR_GRADIENTS[peer_palette_index(id)]
    };
    linear_gradient(
        180.,
        linear_color_stop(rgb(top), 0.),
        linear_color_stop(rgb(bottom), 1.),
    )
}

/// Extracts 1–2 uppercase initials from a peer title like Telegram Desktop's `EmptyUserpic::fillString`.
pub(crate) fn peer_initials(title: &str) -> String {
    let mut initials = String::new();
    for word in title.split_whitespace().take(2) {
        if let Some(ch) = word.chars().find(|c| c.is_alphanumeric()) {
            for upper in ch.to_uppercase() {
                initials.push(upper);
            }
        }
    }
    if initials.is_empty()
        && let Some(ch) = title.chars().find(|c| !c.is_whitespace())
    {
        for upper in ch.to_uppercase() {
            initials.push(upper);
        }
    }
    if initials.is_empty() {
        "?".into()
    } else {
        initials
    }
}

pub(crate) fn dialog_date(seconds: i32) -> String {
    if seconds <= 0 {
        return String::new();
    }
    let Ok(timestamp) = Timestamp::from_second(i64::from(seconds)) else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(TimeZone::system());
    let now = jiff::ZonedDateTime::now();
    let age = now.timestamp().as_second() - timestamp.as_second();
    if local.date() == now.date() || (0..20 * 3600).contains(&age) {
        format_locale_pattern(&local, short_time_pattern())
    } else {
        let days = local.date().duration_until(now.date()).as_hours().abs() / 24;
        if days < 7 {
            local.strftime("%a").to_string()
        } else {
            format_locale_pattern(&local, short_date_pattern())
        }
    }
}

/// The user's short date and time patterns. Telegram Desktop formats dates with
/// `QLocale::ShortFormat`, which follows the Windows regional settings.
fn short_date_pattern() -> &'static str {
    static PATTERN: OnceLock<String> = OnceLock::new();
    PATTERN.get_or_init(|| system_locale_pattern(0x1f).unwrap_or_else(|| "M/d/yy".into()))
}

fn short_time_pattern() -> &'static str {
    static PATTERN: OnceLock<String> = OnceLock::new();
    PATTERN.get_or_init(|| system_locale_pattern(0x79).unwrap_or_else(|| "HH:mm".into()))
}

/// The Windows user language as an ISO 639-1 code (`LOCALE_SISO639LANGNAME`).
pub(crate) fn system_language() -> Option<String> {
    static LANG: OnceLock<Option<String>> = OnceLock::new();
    LANG.get_or_init(|| system_locale_pattern(0x59).map(|lang| lang.to_lowercase()))
        .clone()
}

/// ISO 639-1 codes of the installed keyboard layouts, like Telegram's
/// `Platform::InputLanguages()`.
#[cfg(windows)]
pub(crate) fn input_languages() -> Vec<String> {
    use windows_sys::Win32::{
        Globalization::LCIDToLocaleName, UI::Input::KeyboardAndMouse::GetKeyboardLayoutList,
    };
    let mut layouts = [std::ptr::null_mut(); 32];
    // SAFETY: the buffer holds `layouts.len()` handles.
    let count = unsafe { GetKeyboardLayoutList(layouts.len() as i32, layouts.as_mut_ptr()) };
    let mut result = Vec::new();
    for layout in layouts.iter().take(usize::try_from(count).unwrap_or(0)) {
        let lang_id = (*layout as usize & 0xffff) as u32;
        let mut buffer = [0u16; 85];
        // SAFETY: the buffer length matches the passed capacity.
        let written =
            unsafe { LCIDToLocaleName(lang_id, buffer.as_mut_ptr(), buffer.len() as i32, 0) };
        let Some(length) = usize::try_from(written).ok().and_then(|n| n.checked_sub(1)) else {
            continue;
        };
        let Ok(name) = String::from_utf16(&buffer[..length]) else {
            continue;
        };
        let lang = name.split('-').next().unwrap_or_default().to_lowercase();
        if !lang.is_empty() && !result.contains(&lang) {
            result.push(lang);
        }
    }
    result
}

#[cfg(not(windows))]
pub(crate) fn input_languages() -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
fn system_locale_pattern(kind: u32) -> Option<String> {
    use windows_sys::Win32::Globalization::GetLocaleInfoEx;
    let mut buffer = [0u16; 80];
    // SAFETY: a null locale name selects the user default locale and the buffer
    // length matches the passed capacity.
    let written = unsafe {
        GetLocaleInfoEx(
            std::ptr::null(),
            kind,
            buffer.as_mut_ptr(),
            buffer.len() as i32,
        )
    };
    let length = usize::try_from(written).ok()?.checked_sub(1)?;
    let pattern = String::from_utf16(&buffer[..length]).ok()?;
    (!pattern.is_empty()).then_some(pattern)
}

#[cfg(not(windows))]
fn system_locale_pattern(_kind: u32) -> Option<String> {
    None
}

/// Expands a Windows/Qt style date or time pattern (`d`, `dd`, `ddd`, `dddd`,
/// `M`..`MMMM`, `yy`, `yyyy`, `H`, `HH`, `h`, `hh`, `m`, `mm`, `s`, `ss`, `t`,
/// `tt`, and quoted literals).
fn format_locale_pattern(time: &jiff::ZonedDateTime, pattern: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let mut run = 1;
        while i + run < chars.len() && chars[i + run] == c {
            run += 1;
        }
        let spec = match (c, run) {
            ('d', 1) => Some("%-d"),
            ('d', 2) => Some("%d"),
            ('d', 3) => Some("%a"),
            ('d', _) => Some("%A"),
            ('M', 1) => Some("%-m"),
            ('M', 2) => Some("%m"),
            ('M', 3) => Some("%b"),
            ('M', _) => Some("%B"),
            ('y', 1 | 2) => Some("%y"),
            ('y', _) => Some("%Y"),
            ('H', 1) => Some("%-H"),
            ('H', _) => Some("%H"),
            ('h', 1) => Some("%-I"),
            ('h', _) => Some("%I"),
            ('m', 1) => Some("%-M"),
            ('m', _) => Some("%M"),
            ('s', 1) => Some("%-S"),
            ('s', _) => Some("%S"),
            ('t', _) => Some("%p"),
            _ => None,
        };
        match spec {
            Some(spec) => out.push_str(&time.strftime(spec).to_string()),
            None => out.extend(std::iter::repeat_n(c, run)),
        }
        i += run;
    }
    out
}

/// `Ui::FormatDateTime`: "today at {time}", "yesterday at {time}", or
/// "{date} at {time}" with the short locale formats.
pub(crate) fn media_date_time(seconds: i32) -> String {
    let Ok(timestamp) = Timestamp::from_second(i64::from(seconds)) else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(TimeZone::system());
    let time = format_locale_pattern(&local, short_time_pattern());
    let today = jiff::ZonedDateTime::now().date();
    if local.date() == today {
        format!("today at {time}")
    } else if today
        .yesterday()
        .is_ok_and(|yesterday| local.date() == yesterday)
    {
        format!("yesterday at {time}")
    } else {
        format!(
            "{} at {time}",
            format_locale_pattern(&local, short_date_pattern())
        )
    }
}

pub(crate) fn message_time(seconds: i32) -> String {
    let Ok(timestamp) = Timestamp::from_second(i64::from(seconds)) else {
        return String::new();
    };
    format_locale_pattern(
        &timestamp.to_zoned_datetime(TimeZone::system()),
        short_time_pattern(),
    )
}

pub(crate) fn message_day_divider(seconds: i32) -> String {
    let Ok(timestamp) = Timestamp::from_second(i64::from(seconds)) else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(TimeZone::system());
    let today = jiff::ZonedDateTime::now().date();
    let date = local.date();
    if date == today {
        "Today".into()
    } else if today.yesterday().is_ok_and(|yesterday| date == yesterday) {
        "Yesterday".into()
    } else if date.year() == today.year() {
        local.strftime("%B %-d").to_string()
    } else {
        local.strftime("%B %-d, %Y").to_string()
    }
}

pub(crate) fn format_member_count(count: i32, is_broadcast: bool) -> String {
    let count = count.max(0);
    if is_broadcast {
        if count == 1 {
            "1 subscriber".into()
        } else {
            format!("{count} subscribers")
        }
    } else if count == 1 {
        "1 member".into()
    } else {
        format!("{count} members")
    }
}

pub(crate) fn format_last_seen(was_online: i32, now_unix: i64) -> String {
    let diff = (now_unix - i64::from(was_online)).max(0);
    if diff < 60 {
        return "last seen just now".into();
    }
    if diff < 3600 {
        let mins = diff / 60;
        return if mins == 1 {
            "last seen 1 minute ago".into()
        } else {
            format!("last seen {mins} minutes ago")
        };
    }
    if diff < 12 * 3600 {
        let hours = diff / 3600;
        return if hours == 1 {
            "last seen 1 hour ago".into()
        } else {
            format!("last seen {hours} hours ago")
        };
    }
    let Ok(ts) = Timestamp::from_second(i64::from(was_online)) else {
        return "last seen a long time ago".into();
    };
    let Ok(now_ts) = Timestamp::from_second(now_unix) else {
        return "last seen a long time ago".into();
    };
    let tz = TimeZone::system();
    let local = ts.to_zoned_datetime(tz.clone());
    let now_local = now_ts.to_zoned_datetime(tz);
    let date = local.date();
    let today = now_local.date();
    let day = if date == today {
        "today"
    } else if today.yesterday().is_ok_and(|yesterday| date == yesterday) {
        "yesterday"
    } else {
        let date = format_locale_pattern(&local, short_date_pattern());
        return format!("last seen {date}");
    };
    let time = format_locale_pattern(&local, short_time_pattern());
    format!("last seen {day} at {time}")
}

fn render_patterned_wallpaper(
    colors: [[f32; 3]; 4],
    pattern_tint: [f32; 3],
    pattern_alpha: f32,
) -> Vec<u8> {
    const POSITIONS: [(f32, f32); 8] = [
        (0.80, 0.10),
        (0.60, 0.20),
        (0.35, 0.25),
        (0.25, 0.60),
        (0.20, 0.90),
        (0.40, 0.80),
        (0.65, 0.75),
        (0.75, 0.40),
    ];
    const SMALL_W: u32 = 64;
    const SMALL_H: u32 = 64;
    const OUT_W: u32 = 1440;
    const OUT_H: u32 = 1440;

    let mut base = ImageBuffer::<Rgba<u8>, Vec<u8>>::new(SMALL_W, SMALL_H);
    for y in 0..SMALL_H {
        let direct_y = y as f32 / SMALL_H as f32;
        let dy_c = direct_y - 0.5;
        for x in 0..SMALL_W {
            let direct_x = x as f32 / SMALL_W as f32;
            let dx_c = direct_x - 0.5;
            let dist_c = (dx_c * dx_c + dy_c * dy_c).sqrt();
            let swirl = 0.35 * dist_c;
            let theta = swirl * swirl * 0.8 * 8.0;
            let (sin_t, cos_t) = theta.sin_cos();
            let px = (0.5 + dx_c * cos_t - dy_c * sin_t).clamp(0.0, 1.0);
            let py = (0.5 + dx_c * sin_t + dy_c * cos_t).clamp(0.0, 1.0);

            let mut weight_sum = 0.0f32;
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            for (i, color) in colors.iter().enumerate() {
                let (cx, cy) = POSITIONS[(i * 2) % 8];
                let cy = 1.0 - cy;
                let dx = px - cx;
                let dy = py - cy;
                let d = (0.9 - (dx * dx + dy * dy).sqrt()).max(0.0);
                let d2 = d * d;
                let d4 = d2 * d2;
                weight_sum += d4;
                r += d4 * color[0];
                g += d4 * color[1];
                b += d4 * color[2];
            }
            let red = (r / weight_sum).clamp(0.0, 255.0) as u8;
            let green = (g / weight_sum).clamp(0.0, 255.0) as u8;
            let blue = (b / weight_sum).clamp(0.0, 255.0) as u8;
            base.put_pixel(x, y, Rgba([red, green, blue, 255]));
        }
    }

    let mut scaled = image::imageops::resize(&base, OUT_W, OUT_H, FilterType::CatmullRom);
    if let Ok(pattern_img) =
        image::load_from_memory_with_format(DEFAULT_PATTERN_MASK_PNG, image::ImageFormat::Png)
    {
        let tile = pattern_img.into_luma8();
        let (tw, th) = tile.dimensions();
        if tw > 0 && th > 0 {
            for y in 0..OUT_H {
                let ty = y % th;
                for x in 0..OUT_W {
                    let tx = x % tw;
                    let mask = f32::from(tile.get_pixel(tx, ty).0[0]) / 255.0;
                    if mask <= 0.0 {
                        continue;
                    }
                    let strength = mask * pattern_alpha;
                    let pixel = scaled.get_pixel_mut(x, y);
                    for ch in 0..3 {
                        pixel.0[ch] = ((f32::from(pixel.0[ch]) * (1.0 - strength))
                            + pattern_tint[ch] * strength)
                            .clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
    }

    let mut png = Vec::new();
    let _ = image::DynamicImage::ImageRgba8(scaled)
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png);
    png
}

/// Official Telegram Desktop Day theme 4-color gradient wallpaper (`WallPaper::ConstructDefault`)
/// composited with Telegram Desktop's official doodle pattern mask.
pub(crate) fn default_wallpaper_png() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| {
        render_patterned_wallpaper(
            [
                [219.0, 221.0, 187.0], // #dbddbb
                [107.0, 165.0, 135.0], // #6ba587
                [213.0, 216.0, 141.0], // #d5d88d
                [136.0, 184.0, 132.0], // #88b884
            ],
            [48.0, 82.0, 46.0],
            0.14,
        )
    })
}

/// Official Telegram Desktop Night theme deep-slate patterned wallpaper.
pub(crate) fn night_wallpaper_png() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| {
        render_patterned_wallpaper(
            [
                [14.0, 22.0, 33.0], // #0e1621
                [16.0, 25.0, 37.0], // #101925
                [14.0, 22.0, 33.0], // #0e1621
                [18.0, 28.0, 41.0], // #121c29
            ],
            [36.0, 52.0, 68.0],
            0.12,
        )
    })
}

pub(crate) fn load_custom_asset(path: &str) -> Option<Cow<'static, [u8]>> {
    match path {
        "icons/dino.svg" => Some(Cow::Borrowed(include_bytes!("../assets/icons/dino.svg"))),
        WALLPAPER_DAY_ASSET_PATH => Some(Cow::Borrowed(default_wallpaper_png())),
        WALLPAPER_NIGHT_ASSET_PATH => Some(Cow::Borrowed(night_wallpaper_png())),
        _ => crate::icons::load_icon_asset(path),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        UI_LINE_HEIGHT_RATIO, cached_brand_avatar, default_wallpaper_png, ease_out_circ,
        ease_out_cubic, format_last_seen, format_locale_pattern, format_member_count, format_views,
        line_height_for, night_wallpaper_png, peer_initials, peer_palette_index,
        peer_palette_index_for,
    };

    #[test]
    fn windows_locale_patterns_expand_like_qlocale_short_formats() {
        let time: jiff::ZonedDateTime = "2026-12-06T15:09:04[UTC]".parse().unwrap();
        assert_eq!(format_locale_pattern(&time, "M/d/yy"), "12/6/26");
        assert_eq!(format_locale_pattern(&time, "dd.MM.yyyy"), "06.12.2026");
        assert_eq!(format_locale_pattern(&time, "HH:mm"), "15:09");
        assert_eq!(format_locale_pattern(&time, "h:mm tt"), "3:09 PM");
        assert_eq!(format_locale_pattern(&time, "d 'de' MMMM"), "6 de December");
    }

    #[test]
    fn open_sans_line_heights_match_telegram_font_heights() {
        assert!((UI_LINE_HEIGHT_RATIO - 1.3618).abs() < 0.001);
        assert_eq!(line_height_for(13.), 18.);
        assert_eq!(line_height_for(11.), 15.);
        assert_eq!(line_height_for(12.), 16.);
    }

    #[test]
    fn animation_easings_are_bounded_and_monotonic() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!(ease_out_cubic(0.5) > 0.5);
        assert!(ease_out_cubic(0.2) < ease_out_cubic(0.8));
        assert_eq!(ease_out_circ(0.0), 0.0);
        assert_eq!(ease_out_circ(1.0), 1.0);
        assert!(ease_out_circ(0.5) > 0.5);
        assert!(ease_out_circ(0.2) < ease_out_circ(0.8));
    }

    #[test]
    fn extracts_telegram_style_initials() {
        assert_eq!(peer_initials("Telegram Desktop"), "TD");
        assert_eq!(peer_initials("Alice"), "A");
        assert_eq!(peer_initials("   "), "?");
    }

    #[test]
    fn maps_peer_ids_through_telegram_palette_order() {
        assert_eq!(peer_palette_index(7), 0);
        assert_eq!(peer_palette_index(8), 7);
        assert_eq!(peer_palette_index(9), 4);
    }

    #[test]
    fn generates_valid_day_and_night_wallpaper_pngs() {
        for png in [default_wallpaper_png(), night_wallpaper_png()] {
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            let decoded = image::load_from_memory_with_format(png, image::ImageFormat::Png)
                .expect("wallpaper should decode as PNG");
            assert_eq!(decoded.width(), 1440);
            assert_eq!(decoded.height(), 1440);
        }
        let brand_96 = cached_brand_avatar(96).expect("brand avatar 96x96");
        assert_eq!(brand_96.size(0).width.0, 96);
        assert_eq!(brand_96.size(0).height.0, 96);
        assert_eq!(brand_96.as_bytes(0).unwrap()[3], 0);
    }

    #[test]
    fn custom_color_index_maps_through_telegram_palette() {
        assert_eq!(peer_palette_index_for(7, Some(0)), 0);
        assert_eq!(peer_palette_index_for(7, Some(1)), 7);
        assert_eq!(peer_palette_index_for(7, Some(2)), 4);
        assert_eq!(peer_palette_index_for(7, None), peer_palette_index(7));
    }

    #[test]
    fn last_seen_uses_local_short_formats_from_twelve_hours() {
        let seen = jiff::civil::date(2026, 1, 15)
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .unwrap();
        let then = seen.timestamp().as_second();
        let status = |age: i64| format_last_seen(i32::try_from(then).unwrap(), then + age);
        let time = format_locale_pattern(&seen, super::short_time_pattern());
        let date = format_locale_pattern(&seen, super::short_date_pattern());

        assert_eq!(status(4 * 3600), "last seen 4 hours ago");
        assert_eq!(status(12 * 3600 - 1), "last seen 11 hours ago");
        assert_eq!(status(12 * 3600), format!("last seen today at {time}"));
        assert_eq!(status(36 * 3600), format!("last seen yesterday at {time}"));
        assert_eq!(status(60 * 3600), format!("last seen {date}"));
    }

    #[test]
    fn formats_member_counts_and_relative_last_seen() {
        assert_eq!(format_member_count(1, true), "1 subscriber");
        assert_eq!(format_member_count(42, true), "42 subscribers");
        assert_eq!(format_member_count(1, false), "1 member");
        assert_eq!(format_member_count(12, false), "12 members");
        assert_eq!(format_last_seen(1_000, 1_030), "last seen just now");
        assert_eq!(format_last_seen(1_000, 1_300), "last seen 5 minutes ago");
        assert_eq!(format_last_seen(1_000, 8_200), "last seen 2 hours ago");
        assert_eq!(format_views(842), "842");
        assert_eq!(format_views(17_700), "17.7K");
        assert_eq!(format_views(1_250_000), "1.2M");
    }
}
