use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, OnceLock},
};

use gpui_kit::{
    AnyElement, Bounds, Corners, Hsla, IntoElement as _, RenderImage, SharedString, Styled as _,
    canvas, point, px, size, svg,
};
use image::{ImageBuffer, Rgba, imageops::FilterType};

const ICON_IMAGE_CACHE_LIMIT: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum TgIcon {
    Send,
    Save,
    Attach,
    Emoji,
    EmojiRecent,
    EmojiPeople,
    EmojiNature,
    EmojiFood,
    EmojiActivity,
    EmojiTravel,
    EmojiObjects,
    EmojiSymbols,
    Menu,
    Search,
    InfoPanel,
    More,
    Back,
    Close,
    SmallClose,
    DialogSent,
    DialogReceived,
    DialogPinned,
    DialogChat,
    DialogChannel,
    BotCommand,
    BotKeyboard,
    BotKeyboardHide,
    InlineCopy,
    InlineUrl,
    CallAnswer,
    CallVideo,
    CallArrowIn,
    CallArrowOut,
    DialogBot,
    DialogVerifiedStar,
    DialogVerifiedCheck,
    DialogPremium,
    ProfileVerifiedStar,
    ProfileVerifiedCheck,
    ProfilePremium,
    PlayerPlayBig,
    PlayerPauseBig,
    PlayerSettings,
    PlayerVolumeOff,
    PlayerVolumeSmall,
    PlayerVolumeOn,
    PlayerFullscreen,
    PlayerMinimize,
    DialogCalendar,
    DialogSearchFrom,
    HistorySent,
    HistoryReceived,
    HistoryPin,
    HistoryViews,
    HistoryDown,
    HistoryUp,
    HistoryFileDoc,
    HistoryFileDownload,
    HistoryFilePlay,
    PinnedShowAll,
    BubbleTailLeft,
    BubbleTailRight,
    ArchiveUserpic,
    MenuProfile,
    MenuContacts,
    MenuChannel,
    MenuLogout,
    MenuSavedMessages,
    MenuArchive,
    MenuSettings,
    MenuNightMode,
    MenuChatBubble,
    MenuNotifications,
    MenuMute,
    MenuLock,
    MenuFolders,
    MenuStorage,
    MenuPowerUsage,
    MenuDevices,
    MenuPhone,
    MenuInfo,
    MenuUsername,
    MenuLink,
    MenuEdit,
    MenuPhotoSet,
    MenuBlock,
    MenuGroups,
    MediaNext,
    MediaPrev,
    MediaDownload,
    MediaRotate,
    ViewerMinimize,
    ViewerMaximize,
    ViewerRestore,
    ViewerClose,
    TitleMinimize,
    TitleMaximize,
    TitleRestore,
    TitleClose,
    FolderAll,
    FolderCustom,
    FolderPrivate,
    FolderGroup,
    FolderChannels,
    FolderBots,
    FolderUnread,
    FolderUnmuted,
    FolderCat,
    FolderFavorite,
    FolderLove,
    FolderWork,
    FolderStudy,
    FolderGame,
    FolderCrown,
    FolderEdit,
}

enum IconData {
    PngMask(&'static [u8]),
    Svg(&'static [u8]),
}

struct IconSpec {
    slug: &'static str,
    logical_size: (f32, f32),
    data: IconData,
}

macro_rules! png_mask {
    ($slug:literal, $w:expr, $h:expr, $file:literal) => {
        IconSpec {
            slug: $slug,
            logical_size: ($w, $h),
            data: IconData::PngMask(include_bytes!(concat!("../assets/icons/", $file))),
        }
    };
}

macro_rules! svg_icon {
    ($slug:literal, $w:expr, $h:expr, $file:literal) => {
        IconSpec {
            slug: $slug,
            logical_size: ($w, $h),
            data: IconData::Svg(include_bytes!(concat!("../assets/icons/", $file))),
        }
    };
}

impl TgIcon {
    #[cfg(test)]
    pub(crate) const ALL: &'static [Self] = &[
        Self::Send,
        Self::Save,
        Self::Attach,
        Self::Emoji,
        Self::EmojiRecent,
        Self::EmojiPeople,
        Self::EmojiNature,
        Self::EmojiFood,
        Self::EmojiActivity,
        Self::EmojiTravel,
        Self::EmojiObjects,
        Self::EmojiSymbols,
        Self::Menu,
        Self::Search,
        Self::InfoPanel,
        Self::More,
        Self::Back,
        Self::Close,
        Self::SmallClose,
        Self::DialogSent,
        Self::DialogReceived,
        Self::DialogPinned,
        Self::DialogChat,
        Self::DialogChannel,
        Self::BotCommand,
        Self::BotKeyboard,
        Self::BotKeyboardHide,
        Self::InlineCopy,
        Self::InlineUrl,
        Self::CallAnswer,
        Self::CallVideo,
        Self::CallArrowIn,
        Self::CallArrowOut,
        Self::DialogBot,
        Self::DialogVerifiedStar,
        Self::DialogVerifiedCheck,
        Self::DialogPremium,
        Self::ProfileVerifiedStar,
        Self::ProfileVerifiedCheck,
        Self::ProfilePremium,
        Self::PlayerPlayBig,
        Self::PlayerPauseBig,
        Self::PlayerSettings,
        Self::PlayerVolumeOff,
        Self::PlayerVolumeSmall,
        Self::PlayerVolumeOn,
        Self::PlayerFullscreen,
        Self::PlayerMinimize,
        Self::DialogCalendar,
        Self::DialogSearchFrom,
        Self::HistorySent,
        Self::HistoryReceived,
        Self::HistoryPin,
        Self::HistoryViews,
        Self::HistoryDown,
        Self::HistoryUp,
        Self::HistoryFileDoc,
        Self::HistoryFileDownload,
        Self::HistoryFilePlay,
        Self::PinnedShowAll,
        Self::BubbleTailLeft,
        Self::BubbleTailRight,
        Self::ArchiveUserpic,
        Self::MenuProfile,
        Self::MenuContacts,
        Self::MenuChannel,
        Self::MenuLogout,
        Self::MenuSavedMessages,
        Self::MenuArchive,
        Self::MenuSettings,
        Self::MenuNightMode,
        Self::MenuChatBubble,
        Self::MenuNotifications,
        Self::MenuMute,
        Self::MenuLock,
        Self::MenuFolders,
        Self::MenuStorage,
        Self::MenuPowerUsage,
        Self::MenuDevices,
        Self::MenuPhone,
        Self::MenuInfo,
        Self::MenuUsername,
        Self::MenuLink,
        Self::MenuEdit,
        Self::MenuPhotoSet,
        Self::MenuBlock,
        Self::MenuGroups,
        Self::MediaNext,
        Self::MediaPrev,
        Self::MediaDownload,
        Self::MediaRotate,
        Self::ViewerMinimize,
        Self::ViewerMaximize,
        Self::ViewerRestore,
        Self::ViewerClose,
        Self::TitleMinimize,
        Self::TitleMaximize,
        Self::TitleRestore,
        Self::TitleClose,
        Self::FolderAll,
        Self::FolderCustom,
        Self::FolderPrivate,
        Self::FolderGroup,
        Self::FolderChannels,
        Self::FolderBots,
        Self::FolderUnread,
        Self::FolderUnmuted,
        Self::FolderCat,
        Self::FolderFavorite,
        Self::FolderLove,
        Self::FolderWork,
        Self::FolderStudy,
        Self::FolderGame,
        Self::FolderCrown,
        Self::FolderEdit,
    ];

    fn spec(self) -> IconSpec {
        match self {
            Self::Send => png_mask!("send", 24., 24., "send.png"),
            Self::Save => png_mask!("save", 40., 40., "save.png"),
            Self::Attach => png_mask!("attach", 40., 40., "attach.png"),
            Self::Emoji => png_mask!("emoji", 24., 24., "emoji.png"),
            Self::EmojiRecent => png_mask!("emoji_recent", 24., 24., "emoji_recent.png"),
            Self::EmojiPeople => png_mask!("emoji_people", 24., 24., "emoji_people.png"),
            Self::EmojiNature => png_mask!("emoji_nature", 24., 24., "emoji_nature.png"),
            Self::EmojiFood => png_mask!("emoji_food", 24., 24., "emoji_food.png"),
            Self::EmojiActivity => png_mask!("emoji_activity", 24., 24., "emoji_activity.png"),
            Self::EmojiTravel => png_mask!("emoji_travel", 24., 24., "emoji_travel.png"),
            Self::EmojiObjects => png_mask!("emoji_objects", 24., 24., "emoji_objects.png"),
            Self::EmojiSymbols => png_mask!("emoji_symbols", 24., 24., "emoji_symbols.png"),
            Self::Menu => png_mask!("menu", 32., 32., "menu.png"),
            Self::Search => png_mask!("search", 32., 32., "search.png"),
            Self::InfoPanel => png_mask!("info_panel", 32., 32., "info_panel.png"),
            Self::More => png_mask!("more", 8., 20., "more.png"),
            Self::Back => png_mask!("back", 32., 32., "back.png"),
            Self::Close => png_mask!("close", 32., 32., "close.png"),
            Self::SmallClose => png_mask!("small_close", 10., 10., "small_close.png"),
            Self::DialogSent => png_mask!("dialog_sent", 12., 10., "dialog_sent.png"),
            Self::DialogReceived => png_mask!("dialog_received", 17., 10., "dialog_received.png"),
            Self::DialogPinned => png_mask!("dialog_pinned", 20., 20., "dialog_pinned.png"),
            Self::DialogChat => png_mask!("dialog_chat", 16., 10., "dialog_chat.png"),
            Self::DialogChannel => png_mask!("dialog_channel", 12., 11., "dialog_channel.png"),
            Self::BotCommand => png_mask!("input_bot_command", 40., 40., "input_bot_command.png"),
            Self::BotKeyboard => {
                png_mask!("input_bot_keyboard", 40., 40., "input_bot_keyboard.png")
            }
            Self::BotKeyboardHide => png_mask!(
                "input_bot_keyboard_hide",
                40.,
                40.,
                "input_bot_keyboard_hide.png"
            ),
            Self::InlineCopy => png_mask!("inline_button_copy", 10., 10., "inline_button_copy.png"),
            Self::InlineUrl => png_mask!("inline_button_url", 10., 10., "inline_button_url.png"),
            Self::CallAnswer => png_mask!("call_answer", 36., 36., "call_answer.png"),
            Self::CallVideo => png_mask!("call_camera_active", 36., 36., "call_camera_active.png"),
            Self::CallArrowIn => png_mask!("call_arrow_in", 16., 16., "call_arrow_in.png"),
            Self::CallArrowOut => png_mask!("call_arrow_out", 16., 16., "call_arrow_out.png"),
            Self::DialogBot => png_mask!("dialog_bot", 16., 11., "dialog_bot.png"),
            Self::DialogVerifiedStar => {
                png_mask!("dialog_verified_star", 18., 16., "dialog_verified_star.png")
            }
            Self::DialogVerifiedCheck => png_mask!(
                "dialog_verified_check",
                18.,
                16.,
                "dialog_verified_check.png"
            ),
            Self::DialogPremium => png_mask!("dialog_premium", 18., 16., "dialog_premium.png"),
            Self::ProfileVerifiedStar => {
                png_mask!(
                    "profile_verified_star",
                    18.,
                    18.,
                    "profile_verified_star.png"
                )
            }
            Self::ProfileVerifiedCheck => png_mask!(
                "profile_verified_check",
                18.,
                18.,
                "profile_verified_check.png"
            ),
            Self::ProfilePremium => png_mask!("profile_premium", 18., 18., "profile_premium.png"),
            Self::PlayerPlayBig => png_mask!("player_play_big", 24., 24., "player_play_big.png"),
            Self::PlayerSettings => png_mask!("player_settings", 24., 24., "player_settings.png"),
            Self::PlayerPauseBig => png_mask!("player_pause_big", 24., 24., "player_pause_big.png"),
            Self::PlayerVolumeOff => {
                png_mask!("player_volume_off", 24., 24., "player_volume_off.png")
            }
            Self::PlayerVolumeSmall => {
                png_mask!("player_volume_small", 24., 24., "player_volume_small.png")
            }
            Self::PlayerVolumeOn => png_mask!("player_volume_on", 24., 24., "player_volume_on.png"),
            Self::PlayerFullscreen => {
                png_mask!("player_fullscreen", 24., 24., "player_fullscreen.png")
            }
            Self::PlayerMinimize => png_mask!("player_minimize", 24., 24., "player_minimize.png"),
            Self::DialogCalendar => png_mask!("dialog_calendar", 23., 22., "dialog_calendar.png"),
            Self::DialogSearchFrom => {
                png_mask!("dialog_search_from", 23., 22., "dialog_search_from.png")
            }
            Self::HistorySent => png_mask!("history_sent", 13., 11., "history_sent.png"),
            Self::HistoryReceived => {
                png_mask!("history_received", 18., 11., "history_received.png")
            }
            Self::HistoryPin => png_mask!("history_pin", 18., 18., "history_pin.png"),
            Self::HistoryViews => png_mask!("history_views", 16., 11., "history_views.png"),
            Self::HistoryDown => png_mask!("history_down", 52., 52., "history_down.png"),
            Self::HistoryUp => png_mask!("history_up", 52., 52., "history_up.png"),
            Self::HistoryFileDoc => {
                png_mask!("history_file_doc", 32., 32., "history_file_doc.png")
            }
            Self::HistoryFileDownload => png_mask!(
                "history_file_download",
                32.,
                32.,
                "history_file_download.png"
            ),
            Self::HistoryFilePlay => {
                png_mask!("history_file_play", 32., 32., "history_file_play.png")
            }
            Self::PinnedShowAll => png_mask!("pinned_show_all", 32., 32., "pinned_show_all.png"),
            Self::BubbleTailLeft => png_mask!("bubble_tail_left", 6., 10., "bubble_tail_left.png"),
            Self::BubbleTailRight => {
                png_mask!("bubble_tail_right", 6., 10., "bubble_tail_right.png")
            }
            Self::ArchiveUserpic => png_mask!("archive_userpic", 24., 24., "archive_userpic.png"),
            Self::MenuProfile => png_mask!("menu_profile", 24., 24., "menu_profile.png"),
            Self::MenuContacts => png_mask!("menu_contacts", 24., 24., "menu_contacts.png"),
            Self::MenuChannel => png_mask!("menu_channel", 24., 24., "menu_channel.png"),
            Self::MenuLogout => png_mask!("menu_logout", 24., 24., "menu_logout.png"),
            Self::MenuSavedMessages => {
                png_mask!("menu_saved_messages", 24., 24., "menu_saved_messages.png")
            }
            Self::MenuArchive => png_mask!("menu_archive", 24., 24., "menu_archive.png"),
            Self::MenuSettings => png_mask!("menu_settings", 24., 24., "menu_settings.png"),
            Self::MenuNightMode => png_mask!("menu_night_mode", 24., 24., "menu_night_mode.png"),
            Self::MenuChatBubble => {
                png_mask!("menu_chat_bubble", 24., 24., "menu_chat_bubble.png")
            }
            Self::MenuNotifications => {
                png_mask!("menu_notifications", 24., 24., "menu_notifications.png")
            }
            Self::MenuMute => png_mask!("menu_mute", 24., 24., "menu_mute.png"),
            Self::MenuLock => png_mask!("menu_lock", 24., 24., "menu_lock.png"),
            Self::MenuFolders => png_mask!("menu_folders", 24., 24., "menu_folders.png"),
            Self::MenuStorage => png_mask!("menu_storage", 24., 24., "menu_storage.png"),
            Self::MenuPowerUsage => png_mask!("menu_power_usage", 24., 24., "menu_power_usage.png"),
            Self::MenuDevices => png_mask!("menu_devices", 24., 24., "menu_devices.png"),
            Self::MenuPhone => png_mask!("menu_phone", 24., 24., "menu_phone.png"),
            Self::MenuInfo => png_mask!("menu_info", 24., 24., "menu_info.png"),
            Self::MenuUsername => png_mask!("menu_username", 24., 24., "menu_username.png"),
            Self::MenuLink => png_mask!("menu_link", 24., 24., "menu_link.png"),
            Self::MenuEdit => png_mask!("menu_edit", 24., 24., "menu_edit.png"),
            Self::MenuPhotoSet => png_mask!("menu_photo_set", 24., 24., "menu_photo_set.png"),
            Self::MenuBlock => png_mask!("menu_block", 24., 24., "menu_block.png"),
            Self::MenuGroups => png_mask!("menu_groups", 24., 24., "menu_groups.png"),
            Self::MediaNext => png_mask!("media_next", 24., 24., "media_next.png"),
            Self::MediaPrev => png_mask!("media_prev", 24., 24., "media_prev.png"),
            Self::MediaDownload => png_mask!("media_download", 24., 24., "media_download.png"),
            Self::MediaRotate => png_mask!("media_rotate", 24., 24., "media_rotate.png"),
            Self::ViewerMinimize => png_mask!("viewer_minimize", 44., 32., "viewer_minimize.png"),
            Self::ViewerMaximize => png_mask!("viewer_maximize", 44., 32., "viewer_maximize.png"),
            Self::ViewerRestore => png_mask!("viewer_restore", 44., 32., "viewer_restore.png"),
            Self::ViewerClose => png_mask!("viewer_close", 44., 32., "viewer_close.png"),
            // lib_ui windowTitleButtonSize: 36x24 including the button padding.
            Self::TitleMinimize => png_mask!("title_minimize", 36., 24., "title_minimize.png"),
            Self::TitleMaximize => png_mask!("title_maximize", 36., 24., "title_maximize.png"),
            Self::TitleRestore => png_mask!("title_restore", 36., 24., "title_restore.png"),
            Self::TitleClose => png_mask!("title_close", 36., 24., "title_close.png"),
            Self::FolderAll => svg_icon!("folder_all", 36., 36., "folder_all.svg"),
            Self::FolderCustom => svg_icon!("folder_custom", 36., 36., "folder_custom.svg"),
            Self::FolderPrivate => svg_icon!("folder_private", 36., 36., "folder_private.svg"),
            Self::FolderGroup => svg_icon!("folder_group", 36., 36., "folder_group.svg"),
            Self::FolderChannels => svg_icon!("folder_channels", 36., 36., "folder_channels.svg"),
            Self::FolderBots => svg_icon!("folder_bots", 36., 36., "folder_bots.svg"),
            Self::FolderUnread => svg_icon!("folder_unread", 36., 36., "folder_unread.svg"),
            Self::FolderUnmuted => svg_icon!("folder_unmuted", 36., 36., "folder_unmuted.svg"),
            Self::FolderCat => svg_icon!("folder_cat", 36., 36., "folder_cat.svg"),
            Self::FolderFavorite => svg_icon!("folder_favorite", 36., 36., "folder_favorite.svg"),
            Self::FolderLove => svg_icon!("folder_love", 36., 36., "folder_love.svg"),
            Self::FolderWork => svg_icon!("folder_work", 36., 36., "folder_work.svg"),
            Self::FolderStudy => svg_icon!("folder_study", 36., 36., "folder_study.svg"),
            Self::FolderGame => svg_icon!("folder_game", 36., 36., "folder_game.svg"),
            Self::FolderCrown => svg_icon!("folder_crown", 36., 36., "folder_crown.svg"),
            Self::FolderEdit => svg_icon!("folder_edit", 36., 36., "folder_edit.svg"),
        }
    }

    fn from_svg_slug(slug: &str) -> Option<Self> {
        match slug {
            "folder_all" => Some(Self::FolderAll),
            "folder_custom" => Some(Self::FolderCustom),
            "folder_private" => Some(Self::FolderPrivate),
            "folder_group" => Some(Self::FolderGroup),
            "folder_channels" => Some(Self::FolderChannels),
            "folder_bots" => Some(Self::FolderBots),
            "folder_unread" => Some(Self::FolderUnread),
            "folder_unmuted" => Some(Self::FolderUnmuted),
            "folder_cat" => Some(Self::FolderCat),
            "folder_favorite" => Some(Self::FolderFavorite),
            "folder_love" => Some(Self::FolderLove),
            "folder_work" => Some(Self::FolderWork),
            "folder_study" => Some(Self::FolderStudy),
            "folder_game" => Some(Self::FolderGame),
            "folder_crown" => Some(Self::FolderCrown),
            "folder_edit" => Some(Self::FolderEdit),
            _ => None,
        }
    }

    pub(crate) fn logical_size(self) -> (f32, f32) {
        self.spec().logical_size
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CacheKey {
    icon: TgIcon,
    rgba: u32,
    phys_w: u32,
    phys_h: u32,
}

#[derive(Default)]
struct IconImageCache {
    entries: HashMap<CacheKey, Arc<RenderImage>>,
    order: VecDeque<CacheKey>,
}

fn icon_cache() -> &'static Mutex<IconImageCache> {
    static CACHE: OnceLock<Mutex<IconImageCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(IconImageCache::default()))
}

fn hsla_to_rgba_u8(color: Hsla) -> [u8; 4] {
    let rgba = color.to_rgb();
    [
        (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (rgba.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn build_tinted_render_image(
    mask_bytes: &[u8],
    [r, g, b, a]: [u8; 4],
    phys_w: u32,
    phys_h: u32,
) -> Option<Arc<RenderImage>> {
    let decoded = image::load_from_memory_with_format(mask_bytes, image::ImageFormat::Png).ok()?;
    let gray = decoded.into_luma8();
    let resized = if gray.width() == phys_w && gray.height() == phys_h {
        gray
    } else {
        // High-order Lanczos3 resampling of the @3x grayscale alpha mask to the exact
        // physical pixel dimensions avoids GPU bilinear 3:1 downscale aliasing on Windows.
        image::imageops::resize(&gray, phys_w, phys_h, FilterType::Lanczos3)
    };
    let mut bgra = ImageBuffer::<Rgba<u8>, Vec<u8>>::new(phys_w, phys_h);
    let alpha_scale = u16::from(a);
    for (pixel, mask) in bgra.pixels_mut().zip(resized.pixels()) {
        let coverage = (u16::from(mask.0[0]) * alpha_scale + 127) / 255;
        // GPUI RenderImage expects BGRA byte order.
        pixel.0 = [b, g, r, coverage as u8];
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(bgra)])))
}

fn cached_icon_image(
    icon: TgIcon,
    rgba: [u8; 4],
    phys_w: u32,
    phys_h: u32,
) -> Option<Arc<RenderImage>> {
    let key = CacheKey {
        icon,
        rgba: u32::from_be_bytes(rgba),
        phys_w,
        phys_h,
    };
    if let Ok(cache) = icon_cache().lock()
        && let Some(image) = cache.entries.get(&key)
    {
        return Some(Arc::clone(image));
    }
    let IconData::PngMask(mask_bytes) = icon.spec().data else {
        return None;
    };
    let built = build_tinted_render_image(mask_bytes, rgba, phys_w, phys_h)?;
    if let Ok(mut cache) = icon_cache().lock() {
        if let Some(existing) = cache.entries.get(&key) {
            return Some(Arc::clone(existing));
        }
        if cache.entries.len() >= ICON_IMAGE_CACHE_LIMIT
            && let Some(old) = cache.order.pop_front()
        {
            cache.entries.remove(&old);
        }
        cache.order.push_back(key);
        cache.entries.insert(key, Arc::clone(&built));
    }
    Some(built)
}

pub(crate) fn render(icon: TgIcon, color: Hsla) -> AnyElement {
    let (w, h) = icon.logical_size();
    render_box(icon, w, h, color)
}

pub(crate) fn render_sized(icon: TgIcon, max_side: f32, color: Hsla) -> AnyElement {
    let (nat_w, nat_h) = icon.logical_size();
    let longest = nat_w.max(nat_h).max(1.0);
    let scale = max_side / longest;
    render_box(
        icon,
        (nat_w * scale).round(),
        (nat_h * scale).round(),
        color,
    )
}

pub(crate) fn render_box(icon: TgIcon, width_px: f32, height_px: f32, color: Hsla) -> AnyElement {
    let spec = icon.spec();
    match spec.data {
        IconData::Svg(_) => svg()
            .path(SharedString::from(format!("tg-svg/{}.svg", spec.slug)))
            .flex_shrink_0()
            .w(px(width_px))
            .h(px(height_px))
            .text_color(color)
            .into_any_element(),
        IconData::PngMask(_) => {
            let rgba = hsla_to_rgba_u8(color);
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let scale = window.scale_factor().clamp(1.0, 4.0);
                    let phys_w = (f32::from(bounds.size.width) * scale).round().max(1.0) as u32;
                    let phys_h = (f32::from(bounds.size.height) * scale).round().max(1.0) as u32;
                    let Some(image) = cached_icon_image(icon, rgba, phys_w, phys_h) else {
                        return;
                    };
                    // Snap origin to physical pixels so 1 texel maps 1:1 to 1 screen pixel.
                    let snapped_x = (f32::from(bounds.origin.x) * scale).round() / scale;
                    let snapped_y = (f32::from(bounds.origin.y) * scale).round() / scale;
                    let draw_bounds = Bounds::new(
                        point(px(snapped_x), px(snapped_y)),
                        size(px(phys_w as f32 / scale), px(phys_h as f32 / scale)),
                    );
                    let _ = window.paint_image(
                        draw_bounds,
                        draw_bounds,
                        Corners::default(),
                        image,
                        0,
                        false,
                    );
                },
            )
            .flex_shrink_0()
            .w(px(width_px))
            .h(px(height_px))
            .into_any_element()
        }
    }
}

pub(crate) fn load_icon_asset(path: &str) -> Option<Cow<'static, [u8]>> {
    let rest = path.strip_prefix("tg-svg/")?;
    let slug = rest.strip_suffix(".svg")?;
    let icon = TgIcon::from_svg_slug(slug)?;
    match icon.spec().data {
        IconData::Svg(bytes) => Some(Cow::Borrowed(bytes)),
        IconData::PngMask(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::rgb;

    use super::{IconData, TgIcon, cached_icon_image, hsla_to_rgba_u8, load_icon_asset};

    #[test]
    fn every_official_telegram_icon_renders_crisply_at_1x_and_2x_scale() {
        let rgba = hsla_to_rgba_u8(rgb(0x40_a7e3).into());
        for &icon in TgIcon::ALL {
            let spec = icon.spec();
            match spec.data {
                IconData::PngMask(_) => {
                    for scale in [1.0f32, 1.5, 2.0] {
                        let pw = (spec.logical_size.0 * scale).round().max(1.0) as u32;
                        let ph = (spec.logical_size.1 * scale).round().max(1.0) as u32;
                        let img = cached_icon_image(icon, rgba, pw, ph)
                            .unwrap_or_else(|| panic!("icon {icon:?} failed at {pw}x{ph}"));
                        let rendered_size = img.size(0);
                        assert_eq!(rendered_size.width.0 as u32, pw);
                        assert_eq!(rendered_size.height.0 as u32, ph);
                    }
                }
                IconData::Svg(_) => {
                    let uri = format!("tg-svg/{}.svg", spec.slug);
                    let bytes = load_icon_asset(&uri)
                        .unwrap_or_else(|| panic!("SVG icon {icon:?} failed to load"));
                    let text = std::str::from_utf8(&bytes).expect("SVG should be UTF-8");
                    assert!(text.contains("<svg"));
                    assert!(text.contains("currentColor"));
                }
            }
        }
    }
}
