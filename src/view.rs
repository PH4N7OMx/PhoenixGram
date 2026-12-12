use std::{borrow::Cow, cell::Cell, rc::Rc, time::Duration};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable as _, IndexPath, Selectable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        checkbox::Checkbox,
        input::{self, Input, InputState},
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
        progress::Progress,
        select::{Select, SelectState},
        spinner::Spinner,
        tooltip::Tooltip,
    },
    *,
};
use qrcode::{Color, QrCode};

use crate::icons::{self, TgIcon};

pub(crate) struct DesktopAssets;

impl AssetSource for DesktopAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = crate::theme::load_custom_asset(path) {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

use crate::{
    CancelComposerAction, ClearMessageSelection, CloseEmojiPicker, CloseMessageSearch,
    ClosePinnedMessages, EditLastMessage, FocusSidebarSearch, FormatBold, FormatItalic, FormatMono,
    FormatSpoiler, FormatStrike, JumpSavedMessages, MESSAGE_HIGHLIGHT_DURATION,
    MESSAGE_HIGHLIGHT_FADE_IN, NextChat, NextFolder, NextMessageMatch, OpenMessageSearch,
    OpenSettingsShortcut, Phoenixgram, PreviousChat, PreviousFolder, PreviousMessageMatch,
    ReplyToNextMessage, ReplyToPreviousMessage,
    search_controls::search_result_date,
    session::{
        Authorization, ChatKind, ChatList, DeleteScope, DialogAction, FolderIcon, HistoryPosition,
        Message, MessageKey, MessagePinChange, MessagePinPeer, MuteDuration, PageState, RevokePeer,
        is_channel_chat,
    },
    settings_workspace::SettingsPage,
    stickers::PickerSection,
    unix_time,
};

const INTRO_WIDTH: f32 = 380.;
const DIALOG_UNREAD_HEIGHT: f32 = 19.;
const MUTE_PERIODS: [(i32, &str); 16] = [
    (15 * 60, "15 minutes"),
    (30 * 60, "30 minutes"),
    (3600, "1 hour"),
    (2 * 3600, "2 hours"),
    (3 * 3600, "3 hours"),
    (4 * 3600, "4 hours"),
    (8 * 3600, "8 hours"),
    (12 * 3600, "12 hours"),
    (86400, "1 day"),
    (2 * 86400, "2 days"),
    (3 * 86400, "3 days"),
    (7 * 86400, "1 week"),
    (14 * 86400, "2 weeks"),
    (31 * 86400, "1 month"),
    (62 * 86400, "2 months"),
    (93 * 86400, "3 months"),
];

fn unmute_label(until: i32) -> String {
    let remaining = i64::from(until) - unix_time();
    let unit = match remaining {
        61..=3540 => Some((60, "m")),
        3541..=82800 => Some((3600, "h")),
        82801..=518400 => Some((86400, "d")),
        518401..=1814400 => Some((604800, "w")),
        1814401..=29462400 => Some((2678400, "mo")),
        29462401..=31622400 => Some((31536000, "y")),
        _ => None,
    };
    match unit {
        Some((seconds, suffix)) => {
            format!("Unmute   {}{suffix}", (remaining + seconds / 2) / seconds)
        }
        None => "Unmute".into(),
    }
}

fn mute_period_label(seconds: i32) -> String {
    if let Some((_, label)) = MUTE_PERIODS.iter().find(|&&(period, _)| period == seconds) {
        return (*label).into();
    }
    [
        (seconds / 86400, "day"),
        (seconds / 3600 % 24, "hour"),
        (seconds / 60 % 60, "minute"),
    ]
    .into_iter()
    .filter(|&(value, _)| value > 0)
    .map(|(value, unit)| format!("{value} {unit}{}", if value == 1 { "" } else { "s" }))
    .collect::<Vec<_>>()
    .join(" ")
}
const INTRO_BUTTON_WIDTH: f32 = 300.;
const INTRO_BUTTON_HEIGHT: f32 = 42.;
const QR_WIDTH: f32 = 180.;
const QR_INSTRUCTIONS_WIDTH: f32 = 292.;
const QR_INSTRUCTIONS: [&str; 3] = [
    "Open Telegram on your phone",
    "Go to Settings > Devices > Link Desktop Device",
    "Scan this image to Log In",
];
const DIALOG_ROW_HEIGHT: f32 = 62.;
/// data_folder.cpp kShowChatNamesCount.
const ARCHIVE_SHOW_CHAT_NAMES: usize = 8;
/// defaultDialogRow nameTop / textTop and the 13 px Open Sans line height.
const DIALOG_NAME_TOP: f32 = 10.;
const DIALOG_TEXT_TOP: f32 = 34.;
const DIALOG_LINE_HEIGHT: f32 = 18.;
/// `windowTitleHeight` and `windowTitleButtonWidth` from `lib_ui/ui/widgets/widgets.style`.
const WINDOW_TITLE_HEIGHT: f32 = 24.;
const WINDOW_TITLE_BUTTON_WIDTH: f32 = 36.;
const SIDEBAR_MIN_WIDTH: f32 = 260.;
const SIDEBAR_MAX_WIDTH: f32 = 540.;
const FOLDER_RAIL_WIDTH: f32 = 72.;

#[derive(Clone, Copy)]
struct ChatColumns {
    sidebar: f32,
    third: Option<f32>,
}

/// SessionController::shrinkDialogsAndThirdColumns. The splitter consumes one
/// layout pixel. Preserve the user's preferred width across temporary resizes.
fn chat_columns(width: f32, rail: bool, preferred: f32, show_info: bool) -> ChatColumns {
    const HISTORY_MIN: f32 = 380.;
    const THIRD_MIN: f32 = 292.;
    let columns = width - 1. - if rail { FOLDER_RAIL_WIDTH } else { 0. };
    let remaining = (columns - HISTORY_MIN).max(SIDEBAR_MIN_WIDTH);
    let sidebar = preferred.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
    if !show_info || remaining < SIDEBAR_MIN_WIDTH + THIRD_MIN {
        return ChatColumns {
            sidebar: sidebar.min(remaining),
            third: None,
        };
    }
    let third = crate::info_panel::INFO_PANEL_WIDTH;
    if sidebar + third <= remaining {
        return ChatColumns {
            sidebar,
            third: Some(third),
        };
    }
    let third = (remaining * third / (sidebar + third))
        .floor()
        .clamp(THIRD_MIN, remaining - SIDEBAR_MIN_WIDTH);
    ChatColumns {
        sidebar: remaining - third,
        third: Some(third),
    }
}
/// windowFiltersButton badge metrics: 17 px pill, 4 px side skip, 2 px stroke,
/// 12 px semibold Open Sans digits (1171 of 2048 units), and the 10 px scroll
/// area reserve Telegram Desktop keeps on the right edge.
const RAIL_BADGE_HEIGHT: f32 = 17.;
const RAIL_BADGE_SKIP: f32 = 4.;
const RAIL_BADGE_STROKE: f32 = 2.;
const RAIL_BADGE_DIGIT_WIDTH: f32 = 12. * 1171. / 2048.;
const RAIL_SCROLL_WIDTH: f32 = 10.;
const TOP_BAR_HEIGHT: f32 = 54.;
const COMPOSER_HEADER_HEIGHT: f32 = 49.;
const MESSAGE_SEARCH_BAR_HEIGHT: f32 = 46.;
const HISTORY_DOWN_SIZE: f32 = 42.;
const HISTORY_DOWN_RIGHT: f32 = 16.;
const HISTORY_DOWN_BOTTOM: f32 = 14.;
const HISTORY_DOWN_SHOWN_AFTER: f32 = 480.;
const BUBBLE_MAX_WIDTH: f32 = 430.;
const BUBBLE_RADIUS_LARGE: f32 = 16.;
const BUBBLE_RADIUS_SMALL: f32 = 6.;
const MSG_PHOTO_SIZE: f32 = 33.;
/// ui/chat/chat.style message text and bottom info metrics.
const MSG_FONT_SIZE: f32 = 13.;
const MSG_LINE_HEIGHT: f32 = 18.;
const MSG_DATE_FONT_SIZE: f32 = 13.;
const MSG_DATE_HEIGHT: f32 = 18.;
const MSG_DATE_SPACE: f32 = 12.;
const MSG_DATE_DELTA_X: f32 = 2.;
const MSG_DATE_DELTA_Y: f32 = 5.;
const MSG_DATE_IMG_DELTA: f32 = 4.;
const MSG_DATE_IMG_PADDING_X: f32 = 8.;
const MSG_DATE_IMG_PADDING_Y: f32 = 2.;
const HISTORY_VIEWS_SPACE: f32 = 8.;
const HISTORY_VIEWS_WIDTH: f32 = 20.;
const HISTORY_PIN_WIDTH: f32 = 24.;
const HISTORY_SEND_STATE_SPACE: f32 = 24.;

fn unread_visible(message: Bounds<Pixels>, viewport: Bounds<Pixels>, broadcast: bool) -> bool {
    if message.size.height <= px(0.) || !message.intersects(&viewport) {
        return false;
    }
    if broadcast {
        let line = message.top() + message.size.height * 0.8;
        line >= viewport.top() && line <= viewport.bottom()
    } else {
        message.top() < viewport.bottom() && message.bottom() > viewport.top()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Bounds, TextClickAction, build_rich_highlights, format_media_duration, message_info_spacer,
        point, px, single_line_preview, unread_visible,
    };
    use crate::session::{TextEntity, TextEntityKind};

    #[test]
    fn profile_uses_a_layer_until_all_three_columns_fit() {
        let narrow = super::chat_columns(932., false, 540., true);
        assert_eq!(narrow.third, None);
        assert_eq!(narrow.sidebar, 540.);
        let exact = super::chat_columns(933., false, 540., true);
        assert_eq!((exact.sidebar, exact.third), (260., Some(292.)));
        assert!(super::chat_columns(933., true, 540., true).third.is_none());
        let resized = super::chat_columns(1100., true, 540., true);
        assert_eq!(
            resized.sidebar + resized.third.unwrap() + 72. + 1. + 380.,
            1100.
        );
        let wide = super::chat_columns(1400., true, 540., true);
        assert_eq!((wide.sidebar, wide.third), (540., Some(324.)));
    }

    #[test]
    fn message_info_spacer_reserves_telegram_skip_block_without_breaks() {
        // msgDateSpace - msgDateDelta.x = 10 px: one breakable space plus two NBSPs.
        assert_eq!(
            message_info_spacer(None, false, "16:05", false),
            " \u{a0}\u{a0}16:05"
        );
        let full = message_info_spacer(Some("17.7K"), true, "edited 16:05", true);
        assert!(full.starts_with(' '));
        assert!(!full[1..].contains(' '), "only the leading space may wrap");
        assert!(full.contains("17.7K") && full.contains("edited\u{a0}16:05"));
        // views icon (6) + gap (2) + pin (7) + check (7) no-break spaces.
        let nbsp = full.chars().filter(|&c| c == '\u{a0}').count();
        assert_eq!(nbsp, 2 + 6 + 2 + 7 + 1 + 7);
    }

    #[test]
    fn dialog_previews_and_video_badges_match_telegram_formatting() {
        assert_eq!(
            single_line_preview("\nWe changed\r\n the channel  \n"),
            "We changed the channel"
        );
        assert_eq!(format_media_duration(5), "0:05");
        assert_eq!(format_media_duration(754), "12:34");
        assert_eq!(format_media_duration(3_725), "1:02:05");
    }

    #[test]
    fn receiving_a_broadcast_needs_its_read_line_in_view() {
        let message = Bounds::from_corners(point(px(0.), px(100.)), point(px(300.), px(200.)));
        let viewport = Bounds::from_corners(point(px(0.), px(0.)), point(px(300.), px(160.)));
        assert!(unread_visible(message, viewport, false));
        assert!(!unread_visible(message, viewport, true));

        let scrolled = Bounds::from_corners(point(px(0.), px(40.)), point(px(300.), px(181.)));
        assert!(unread_visible(message, scrolled, true));
        let above = Bounds::from_corners(point(px(0.), px(0.)), point(px(300.), px(100.)));
        assert!(!unread_visible(message, above, false));
    }

    #[test]
    fn builds_non_overlapping_sorted_highlights_for_overlapping_entities() {
        let body = "Hello world!";
        let entities = vec![
            TextEntity {
                start: 0,
                end: 11,
                kind: TextEntityKind::Bold,
            },
            TextEntity {
                start: 6,
                end: 11,
                kind: TextEntityKind::Link("https://telegram.org".into()),
            },
        ];
        let (highlights, clickable, actions) =
            build_rich_highlights(body, 12..18, &entities, false, false);
        assert_eq!(highlights.len(), 3);
        assert_eq!(highlights[0].0, 0..6);
        assert_eq!(highlights[1].0, 6..11);
        assert_eq!(highlights[2].0, 12..18);
        assert_eq!(clickable, vec![6..11]);
        assert_eq!(
            actions,
            vec![TextClickAction::OpenUrl("https://telegram.org".into())]
        );
    }
}
const FILE_PROGRESS_HEIGHT: f32 = 3.;
const DELETE_DIALOG_WIDTH: f32 = 320.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialogFooter {
    LoadMore,
    Loading,
    Retry,
    LoadingSearch,
    SearchFailed,
    NoResults,
}
pub(crate) fn auth_field(stage: Authorization) -> Option<&'static str> {
    match stage {
        Authorization::Phone => Some("Phone number with country code"),
        Authorization::Code => Some("Code"),
        Authorization::Password => Some("Password"),
        Authorization::Email => Some("Email address"),
        Authorization::EmailCode => Some("Email code"),
        _ => None,
    }
}

impl Render for Phoenixgram {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::anim::set_reduce_motion(cx.reduce_motion());
        let viewport = window.viewport_size();
        let has_folders = self
            .chats
            .list_choices()
            .any(|(list, _)| matches!(list, ChatList::Folder(_)));
        let show_info = self.authorization == Authorization::Ready
            && self.info_panel.is_open()
            && self.chats.selected().is_some();
        let columns = chat_columns(
            f32::from(viewport.width),
            has_folders,
            self.sidebar_width,
            show_info,
        );
        let photo_viewer = self.render_photo_viewer(window, cx);
        let video_viewer = self.render_video_viewer(window, cx);
        let info_on_top = show_info
            && columns.third.is_none()
            && photo_viewer.is_none()
            && video_viewer.is_none()
            && self.profile.avatar_lightbox.is_none()
            && !self.settings_state.is_visible()
            && !self.main_menu_state.is_visible();
        self.update_info_focus(info_on_top, window, cx);
        let theme = cx.theme();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_size(px(crate::theme::UI_FONT_SIZE))
            .line_height(relative(crate::theme::UI_LINE_HEIGHT_RATIO))
            .child(render_window_title(window))
            .child(div().flex_1().min_h_0().w_full().child(
                if self.authorization == Authorization::Ready {
                    self.render_chats(columns, has_folders, viewport, cx)
                        .into_any_element()
                } else {
                    self.render_intro(cx).into_any_element()
                },
            ))
            .children(self.render_vanishing_messages(cx))
            .children(photo_viewer)
            .children(video_viewer)
    }
}

impl Phoenixgram {
    /// Deleted message snapshots: the bubble dissolves from its leading edge while
    /// the remainder drifts up and right, like the particles of `ThanosEffect`.
    fn render_vanishing_messages(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.vanishing.is_empty() {
            return None;
        }
        let viewport = self.history_scroll.viewport_bounds();
        let entity = cx.weak_entity();
        let read_candidate = Rc::new(Cell::new(None));
        let ghosts = self.vanishing.iter().map(|ghost| {
            let left = f32::from(ghost.bounds.origin.x - viewport.origin.x);
            let top = f32::from(ghost.bounds.origin.y - viewport.origin.y);
            let width = f32::from(ghost.bounds.size.width);
            let height = f32::from(ghost.bounds.size.height);
            let body = self.render_message(
                &ghost.message,
                None,
                None,
                entity.clone(),
                &read_candidate,
                cx,
            );
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(height))
                .overflow_hidden()
                .child(
                    // The content stays in place while the clip edge sweeps right.
                    div()
                        .absolute()
                        .top_0()
                        .w(px(width))
                        .child(body)
                        .with_animation(
                            ("message-vanish-content", ghost.seq),
                            Animation::new(ghost.duration),
                            move |el, p| el.left(px(-width * p + 24. * p)),
                        ),
                )
                .with_animation(
                    ("message-vanish", ghost.seq),
                    Animation::new(ghost.duration),
                    move |el, p| {
                        let sweep = width * p;
                        el.left(px(left + sweep))
                            .top(px(top - 14. * p))
                            .w(px((width - sweep).max(0.)))
                            .opacity((1. - p * p).max(0.))
                    },
                )
        });
        Some(
            div()
                .absolute()
                .left(viewport.origin.x)
                .top(viewport.origin.y)
                .w(viewport.size.width)
                .h(viewport.size.height)
                .overflow_hidden()
                .children(ghosts)
                .into_any_element(),
        )
    }
}

/// Telegram Desktop's custom Windows title (`defaultWindowTitle`): a 24 px strip
/// without caption text or app icon, and 36x24 official minimize, maximize or
/// restore, and close buttons.
fn render_window_title(window: &Window) -> impl IntoElement {
    let active = window.is_window_active();
    let maximized = window.is_maximized();
    let background = crate::theme::title_bar_bg(active);
    let control = |id: &'static str, icon: TgIcon, area: WindowControlArea| {
        let close = area == WindowControlArea::Close;
        let (over_bg, fg, over_fg) = crate::theme::title_button_colors(active, close);
        div()
            .id(id)
            .group(id)
            .relative()
            .flex_shrink_0()
            .w(px(WINDOW_TITLE_BUTTON_WIDTH))
            .h_full()
            .bg(background)
            .hover(move |style| style.bg(over_bg))
            .window_control_area(area)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .group_hover(id, |style| style.invisible())
                    .child(icons::render(icon, fg)),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .invisible()
                    .group_hover(id, |style| style.visible())
                    .child(icons::render(icon, over_fg)),
            )
            .when(!cfg!(target_os = "windows"), |button| {
                button.on_click(move |_, window, _| match area {
                    WindowControlArea::Min => window.minimize_window(),
                    WindowControlArea::Max => window.zoom_window(),
                    _ => window.remove_window(),
                })
            })
    };
    div()
        .id("window-title")
        .flex_shrink_0()
        .w_full()
        .h(px(WINDOW_TITLE_HEIGHT))
        .flex()
        .bg(background)
        .child(
            div()
                .id("window-title-drag")
                .flex_1()
                .h_full()
                .window_control_area(WindowControlArea::Drag)
                .when(!cfg!(target_os = "windows"), |drag| {
                    drag.on_mouse_down(MouseButton::Left, |event, window, _| {
                        if event.click_count == 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    })
                }),
        )
        .child(control(
            "window-minimize",
            TgIcon::TitleMinimize,
            WindowControlArea::Min,
        ))
        .child(control(
            "window-maximize",
            if maximized {
                TgIcon::TitleRestore
            } else {
                TgIcon::TitleMaximize
            },
            WindowControlArea::Max,
        ))
        .child(control(
            "window-close",
            TgIcon::TitleClose,
            WindowControlArea::Close,
        ))
}

/// Telegram Desktop media duration: `m:ss`, or `h:mm:ss` for an hour or longer.
pub(crate) fn format_media_duration(seconds: i32) -> String {
    let seconds = seconds.max(0);
    let (hours, minutes, secs) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

/// Telegram Desktop dialog previews are a single line: line breaks become spaces.
fn single_line_preview(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn search_match_content(
    title: String,
    date: i32,
    (preview, matches): (String, Vec<std::ops::Range<usize>>),
    cx: &App,
) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    let highlights = matches
        .into_iter()
        .map(|range| {
            (
                range,
                HighlightStyle {
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                },
            )
        })
        .collect();
    let preview = crate::emoji::highlighted_text_element(&preview, 13., highlights);
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(crate::emoji::text_element(title, 13.)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(muted)
                        .child(search_result_date(date)),
                ),
        )
        .child(div().truncate().text_color(muted).child(preview))
}

impl Phoenixgram {
    fn render_intro(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = crate::theme::window_subtext();
        let bold = crate::theme::window_bold_foreground();
        let link = crate::theme::window_active_text();
        let danger = cx.theme().danger;
        let stage = self.authorization;
        let (title, help) = match stage {
            Authorization::Connecting => ("Telegram", "Connecting to Telegram…"),
            Authorization::Phone => (
                "Your Phone Number",
                "Please confirm your country code and enter your phone number.",
            ),
            Authorization::Qr => ("Scan From Mobile Telegram", ""),
            Authorization::Code => ("Enter your code", "Enter the login code Telegram sent you."),
            Authorization::Password => (
                "Two-Step Verification",
                "Your account is protected with an additional password.",
            ),
            Authorization::Email => (
                "Your email address",
                "Enter an email address to receive a login code.",
            ),
            Authorization::EmailCode => (
                "Enter your email code",
                "Enter the code Telegram sent to your email.",
            ),
            Authorization::Unsupported => (
                "Continue on Telegram",
                "This sign-in step is not supported in Phoenixgram yet.",
            ),
            Authorization::Closed => ("Connection closed", "Restart Phoenixgram to reconnect."),
            Authorization::Ready => ("Telegram", ""),
        };
        let has_qr = stage == Authorization::Qr && self.qr.is_some();
        let connecting = stage == Authorization::Connecting && self.error.is_none();
        let waiting_for_qr = stage == Authorization::Qr && !has_qr && self.error.is_none();
        div()
            .size_full()
            .bg(crate::theme::window_bg())
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_4()
                    .w(px(INTRO_WIDTH))
                    .max_w_full()
                    .when(
                        matches!(
                            stage,
                            Authorization::Connecting
                                | Authorization::Phone
                                | Authorization::Code
                                | Authorization::Password
                                | Authorization::Email
                                | Authorization::EmailCode
                        ),
                        |panel| {
                            panel.child(
                                div().size(px(96.)).mb_1().child(
                                    canvas(
                                        |_, _, _| (),
                                        move |bounds, (), window, _| {
                                            let scale = window.scale_factor().clamp(1.0, 4.0);
                                            let phys_px = (f32::from(bounds.size.width) * scale)
                                                .round()
                                                .clamp(32.0, 512.0)
                                                as u32;
                                            let Some(image) =
                                                crate::theme::cached_brand_avatar(phys_px)
                                            else {
                                                return;
                                            };
                                            let ox = (f32::from(bounds.origin.x) * scale).round()
                                                / scale;
                                            let oy = (f32::from(bounds.origin.y) * scale).round()
                                                / scale;
                                            let side = px(phys_px as f32 / scale);
                                            let draw = Bounds::new(
                                                point(px(ox), px(oy)),
                                                size(side, side),
                                            );
                                            let _ = window.paint_image(
                                                draw,
                                                draw,
                                                Corners::default(),
                                                image,
                                                0,
                                                false,
                                            );
                                        },
                                    )
                                    .size_full(),
                                ),
                            )
                        },
                    )
                    .when_some(self.qr.as_ref().filter(|_| has_qr).cloned(), |panel, qr| {
                        panel.child(
                            div()
                                .p(px(12.))
                                .rounded(px(12.))
                                .bg(white())
                                .border_1()
                                .border_color(rgb(0xe8_ecef))
                                .shadow(vec![BoxShadow {
                                    color: rgba(0x00_00_00_14).into(),
                                    offset: point(px(0.), px(4.)),
                                    blur_radius: px(16.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .child(qr_canvas(qr)),
                        )
                    })
                    .when(connecting || waiting_for_qr, |panel| {
                        panel.child(Spinner::new().color(crate::theme::window_active()))
                    })
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(bold)
                            .text_center()
                            .child(title),
                    )
                    .when(
                        !help.is_empty()
                            && (stage != Authorization::Connecting || self.error.is_none()),
                        |panel| {
                            panel.child(
                                div()
                                    .w(px(INTRO_BUTTON_WIDTH))
                                    .text_center()
                                    .text_size(px(14.))
                                    .line_height(px(20.))
                                    .text_color(muted)
                                    .child(help),
                            )
                        },
                    )
                    .when(stage == Authorization::Qr, |panel| {
                        panel.child(
                            div()
                                .w(px(QR_INSTRUCTIONS_WIDTH))
                                .flex()
                                .flex_col()
                                .gap(px(10.))
                                .py_1()
                                .children(QR_INSTRUCTIONS.into_iter().enumerate().map(
                                    |(index, instruction)| {
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(12.))
                                            .text_size(px(13.))
                                            .text_color(bold)
                                            .child(
                                                div()
                                                    .size(px(20.))
                                                    .rounded_full()
                                                    .bg(crate::theme::window_active())
                                                    .text_color(white())
                                                    .text_size(px(11.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(format!("{}", index + 1)),
                                            )
                                            .child(instruction)
                                    },
                                )),
                        )
                    })
                    .when(auth_field(stage).is_some(), |panel| {
                        panel.child(
                            div()
                                .w(px(INTRO_BUTTON_WIDTH))
                                .flex()
                                .flex_col()
                                .gap_4()
                                .pt_1()
                                .child(
                                    div()
                                        .border_b_2()
                                        .border_color(crate::theme::window_active())
                                        .pb_1()
                                        .child(
                                            Input::new(&self.auth_input)
                                                .appearance(false)
                                                .bordered(false)
                                                .focus_bordered(false)
                                                .disabled(self.auth_pending)
                                                .large(),
                                        ),
                                )
                                .child(
                                    Button::new("auth-next")
                                        .label(if self.auth_pending {
                                            "Checking…"
                                        } else {
                                            "NEXT"
                                        })
                                        .primary()
                                        .rounded(px(6.))
                                        .w_full()
                                        .h(px(INTRO_BUTTON_HEIGHT))
                                        .disabled(self.auth_pending)
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.submit_auth(window, cx)
                                        })),
                                ),
                        )
                    })
                    .when(stage == Authorization::Phone, |panel| {
                        panel.child(
                            Button::new("login-by-qr")
                                .ghost()
                                .text_color(link)
                                .disabled(self.auth_pending)
                                .label("Quick log in using QR code")
                                .on_click(cx.listener(|app, _, _, cx| app.request_qr(cx))),
                        )
                    })
                    .when(
                        matches!(
                            stage,
                            Authorization::Qr
                                | Authorization::Code
                                | Authorization::Password
                                | Authorization::Email
                                | Authorization::EmailCode
                                | Authorization::Unsupported
                        ),
                        |panel| {
                            panel.child(
                                Button::new("auth-back")
                                    .ghost()
                                    .text_color(link)
                                    .disabled(self.auth_pending)
                                    .label("Log in using phone number")
                                    .on_click(cx.listener(|app, _, _, cx| app.back_to_phone(cx))),
                            )
                        },
                    )
                    .when_some(self.error.clone(), |panel, error| {
                        panel.child(
                            div()
                                .text_center()
                                .text_size(px(13.))
                                .text_color(danger)
                                .child(error),
                        )
                    }),
            )
    }

    pub(crate) fn dialog_footer(&self) -> Option<DialogFooter> {
        if self.chat_search.active() {
            if self.chat_search.loading() {
                Some(DialogFooter::LoadingSearch)
            } else if self.chat_search.failed() {
                Some(DialogFooter::SearchFailed)
            } else if self.search_dialog_ids.is_empty() {
                Some(DialogFooter::NoResults)
            } else {
                None
            }
        } else {
            match self.chats.list_state() {
                PageState::Available => Some(DialogFooter::LoadMore),
                PageState::Loading => Some(DialogFooter::Loading),
                PageState::Failed => Some(DialogFooter::Retry),
                PageState::Complete => None,
            }
        }
    }

    fn render_dialog_footer(&self, entity: WeakEntity<Self>, cx: &App) -> AnyElement {
        match self.dialog_footer() {
            Some(footer @ (DialogFooter::Loading | DialogFooter::LoadingSearch)) => div()
                .flex()
                .justify_center()
                .when(footer == DialogFooter::LoadingSearch, |row| row.p_3())
                .when(footer == DialogFooter::Loading, |row| row.p_2())
                .child(Spinner::new())
                .into_any_element(),
            Some(footer @ (DialogFooter::LoadMore | DialogFooter::Retry)) => {
                let label = if footer == DialogFooter::Retry {
                    "Retry loading chats"
                } else {
                    "Load more chats"
                };
                div()
                    .flex()
                    .justify_center()
                    .p_2()
                    .child(
                        Button::new("load-more-chats")
                            .small()
                            .ghost()
                            .label(label)
                            .on_click(move |_, _, cx| {
                                let _ = entity.update(cx, |app, cx| app.load_chat_list(cx));
                            }),
                    )
                    .into_any_element()
            }
            Some(footer @ (DialogFooter::SearchFailed | DialogFooter::NoResults)) => {
                let message = if footer == DialogFooter::SearchFailed {
                    "Some search results are unavailable"
                } else {
                    "No chats found"
                };
                div()
                    .p_3()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(message)
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn render_global_search_row(
        &self,
        index: usize,
        owner: WeakEntity<Self>,
        cx: &App,
    ) -> AnyElement {
        let Some(index) = index.checked_sub(1) else {
            return div()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Messages")
                .into_any_element();
        };
        if let Some(result) = self.global_search.results.get(index) {
            let target = result.key;
            let dialog = self.chats.row(target.chat);
            let title = dialog
                .map(|row| row.title.clone())
                .or_else(|| result.sender.clone())
                .unwrap_or_default();
            let preview = self.global_search.preview(&result.preview);
            return Button::new(format!("global-message-{}/{}", target.chat, target.id))
                .ghost()
                .w_full()
                .h(px(DIALOG_ROW_HEIGHT))
                .rounded_none()
                .disabled(dialog.is_none())
                .child(search_match_content(title, result.date, preview, cx))
                .on_click(move |_, window, cx| {
                    let _ = owner.update(cx, |app, cx| {
                        if app
                            .global_search
                            .results
                            .get(index)
                            .is_some_and(|hit| hit.key == target)
                        {
                            app.select_chat_target(target.chat, Some(target), window, cx);
                        }
                    });
                })
                .into_any_element();
        }
        let state = self.global_search.state;
        let pending = self.search_timer.is_some() || state == PageState::Loading;
        div()
            .p_2()
            .flex()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .when(pending, |row| row.child(Spinner::new()))
            .when(
                !pending && matches!(state, PageState::Available | PageState::Failed),
                |row| {
                    row.child(
                        Button::new("load-global-matches")
                            .small()
                            .ghost()
                            .label(if state == PageState::Failed {
                                "Retry message search"
                            } else {
                                "Load more"
                            })
                            .on_click(move |_, _, cx| {
                                let _ = owner.update(cx, |app, cx| app.load_global_matches(cx));
                            }),
                    )
                },
            )
            .when(
                state == PageState::Complete && self.global_search.results.is_empty(),
                |row| row.child("No messages found"),
            )
            .into_any_element()
    }

    fn dialog_menu(
        mut menu: PopupMenu,
        entity: &WeakEntity<Self>,
        id: i64,
        list: ChatList,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let Some(owner) = entity.upgrade() else {
            return menu;
        };
        let app = owner.read(cx);
        let Some(dialog) = app.chats.row(id) else {
            return menu;
        };
        let pending = app.pending_dialog_actions.contains(&id);
        for action in dialog.actions(list) {
            menu = menu.item(
                Self::dialog_action_item(entity, id, list, action, action.label())
                    .disabled(pending),
            );
        }
        if dialog.can_change_notifications {
            if let Some(until) = dialog.muted_until {
                let action = DialogAction::Mute(MuteDuration::Unmute);
                menu = menu.item(
                    Self::dialog_action_item(entity, id, list, action, unmute_label(until))
                        .disabled(pending),
                );
            } else if pending {
                menu = menu.item(PopupMenuItem::new("Mute notifications").disabled(true));
            } else {
                let entity = entity.clone();
                let sound = DialogAction::NotificationSound(!dialog.notification_sound);
                let mut recent = app.recent_mute_periods.clone();
                recent.sort_unstable();
                menu = menu.submenu("Mute notifications", window, cx, move |menu, _, _| {
                    let mut menu = menu.item(Self::dialog_action_item(
                        &entity,
                        id,
                        list,
                        sound,
                        sound.label(),
                    ));
                    for &seconds in &recent {
                        menu = menu.item(Self::dialog_action_item(
                            &entity,
                            id,
                            list,
                            DialogAction::Mute(MuteDuration::For(seconds)),
                            format!("Mute for {}", mute_period_label(seconds)),
                        ));
                    }
                    let owner = entity.clone();
                    let custom_owner = entity.clone();
                    let forever = DialogAction::Mute(MuteDuration::Forever);
                    menu.item(
                        PopupMenuItem::new("Mute for...").on_click(move |_, window, cx| {
                            let owner = owner.clone();
                            window.defer(cx, move |window, cx| {
                                Self::pick_mute_period(window, cx, move |seconds, _, cx| {
                                    let _ = owner.update(cx, |app, cx| {
                                        app.change_dialog(
                                            id,
                                            list,
                                            DialogAction::Mute(MuteDuration::For(seconds)),
                                            cx,
                                        );
                                    });
                                });
                            });
                        }),
                    )
                    .item(PopupMenuItem::new("Custom").on_click(move |_, window, cx| {
                        let owner = custom_owner.clone();
                        window.defer(cx, move |window, cx| {
                            Self::custom_mute_period(window, cx, move |seconds, _, cx| {
                                let _ = owner.update(cx, |app, cx| {
                                    app.change_dialog(
                                        id,
                                        list,
                                        DialogAction::Mute(MuteDuration::For(seconds)),
                                        cx,
                                    );
                                });
                            });
                        });
                    }))
                    .item(Self::dialog_action_item(
                        &entity,
                        id,
                        list,
                        forever,
                        forever.label(),
                    ))
                });
            }
        }
        menu
    }

    fn dialog_action_item(
        entity: &WeakEntity<Self>,
        id: i64,
        list: ChatList,
        action: DialogAction,
        label: impl Into<SharedString>,
    ) -> PopupMenuItem {
        let entity = entity.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            let _ = entity.update(cx, |app, cx| app.change_dialog(id, list, action, cx));
        })
    }

    pub(crate) fn pick_mute_period(
        window: &mut Window,
        cx: &mut App,
        submit: impl Fn(i32, &mut Window, &mut App) + Clone + 'static,
    ) {
        let periods = cx.new(|cx| {
            SelectState::new(
                MUTE_PERIODS
                    .iter()
                    .map(|&(_, label)| label)
                    .collect::<Vec<_>>(),
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        let focus = periods.clone();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let selected = periods.clone();
            let submit = submit.clone();
            alert
                .confirm()
                .centered()
                .title("Mute notifications for...")
                .child(Select::new(&periods).w_full())
                .ok_text("Mute")
                .cancel_text("Cancel")
                .on_ok(move |_, window, cx| {
                    if let Some(index) = selected.read(cx).selected_index(cx)
                        && let Some(&(seconds, _)) = MUTE_PERIODS.get(index.row)
                    {
                        submit(seconds, window, cx);
                    }
                    true
                })
        });
        focus.update(cx, |select, cx| select.focus(window, cx));
    }

    pub(crate) fn custom_mute_period(
        window: &mut Window,
        cx: &mut App,
        submit: impl Fn(i32, &mut Window, &mut App) + Clone + 'static,
    ) {
        let fields = [("Days", "0", 31), ("Hours", "8", 23), ("Minutes", "0", 59)].map(
            |(label, initial, max)| {
                let input = cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(initial)
                        .validate(move |text, _| {
                            text.is_empty()
                                || (text.bytes().all(|byte| byte.is_ascii_digit())
                                    && text.parse::<u32>().is_ok_and(|value| value <= max))
                        })
                });
                (label, input)
            },
        );
        let invalid = Rc::new(Cell::new(false));
        let focus = fields[0].1.clone();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let inputs = fields.clone();
            let invalid_duration = invalid.clone();
            let submit = submit.clone();
            let mut alert = alert
                .confirm()
                .centered()
                .title("Mute notifications for...")
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .children(fields.iter().map(|(label, input)| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(*label)
                                .child(Input::new(input))
                        })),
                )
                .ok_text("Mute")
                .cancel_text("Cancel")
                .on_ok(move |_, window, cx| {
                    let [days, hours, minutes] = inputs
                        .each_ref()
                        .map(|(_, input)| input.read(cx).value().parse::<i32>().unwrap_or(0));
                    let seconds = days * 86400 + hours * 3600 + minutes * 60;
                    if seconds == 0 {
                        invalid_duration.set(true);
                        window.refresh();
                        return false;
                    }
                    submit(seconds, window, cx);
                    true
                });
            if invalid.get() {
                alert = alert.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child("Enter a duration of at least one minute."),
                );
            }
            alert
        });
        focus.update(cx, |input, cx| input.focus(window, cx));
    }

    pub(crate) fn render_peer_avatar_cached(
        &self,
        id: i64,
        title: &str,
        is_self: bool,
        size_px: f32,
        owner: WeakEntity<Self>,
    ) -> impl IntoElement {
        let key = (!is_self).then(|| self.avatar_key(id)).flatten();
        let raw_bytes = key.and_then(|key| self.avatars.cached_raw(key));
        let should_request =
            key.is_some_and(|key| raw_bytes.is_none() && self.avatars.should_request(key));
        let font_px = (size_px * 13.0 / 33.0).round();
        let reduce_motion = crate::anim::reduce_motion();

        div()
            .size(px(size_px))
            .flex_shrink_0()
            .when_some(key.filter(|_| should_request), |wrapper, key| {
                wrapper.on_children_prepainted(move |bounds, window, cx| {
                    if !bounds
                        .first()
                        .is_some_and(|bounds| bounds.intersects(&window.content_mask().bounds))
                    {
                        return;
                    }
                    let owner = owner.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |app, cx| app.request_avatar(key, cx));
                    });
                })
            })
            .child(
                // The photo is decoded with its own antialiased circular alpha. The
                // gradient placeholder is painted only while no photo is available,
                // otherwise its edge shows through as a colored ring.
                div()
                    .relative()
                    .size_full()
                    .when(raw_bytes.is_none(), |circle| {
                        circle
                            .rounded_full()
                            .bg(crate::theme::peer_avatar_gradient(id, is_self, false))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(white())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(font_px))
                            .child(if is_self {
                                icons::render_sized(
                                    TgIcon::MenuSavedMessages,
                                    (size_px * 0.5).round(),
                                    white(),
                                )
                            } else {
                                crate::theme::peer_initials(title).into_any_element()
                            })
                    })
                    .when_some(key.zip(raw_bytes), |circle, (avatar_key, bytes)| {
                        let fresh = self.avatars.fresh_since(avatar_key);
                        circle.child(crate::anim::appear(
                            canvas(
                                |_, _, _| (),
                                move |bounds, (), window, _| {
                                    let scale = window.scale_factor().clamp(1.0, 4.0);
                                    let phys_px =
                                        (f32::from(bounds.size.width) * scale).round().max(16.0)
                                            as u32;
                                    let Some(image) = crate::avatars::cached_avatar_render(
                                        avatar_key, &bytes, phys_px, true,
                                    ) else {
                                        return;
                                    };
                                    let snapped_x =
                                        (f32::from(bounds.origin.x) * scale).round() / scale;
                                    let snapped_y =
                                        (f32::from(bounds.origin.y) * scale).round() / scale;
                                    let side = px(phys_px as f32 / scale);
                                    let draw_bounds = Bounds::new(
                                        point(px(snapped_x), px(snapped_y)),
                                        size(side, side),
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
                            .size_full()
                            .into_any_element(),
                            (
                                "avatar-appear",
                                avatar_key.peer as u64 ^ avatar_key.photo_id as u64,
                            ),
                            fresh,
                            0.,
                            crate::anim::APPEAR_MS,
                            reduce_motion,
                        ))
                    }),
            )
    }

    /// Dialogs::Row for the archive folder: the archive userpic, "Archived chats",
    /// and the folder entries text ("A, B, and N more chats").
    fn render_archive_row(&self, entity: WeakEntity<Self>, cx: &App) -> AnyElement {
        // data_folder.cpp ComposeFolderListEntriesText: up to eight names joined
        // with lng_archived_last_list, unread chats in semibold name color, then
        // lng_archived_last "{chats} and {count} more chats".
        let titles = self.chats.archived_titles();
        let (unmuted, unread) = self.chats.unread_chats_in(ChatList::Archive);
        if self.archive_collapsed {
            return self.render_collapsed_archive_row(entity, unread, cx);
        }
        let shown = titles.len().min(ARCHIVE_SHOW_CHAT_NAMES);
        let mut preview = String::new();
        let mut highlights = Vec::new();
        for (index, (title, has_unread)) in titles[..shown].iter().enumerate() {
            if index > 0 {
                preview.push_str(", ");
            }
            let start = preview.len();
            preview.push_str(title);
            if *has_unread {
                highlights.push((
                    start..preview.len(),
                    HighlightStyle {
                        font_weight: Some(FontWeight::SEMIBOLD),
                        color: Some(crate::theme::window_bold_foreground()),
                        ..Default::default()
                    },
                ));
            }
        }
        if titles.len() > shown {
            let more = titles.len() - shown;
            preview.push_str(&format!(
                " and {more} more chat{}",
                if more == 1 { "" } else { "s" }
            ));
        }
        div()
            .id("archive-row")
            .w_full()
            .h(px(DIALOG_ROW_HEIGHT))
            .px(px(10.))
            .py(px(8.))
            .cursor_pointer()
            .flex()
            .items_center()
            .bg(cx.theme().sidebar)
            .hover(|style| style.bg(crate::theme::window_hover()))
            .child(
                div()
                    .size(px(46.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(crate::theme::peer_avatar_gradient(0, false, true))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icons::render(TgIcon::ArchiveUserpic, white())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .ml(px(12.))
                    .flex()
                    .flex_col()
                    .pt(px(DIALOG_NAME_TOP - 8.))
                    .child(
                        div()
                            .h(px(DIALOG_LINE_HEIGHT))
                            .line_height(px(DIALOG_LINE_HEIGHT))
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(crate::theme::window_bold_foreground())
                            .child("Archived chats"),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .mt(px(DIALOG_TEXT_TOP - DIALOG_NAME_TOP - DIALOG_LINE_HEIGHT))
                            .h(px(DIALOG_LINE_HEIGHT))
                            .line_height(px(DIALOG_LINE_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(crate::theme::window_subtext())
                                    .child(crate::emoji::highlighted_text_element(
                                        &preview, 13., highlights,
                                    )),
                            )
                            .when(unread > 0, |line| {
                                line.child(
                                    div()
                                        .flex_shrink_0()
                                        .h(px(DIALOG_UNREAD_HEIGHT))
                                        .min_w(px(DIALOG_UNREAD_HEIGHT))
                                        .rounded_full()
                                        .px(px(5.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(crate::theme::dialog_unread_bg(unmuted == 0, false))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(crate::theme::dialog_unread_fg(false))
                                        .child(unread.to_string()),
                                )
                            }),
                    ),
            )
            .on_click({
                let entity = entity.clone();
                move |_, _, cx| {
                    let _ = entity.update(cx, |app, cx| app.select_list(ChatList::Archive, cx));
                }
            })
            .context_menu(move |menu, _, _| Self::archive_menu(menu, &entity, false))
            .into_any_element()
    }

    /// `Ui::PaintCollapsedRow`: a 37 px `dialogsImportantBarHeight` row with the
    /// semibold folder name at `dialogsTopBarLeftPadding` and a muted unread badge.
    fn render_collapsed_archive_row(
        &self,
        entity: WeakEntity<Self>,
        unread: u32,
        cx: &App,
    ) -> AnyElement {
        div()
            .id("archive-row-collapsed")
            .w_full()
            .h(px(37.))
            .pl(px(18.))
            .pr(px(10.))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .bg(cx.theme().sidebar)
            .hover(|style| style.bg(crate::theme::window_hover()))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::theme::window_bold_foreground())
                    .child("Archived chats"),
            )
            .when(unread > 0, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .h(px(DIALOG_UNREAD_HEIGHT))
                        .min_w(px(DIALOG_UNREAD_HEIGHT))
                        .rounded_full()
                        .px(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(crate::theme::dialog_unread_bg(true, false))
                        .text_size(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(crate::theme::dialog_unread_fg(false))
                        .child(unread.to_string()),
                )
            })
            .on_click({
                let entity = entity.clone();
                move |_, _, cx| {
                    let _ = entity.update(cx, |app, cx| app.select_list(ChatList::Archive, cx));
                }
            })
            .context_menu(move |menu, _, _| Self::archive_menu(menu, &entity, true))
            .into_any_element()
    }

    /// `Window::Filler::fillArchiveActions` for the chat list archive row.
    pub(crate) fn archive_menu(
        menu: PopupMenu,
        entity: &WeakEntity<Self>,
        collapsed: bool,
    ) -> PopupMenu {
        let collapse = entity.clone();
        let to_menu = entity.clone();
        menu.item(
            PopupMenuItem::new(if collapsed { "Expand" } else { "Collapse" }).on_click(
                move |_, _, cx| {
                    let _ = collapse.update(cx, |app, cx| app.toggle_archive_collapsed(cx));
                },
            ),
        )
        .item(
            PopupMenuItem::new("Move to main menu").on_click(move |_, window, cx| {
                let _ = to_menu.update(cx, |app, cx| app.toggle_archive_in_main_menu(window, cx));
            }),
        )
    }

    fn render_dialog(&self, id: i64, entity: WeakEntity<Self>, cx: &App) -> AnyElement {
        let Some(dialog) = self.chats.row(id) else {
            return div().into_any_element();
        };
        let list = if self.chat_search.active() {
            ChatList::Main
        } else {
            self.chats.list()
        };
        let pinned = dialog.pinned(list);
        let unread = dialog.unread;
        let menu_entity = entity.clone();
        let selected_background = crate::theme::dialog_active();
        let is_selected = self.chats.selected() == Some(id);
        let name_fg = if is_selected {
            white()
        } else {
            crate::theme::window_bold_foreground()
        };
        let text_fg = if is_selected {
            white().opacity(0.92)
        } else {
            crate::theme::window_subtext()
        };
        let service_fg = if is_selected {
            white()
        } else {
            crate::theme::window_active_text()
        };
        let date_fg = if is_selected {
            white().opacity(0.88)
        } else {
            crate::theme::window_subtext()
        };
        let sent_fg = if is_selected {
            white()
        } else {
            crate::theme::dialog_sent_icon()
        };
        let date_text = crate::theme::dialog_date(dialog.top_message_date);
        let now_unix = crate::unix_time();
        let is_online = self.chats.is_peer_online(id, now_unix);
        let typing_label = self.chats.typing_label_for(id, now_unix);
        let draft_preview = (!is_selected)
            .then(|| self.drafts.get(&id))
            .flatten()
            .map(|d| d.trim())
            .filter(|d| !d.is_empty());
        let show_checks = dialog.top_message_outgoing && dialog.top_message > 0 && !dialog.is_self;
        let top_read = dialog.outgoing_always_read
            || (dialog.top_message > 0 && dialog.top_message <= dialog.read_outbox_through);
        let chat_type_icon = match dialog.kind {
            ChatKind::Group => Some(TgIcon::DialogChat),
            ChatKind::Channel => Some(TgIcon::DialogChannel),
            ChatKind::Bot => Some(TgIcon::DialogBot),
            ChatKind::User => None,
        };
        let avatar_ring_bg = if is_selected {
            selected_background
        } else {
            cx.theme().sidebar
        };
        let row = div()
            .id(("chat", id as u64))
            .w_full()
            .h(px(DIALOG_ROW_HEIGHT))
            .px(px(10.))
            .py(px(8.))
            .cursor_pointer()
            .flex()
            .items_center()
            .when(is_selected, |row| row.bg(selected_background))
            .when(!is_selected, |row| {
                row.bg(cx.theme().sidebar)
                    .hover(|style| style.bg(crate::theme::window_hover()))
            })
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(self.render_peer_avatar_cached(
                        id,
                        &dialog.title,
                        dialog.is_self,
                        46.,
                        entity.clone(),
                    ))
                    .when(is_online, |wrap| {
                        // Telegram Desktop dialogsOnlineBadgeSize = 10px, stroke = 2px.
                        wrap.child(
                            div()
                                .absolute()
                                .right(px(0.))
                                .bottom(px(1.))
                                .size(px(13.))
                                .rounded_full()
                                .bg(if is_selected {
                                    white()
                                } else {
                                    crate::theme::dialog_online_badge()
                                })
                                .border_2()
                                .border_color(avatar_ring_bg),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .ml(px(12.))
                    .flex()
                    .flex_col()
                    // defaultDialogRow: nameTop 10 and textTop 34 inside the 62 px row.
                    .pt(px(DIALOG_NAME_TOP - 8.))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .h(px(DIALOG_LINE_HEIGHT))
                            .line_height(px(DIALOG_LINE_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when_some(chat_type_icon, |title, icon| {
                                        title.child(icons::render(icon, name_fg))
                                    })
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(name_fg)
                                                    .child(crate::emoji::text_element(
                                                        dialog.title.clone(),
                                                        13.,
                                                    )),
                                            )
                                            .children(peer_badges(
                                                dialog,
                                                &PeerBadgeStyle::dialogs(
                                                    is_selected,
                                                    selected_background,
                                                ),
                                            )),
                                    ),
                            )
                            .when(show_checks || !date_text.is_empty(), |top| {
                                top.child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .when(show_checks, |meta| {
                                            meta.child(icons::render(
                                                if top_read {
                                                    TgIcon::DialogReceived
                                                } else {
                                                    TgIcon::DialogSent
                                                },
                                                sent_fg,
                                            ))
                                        })
                                        .when(!date_text.is_empty(), |meta| {
                                            meta.child(div().text_color(date_fg).child(date_text))
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .mt(px(DIALOG_TEXT_TOP - DIALOG_NAME_TOP - DIALOG_LINE_HEIGHT))
                            .h(px(DIALOG_LINE_HEIGHT))
                            .line_height(px(DIALOG_LINE_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(if let Some(typing) = typing_label {
                                div().flex_1().min_w_0().child(crate::anim::typing_label(
                                    &typing,
                                    service_fg,
                                    ("dialog-typing", id as u64),
                                    cx.reduce_motion(),
                                ))
                            } else if let Some(draft) = draft_preview {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(crate::theme::dialog_draft_fg(is_selected))
                                            .child("Draft: "),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(text_fg)
                                            .child(crate::emoji::text_element(
                                                single_line_preview(draft),
                                                13.,
                                            )),
                                    )
                            } else {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .when_some(
                                        dialog
                                            .top_message_sender
                                            .as_ref()
                                            .filter(|s| !s.is_empty() && !dialog.broadcast),
                                        |preview, sender| {
                                            preview.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .max_w(px(110.))
                                                    .truncate()
                                                    .text_color(service_fg)
                                                    .child(crate::emoji::text_element(
                                                        format!("{sender}: "),
                                                        13.,
                                                    )),
                                            )
                                        },
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(text_fg)
                                            .child(crate::emoji::text_element(
                                                single_line_preview(&dialog.preview),
                                                13.,
                                            )),
                                    )
                            })
                            .when(unread > 0 || dialog.unread_mark, |row| {
                                row.child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .h(px(DIALOG_UNREAD_HEIGHT))
                                        .min_w(px(DIALOG_UNREAD_HEIGHT))
                                        .rounded_full()
                                        .px(px(5.))
                                        .bg(crate::theme::dialog_unread_bg(
                                            dialog.muted_until.is_some(),
                                            is_selected,
                                        ))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(crate::theme::dialog_unread_fg(is_selected))
                                        .when(unread > 0, |badge| badge.child(unread.to_string())),
                                )
                            })
                            .when(pinned && unread == 0 && !dialog.unread_mark, |row| {
                                row.child(icons::render(
                                    TgIcon::DialogPinned,
                                    crate::theme::muted_unread_badge(is_selected),
                                ))
                            }),
                    ),
            )
            .on_click(move |_, window, cx| {
                let _ = entity.update(cx, |app, cx| app.select_chat(id, window, cx));
            });
        if dialog.has_actions(list) {
            div()
                .id(("chat-context", id as u64))
                .child(row)
                .context_menu(move |menu, window, cx| {
                    Self::dialog_menu(menu, &menu_entity, id, list, window, cx)
                })
                .into_any_element()
        } else {
            row.into_any_element()
        }
    }

    fn render_message(
        &self,
        message: &Message,
        previous: Option<&Message>,
        next: Option<&Message>,
        entity: WeakEntity<Self>,
        read_candidate: &Rc<Cell<Option<i64>>>,
        cx: &App,
    ) -> AnyElement {
        let target = message.key();
        if !message.regular && message.card.is_none() {
            return self.service_message(message, entity);
        }
        let theme = cx.theme();
        let menu_entity = entity.clone();
        let selecting = !self.selected_messages.is_empty();
        let selected = self.selected_messages.contains(&target.id);
        let can_select = message.regular && !self.send_pending;
        let dialog = self.chats.row(message.chat);
        let is_group_chat = dialog.is_some_and(|d| !d.broadcast && message.chat < 0);
        let same_day_as_next = next.is_some_and(|n| {
            crate::search_controls::message_date(n.date)
                == crate::search_controls::message_date(message.date)
        });
        let split_by_unread_after = next.is_some_and(|n| {
            self.chats
                .unread_divider()
                .is_some_and(|(anchor, _)| anchor == n.id)
        });
        let continues_next = same_day_as_next
            && !split_by_unread_after
            && next.is_some_and(|n| {
                if message.outgoing {
                    n.outgoing
                        && n.regular
                        && message.regular
                        && n.date.abs_diff(message.date) < 900
                } else {
                    n.continues_author(message)
                }
            });
        let last_in_cluster = !continues_next;
        // `isBubbleAttachedToPrevious`, mirrored from the next-message check.
        let split_by_unread_before = self
            .chats
            .unread_divider()
            .is_some_and(|(anchor, _)| anchor == message.id);
        let attached_to_previous = !split_by_unread_before
            && previous.is_some_and(|p| {
                crate::search_controls::message_date(p.date)
                    == crate::search_controls::message_date(message.date)
                    && if message.outgoing {
                        p.outgoing
                            && p.regular
                            && message.regular
                            && p.date.abs_diff(message.date) < 900
                    } else {
                        message.continues_author(p)
                    }
            });
        let show_group_avatar =
            is_group_chat && message.regular && !message.outgoing && !message.post;

        let bubble_bg = if selected {
            crate::theme::selected_message_background(message.outgoing)
        } else if message.outgoing {
            crate::theme::outgoing_message_background()
        } else {
            crate::theme::incoming_message_background()
        };
        let bubble_shadow = vec![BoxShadow {
            color: if message.outgoing {
                crate::theme::outgoing_message_shadow()
            } else {
                crate::theme::incoming_message_shadow()
            },
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(0.),
            inset: false,
        }];
        let sticker_media = message.media_thumb.as_deref().filter(|t| t.is_sticker);
        let gif_media = message
            .media_thumb
            .as_deref()
            .filter(|t| (t.is_gif || t.is_video) && !t.is_sticker);
        // Telegram Desktop's LargeEmoji: a plain message of one to three emoji is drawn
        // at largeEmojiSize without a bubble.
        let large_emoji = (message.regular
            && !message.dice
            && message.photo.is_none()
            && message.media_thumb.is_none()
            && message.poll.is_none()
            && message.web_page.is_none()
            && message.document.is_none()
            && message.reply.is_none()
            && message.forwarded.is_none()
            && message.entities.iter().all(|entity| {
                matches!(entity.kind, crate::session::TextEntityKind::CustomEmoji(_))
            }))
        .then(|| {
            crate::emoji::isolated_glyphs(&message.text, &custom_emoji_ranges(&message.entities))
        })
        .flatten();
        let round_video = gif_media.filter(|video| video.round_video);
        let frameless_sticker =
            sticker_media.is_some() || large_emoji.is_some() || round_video.is_some();
        let has_photo = message.photo.is_some() || gif_media.is_some();
        let author = self.message_author(message, previous);
        let has_header = author.is_some() || message.forwarded.is_some() || message.reply.is_some();
        let mut bubble = div()
            .id(("message-bubble", target.id as u64))
            .min_w(px(64.))
            .max_w(px(BUBBLE_MAX_WIDTH))
            .when(!frameless_sticker, |b| {
                // Message::countMessageRounding: corners on the sender's side are
                // small where the bubble joins its neighbours; the tail corner of the
                // last bubble is squared later when the tail is drawn.
                b.overflow_hidden()
                    .rounded(px(BUBBLE_RADIUS_LARGE))
                    .when(attached_to_previous && message.outgoing, |b| {
                        b.rounded_tr(px(BUBBLE_RADIUS_SMALL))
                    })
                    .when(attached_to_previous && !message.outgoing, |b| {
                        b.rounded_tl(px(BUBBLE_RADIUS_SMALL))
                    })
                    .when(!last_in_cluster && message.outgoing, |b| {
                        b.rounded_br(px(BUBBLE_RADIUS_SMALL))
                    })
                    .when(!last_in_cluster && !message.outgoing, |b| {
                        b.rounded_bl(px(BUBBLE_RADIUS_SMALL))
                    })
                    .when(!has_photo, |b| b.px(px(11.)).py(px(8.)))
                    .bg(bubble_bg)
                    .shadow(bubble_shadow)
            })
            .when(frameless_sticker, |b| b.gap(px(4.)))
            .when(message.regular && !self.send_pending, |b| {
                let reply_entity = entity.clone();
                b.on_click(move |event, window, cx| {
                    if event.click_count() == 2 {
                        let _ = reply_entity.update(cx, |app, cx| {
                            app.start_reply(target, window, cx);
                        });
                    }
                })
            })
            .flex()
            .flex_col();
        let mut header_children = Vec::new();
        if let Some(author) = author {
            let author_color = message
                .sender
                .map_or_else(crate::theme::window_active_text, |id| {
                    crate::theme::peer_name_color_index(id, message.sender_color)
                });
            // Message::paintFromName: the sender's emoji status or Premium star in
            // the name color at alpha 115.
            let status_color = author_color.opacity(115. / 255.);
            let status = if let Some(doc_id) = message.sender_emoji_status {
                Some(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .w(px(22.))
                        .h(px(MSG_LINE_HEIGHT))
                        .child(div().absolute().left(px(2.)).top(px(-1.)).child(
                            crate::custom_emoji::element(
                                doc_id,
                                20.,
                                status_color,
                                crate::custom_emoji::status_playback(),
                            ),
                        ))
                        .into_any_element(),
                )
            } else {
                message
                    .sender_premium
                    .then(|| icons::render(TgIcon::DialogPremium, status_color))
            };
            let author_owner = menu_entity.clone();
            let name = author.to_owned();
            header_children.push(
                div()
                    .id(("author", target.id as u64))
                    .when_some(message.sender.filter(|_| !selecting), |header, id| {
                        header.cursor_pointer().on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = author_owner
                                .update(cx, |app, cx| app.show_peer_profile(id, name.clone(), cx));
                        })
                    })
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(author_color)
                            .child(crate::emoji::text_element(author.to_owned(), 13.)),
                    )
                    .children(status)
                    .into_any_element(),
            );
        }
        if let Some(forwarded) = &message.forwarded {
            let label = self.forward_sender_name(forwarded).map_or_else(
                || "Forwarded".into(),
                |name| format!("Forwarded from {name}"),
            );
            let fwd_color = if message.outgoing {
                crate::theme::msg_out_service()
            } else {
                crate::theme::window_active_text()
            };
            header_children.push(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fwd_color)
                    .child(crate::emoji::text_element(label, 13.))
                    .into_any_element(),
            );
        }
        if let Some(reply) = &message.reply {
            let quoted = self.chats.message_at(reply.target);
            let quoted_text = reply
                .quote
                .as_deref()
                .or_else(|| quoted.map(|message| message.text.as_str()));
            let quoted_author = quoted.and_then(|m| {
                m.signature
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or(m.sender_name.as_deref())
                    .or_else(|| {
                        m.sender
                            .and_then(|id| self.chats.row(id))
                            .map(|row| row.title.as_str())
                    })
                    .or_else(|| {
                        (!m.outgoing)
                            .then(|| self.chats.title())
                            .filter(|t| !t.is_empty())
                    })
            });
            let reply_accent = if message.outgoing {
                crate::theme::msg_out_reply_bar()
            } else if let Some(sender) = quoted.and_then(|m| m.sender) {
                crate::theme::peer_name_color_index(sender, quoted.and_then(|m| m.sender_color))
            } else if let Some(color) = self.chats.row(reply.target.chat).and_then(|r| r.color) {
                crate::theme::peer_name_color_index(reply.target.chat, Some(color))
            } else {
                theme.ring
            };
            let reply_bg: Hsla = reply_accent.opacity(if crate::theme::is_night_mode() {
                0.16
            } else {
                0.11
            });
            let reference = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .items_start()
                .text_size(px(MSG_FONT_SIZE))
                .line_height(px(MSG_LINE_HEIGHT))
                .when_some(quoted_author, |stack, author| {
                    stack.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(reply_accent)
                            .child(crate::emoji::text_element(author.to_owned(), 13.)),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .truncate()
                        .text_color(crate::theme::window_fg())
                        .child(crate::emoji::text_element(
                            single_line_preview(
                                quoted_text
                                    .filter(|text| !text.is_empty())
                                    .unwrap_or("Reply"),
                            ),
                            13.,
                        )),
                );
            header_children.push(
                div()
                    .min_w_0()
                    .rounded(px(4.))
                    .bg(reply_bg)
                    .border_l(px(2.))
                    .border_color(reply_accent)
                    .my(px(2.))
                    .pl(px(9.))
                    .pr(px(6.))
                    .py(px(2.))
                    .child(
                        if reply.target.chat == message.chat && reply.target.id > 0 {
                            let entity = entity.clone();
                            let original = reply.target;
                            Button::new(("show-reply", message.id as u64))
                                .ghost()
                                .small()
                                .p_0()
                                .h_auto()
                                .min_w_0()
                                .max_w_full()
                                .w_full()
                                .justify_start()
                                .accessibility_label("Show in Chat")
                                .loading(self.chats.history_target() == Some(original))
                                .disabled(
                                    self.chats
                                        .history_target()
                                        .is_some_and(|pending| pending != original),
                                )
                                .tooltip("Show in Chat")
                                .child(reference)
                                .on_click(move |_, _, cx| {
                                    let _ = entity.update(cx, |app, cx| {
                                        app.reveal_message(original, Some(target), cx)
                                    });
                                })
                                .into_any_element()
                        } else {
                            reference.into_any_element()
                        },
                    )
                    .into_any_element(),
            );
        }
        if !header_children.is_empty() {
            if has_photo {
                bubble = bubble.child(
                    div()
                        .px(px(12.))
                        .pt(px(6.))
                        .pb(px(5.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .children(header_children),
                );
            } else {
                bubble = bubble.children(header_children);
            }
        }
        let can_reply = message.regular && !self.send_pending;
        let pin_action = self.message_pin_state(target).map(|(_, pinned)| pinned);
        let can_edit = message.editable && !self.send_pending && !self.file_picker_open;
        let can_delete =
            message.can_delete() && !self.send_pending && self.pending_delete.is_none();
        let can_copy = self.chats.copy_text(target).is_some();
        let link_label = self.chats.link_label(target);
        let can_forward = self.chats.can_save_message(target) && !self.send_pending;
        let album = message.album.is_some();
        let can_save = self.chats.can_save_message(target) && self.pending_save_message.is_none();
        let can_download = !self.file_picker_open
            && self.active_download.is_none()
            && self.downloadable_media(target).is_some();
        let photo_key = message
            .photo
            .as_ref()
            .map(|photo| crate::session::PhotoKey {
                message: target,
                id: photo.id,
            });
        let copy_photo = photo_key.filter(|key| self.can_copy_photo_from_history(*key));
        let can_cancel_download = self
            .active_download
            .as_ref()
            .is_some_and(|download| download.target == target && !download.cancelling);
        let can_show_download = self.saved_document_path(target).is_some();
        let has_file_action =
            can_download || can_cancel_download || can_show_download || copy_photo.is_some();
        let album_members = if album && photo_key.is_some() {
            self.chats.album_members(target)
        } else {
            Vec::new()
        };
        let album_photos: Vec<_> = album_members
            .iter()
            .filter_map(|member| {
                let photo = member.photo.as_deref()?;
                Some((
                    crate::session::PhotoKey {
                        message: member.key(),
                        id: photo.id,
                    },
                    photo,
                ))
            })
            .collect();
        let grouped_album = album_photos.len() > 1;
        let show_checks = message.outgoing && message.regular && !message.post;
        let body = if large_emoji.is_some() {
            ""
        } else if grouped_album {
            album_members
                .iter()
                .find_map(|member| member.copy_text.as_deref().filter(|s| !s.is_empty()))
                .unwrap_or_default()
        } else {
            match (photo_key, &message.photo) {
                (Some(_), Some(_)) => message.copy_text.as_deref().unwrap_or_default(),
                _ => &message.text,
            }
        };
        let photo_only = (photo_key.is_some() || frameless_sticker || gif_media.is_some())
            && body.is_empty()
            && !(message.post && message.signature.is_some());
        let meta_color = if photo_only {
            white()
        } else if message.outgoing {
            crate::theme::msg_out_date()
        } else {
            crate::theme::msg_in_date()
        };
        // Telegram Desktop BottomInfo, left to right: views icon (20) + count + 8,
        // pin (24), "author, edited 12:34" in msgDateFont, send state (24).
        let date_text = {
            let mut text = String::new();
            if let Some(signature) = message.signature.as_deref().filter(|_| message.post) {
                text.push_str(signature);
                text.push_str(", ");
            }
            if message.edited {
                text.push_str("edited ");
            }
            text.push_str(&crate::theme::message_time(message.date));
            text
        };
        let views_text = message.views.map(crate::theme::format_views);
        let status_spacer = message_info_spacer(
            views_text.as_deref(),
            message.pinned,
            &date_text,
            show_checks,
        );
        let status_row = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_end()
            .h(px(MSG_DATE_HEIGHT))
            .text_size(px(MSG_DATE_FONT_SIZE))
            .line_height(px(MSG_DATE_HEIGHT))
            .whitespace_nowrap()
            .text_color(meta_color)
            .when_some(views_text, |status, views| {
                status
                    .child(
                        div()
                            .w(px(HISTORY_VIEWS_WIDTH))
                            .flex()
                            .items_center()
                            .child(icons::render(TgIcon::HistoryViews, meta_color)),
                    )
                    .child(views)
                    .child(div().w(px(HISTORY_VIEWS_SPACE)))
            })
            .when(message.pinned, |status| {
                status.child(
                    div()
                        .w(px(HISTORY_PIN_WIDTH))
                        .flex()
                        .items_center()
                        .child(icons::render(TgIcon::HistoryPin, meta_color)),
                )
            })
            .child(date_text)
            .when(show_checks, |status| {
                let is_read = self.chats.outgoing_read(target);
                let (icon, label) = if is_read {
                    (TgIcon::HistoryReceived, "Read")
                } else {
                    (TgIcon::HistorySent, "Sent")
                };
                let check_color = if photo_only {
                    white()
                } else {
                    crate::theme::outgoing_check()
                };
                // historySendStatePosition (-17, -19) plus the icon offset (2, 4).
                status.child(
                    div()
                        .id(("send-status", target.id as u64))
                        .w(px(HISTORY_SEND_STATE_SPACE))
                        .pl(px(HISTORY_SEND_STATE_SPACE - 15.))
                        .flex()
                        .items_center()
                        .tooltip(move |_, cx| cx.new(|_| Tooltip::new(label)).into())
                        .child(icons::render(icon, check_color)),
                )
            });
        let inline_status_row = status_row.into_any_element();
        // Telegram Desktop moves the bottom info of a text message with reactions
        // to the end of the reactions strip (`Message::refreshInfoSkipBlock`).
        let mut reactions_status: Option<AnyElement> = None;
        let has_reactions = !message.reactions.is_empty();
        let frameless_art = if let Some(video) = round_video {
            let open = menu_entity.clone();
            Some(
                div()
                    .id(("round-video", target.id as u64))
                    .relative()
                    .cursor_pointer()
                    .child(self.render_media_thumb_box(video, 240., 240., entity.clone()))
                    .child(
                        div()
                            .absolute()
                            .left(px(4.))
                            .bottom(px(4.))
                            .rounded_full()
                            .bg(crate::theme::msg_service_bg())
                            .text_color(white())
                            .text_size(px(12.))
                            .px(px(7.))
                            .py(px(2.))
                            .child(format_media_duration(video.duration)),
                    )
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        let _ = open.update(cx, |app, cx| app.open_media(target, window, cx));
                    })
                    .into_any_element(),
            )
        } else if let Some(emoji) = &large_emoji {
            Some(crate::emoji::large_row(emoji, crate::theme::window_fg()))
        } else {
            sticker_media
                .map(|sticker| self.render_media_thumb_box(sticker, 200., 200., entity.clone()))
        };
        if let Some(art) = frameless_art {
            // Frameless Telegram Desktop sticker or large emoji (UnwrappedMedia): the
            // translucent info pill sits right of incoming media and over the bottom-right
            // corner of outgoing media (`calculateFullRight`).
            let pill = div()
                .flex_shrink_0()
                .rounded_full()
                .px(px(7.))
                .py(px(2.))
                .bg(crate::theme::msg_service_bg())
                .child(inline_status_row);
            bubble = bubble.child(if message.outgoing {
                div()
                    .relative()
                    .child(art)
                    .child(div().absolute().right(px(4.)).bottom(px(4.)).child(pill))
            } else {
                div()
                    .flex()
                    .items_end()
                    .gap(px(MSG_DATE_IMG_DELTA))
                    .child(art)
                    .child(pill)
            });
        } else if let Some(gif) = gif_media {
            let preview = self.render_media_thumb_box(gif, 320., 260., entity.clone());
            let open_entity = menu_entity.clone();
            // Videos show Telegram Desktop's dark duration badge (msgDateImgBg with
            // msgDateImgPadding) and a centered 44 px play button; GIFs show "GIF".
            let badge = if gif.is_video {
                format_media_duration(gif.duration)
            } else {
                "GIF".to_owned()
            };
            let media_box = div()
                .id(("media-open", target.id as u64))
                .relative()
                .overflow_hidden()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = open_entity.update(cx, |app, cx| app.open_media(target, window, cx));
                })
                .rounded_tl(px(if !has_header { 12. } else { 0. }))
                .rounded_tr(px(if !has_header { 12. } else { 0. }))
                .rounded_bl(px(if body.is_empty() && !has_reactions {
                    12.
                } else {
                    0.
                }))
                .rounded_br(px(if body.is_empty() && !has_reactions {
                    12.
                } else {
                    0.
                }))
                .child(preview)
                .child(
                    div()
                        .absolute()
                        .left(px(MSG_DATE_IMG_DELTA + 2.))
                        .top(px(MSG_DATE_IMG_DELTA + 2.))
                        .rounded(px(BUBBLE_RADIUS_SMALL))
                        .px(px(MSG_DATE_IMG_PADDING_X - 2.))
                        .py(px(MSG_DATE_IMG_PADDING_Y))
                        .bg(rgba(0x00_00_00_54))
                        .text_color(white())
                        .child(badge),
                )
                .when(gif.is_video, |media| {
                    media.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .size(px(44.))
                                    .rounded_full()
                                    .bg(rgba(0x00_00_00_66))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icons::render(TgIcon::HistoryFilePlay, white())),
                            ),
                    )
                });
            if photo_only {
                bubble = bubble.child(
                    media_box.child(
                        div()
                            .absolute()
                            .right(px(MSG_DATE_IMG_DELTA))
                            .bottom(px(MSG_DATE_IMG_DELTA))
                            .rounded(px(BUBBLE_RADIUS_SMALL))
                            .px(px(MSG_DATE_IMG_PADDING_X))
                            .py(px(MSG_DATE_IMG_PADDING_Y))
                            .bg(rgba(0x00_00_00_54))
                            .child(inline_status_row),
                    ),
                );
            } else {
                bubble =
                    bubble
                        .child(media_box)
                        .child(div().px(px(11.)).pt(px(7.)).pb(px(8.)).child(
                            inline_text_with_timestamp(
                                target,
                                body,
                                &message.entities,
                                self.revealed_spoilers.contains(&target),
                                message.outgoing,
                                inline_status_row,
                                &status_spacer,
                                menu_entity.clone(),
                            ),
                        ));
            }
        } else if let Some(card) = message.card.as_deref() {
            bubble = bubble.child(self.message_card(message, card, menu_entity.clone()));
            if let Some(caption) = message.copy_text.as_deref().filter(|s| !s.is_empty()) {
                bubble = bubble.child(inline_text_with_timestamp(
                    target,
                    caption,
                    &message.entities,
                    self.revealed_spoilers.contains(&target),
                    message.outgoing,
                    inline_status_row,
                    &status_spacer,
                    menu_entity.clone(),
                ));
            } else if has_reactions {
                reactions_status = Some(inline_status_row);
            } else if !matches!(card, crate::session::MessageCard::Call { .. }) {
                bubble = bubble.child(inline_status_row);
            }
        } else if let Some(poll) = message.poll.as_deref() {
            // Interactive Telegram Desktop Poll card.
            let voted = poll.closed || (poll.has_voted() && !poll.hide_results);
            let pending = self.pending_votes.contains(&poll.id);
            let choices = self.poll_choices.get(&poll.id);
            let poll_kind = match (poll.closed, poll.quiz, poll.public) {
                (true, _, _) => "Final results",
                (_, true, true) => "Quiz",
                (_, true, false) => "Anonymous Quiz",
                (_, false, true) => "Poll",
                (_, false, false) => "Anonymous Poll",
            };
            let percentages = poll.percentages();
            let max_votes = poll
                .options
                .iter()
                .map(|o| o.voters)
                .max()
                .unwrap_or(1)
                .max(1);
            let accent = if message.outgoing && !crate::theme::is_night_mode() {
                crate::theme::msg_out_service()
            } else {
                crate::theme::window_active()
            };
            let mut card = div()
                .w(px(300.))
                .max_w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(crate::theme::window_fg())
                        .child(crate::emoji::text_element(poll.question.clone(), 14.)),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(crate::theme::window_subtext())
                        .child(poll_kind),
                );
            for (idx, option) in poll.options.iter().enumerate() {
                let pct = percentages[idx];
                let checked = option.chosen || choices.is_some_and(|s| s.contains(&option.bytes));
                let can_vote = !pending && !poll.has_voted() && !poll.closed && !selecting;
                let vote_entity = menu_entity.clone();
                let opt_bytes = option.bytes.clone();
                card = card.child(
                    div()
                        .id(("poll-opt", ((target.id as u64) << 8) ^ (idx as u64)))
                        .w_full()
                        .rounded(px(6.))
                        .px(px(6.))
                        .py(px(5.))
                        .when(can_vote, |el| {
                            el.cursor_pointer()
                                .hover(|s| s.bg(accent.opacity(0.10)))
                                .on_click(move |_, _, cx| {
                                    let _ = vote_entity.update(cx, |app, cx| {
                                        app.vote_poll(target, Some(opt_bytes.clone()), cx);
                                    });
                                })
                        })
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(if voted {
                                    div()
                                        .w(px(32.))
                                        .flex_shrink_0()
                                        .text_right()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if option.chosen {
                                            accent
                                        } else {
                                            crate::theme::window_subtext()
                                        })
                                        .child(format!("{pct}%"))
                                        .into_any_element()
                                } else {
                                    div()
                                        .size(px(16.))
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .border_2()
                                        .border_color(accent.opacity(0.7))
                                        .when(checked, |dot| {
                                            dot.bg(accent)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icons::render_sized(
                                                    TgIcon::DialogVerifiedCheck,
                                                    10.,
                                                    white(),
                                                ))
                                        })
                                        .into_any_element()
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(13.))
                                        .font_weight(if option.chosen {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(crate::theme::window_fg())
                                        .child(crate::emoji::text_element(
                                            option.text.clone(),
                                            13.,
                                        )),
                                ),
                        )
                        .when(voted, |opt_row| {
                            opt_row.child(
                                div()
                                    .ml(px(40.))
                                    .h(px(4.))
                                    .rounded_full()
                                    .bg(accent.opacity(0.16))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(
                                                (option.voters as f32 / max_votes as f32).max(0.03),
                                            ))
                                            .rounded_full()
                                            .bg(accent),
                                    ),
                            )
                        }),
                );
            }
            if poll.multiple && !poll.closed && !poll.has_voted() {
                let owner = menu_entity.clone();
                card = card.child(
                    Button::new(("submit-poll", target.id as u64))
                        .ghost()
                        .w_full()
                        .h(px(36.))
                        .loading(pending)
                        .disabled(pending || selecting || choices.is_none_or(|s| s.is_empty()))
                        .child(
                            div()
                                .text_color(accent)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Vote"),
                        )
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |app, cx| app.vote_poll(target, None, cx));
                        }),
                );
            }
            let votes_text = if poll.hide_results && !poll.closed && poll.has_voted() {
                "Results will appear after the poll ends.".to_owned()
            } else if poll.quiz {
                match poll.total_voters {
                    0 => "No answers".into(),
                    1 => "1 answer".into(),
                    n => format!("{n} answers"),
                }
            } else {
                match poll.total_voters {
                    0 => "No votes".to_owned(),
                    1 => "1 vote".to_owned(),
                    n => format!("{n} votes"),
                }
            };
            card = card.child(
                div()
                    .pt(px(2.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(crate::theme::window_subtext())
                            .child(votes_text),
                    )
                    .child(inline_status_row),
            );
            bubble = bubble.child(card);
        } else if let Some(doc) = &message.document {
            // Telegram Desktop msgFileLayout attachment card (44px circle + filename + size).
            let circle_bg = if message.outgoing && !crate::theme::is_night_mode() {
                rgb(0x5f_be67).into()
            } else {
                crate::theme::window_active()
            };
            let icon = if doc.is_audio || doc.is_video {
                TgIcon::HistoryFilePlay
            } else if can_show_download {
                TgIcon::HistoryFileDoc
            } else {
                TgIcon::HistoryFileDownload
            };
            let size_label = if doc.size >= 1024 * 1024 {
                format!("{:.1} MB", doc.size as f64 / (1024.0 * 1024.0))
            } else if doc.size >= 1024 {
                format!("{:.1} KB", doc.size as f64 / 1024.0)
            } else {
                format!("{} B", doc.size)
            };
            let size_label = doc.audio.as_ref().map_or_else(
                || size_label.clone(),
                |audio| {
                    let duration = format_media_duration(audio.duration);
                    if audio.waveform.is_some() {
                        duration
                    } else {
                        format!("{duration} · {size_label}")
                    }
                },
            );
            let doc_entity = menu_entity.clone();
            let can_click_doc = can_download || can_show_download;
            let file_card = div()
                .id(("doc-card", target.id as u64))
                .min_w(px(246.))
                .flex()
                .items_center()
                .gap(px(11.))
                .when(can_click_doc, |card| {
                    card.cursor_pointer().on_click(move |_, window, cx| {
                        let _ = doc_entity.update(cx, |app, cx| app.open_media(target, window, cx));
                    })
                })
                .child(
                    div()
                        .size(px(44.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(circle_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::render(icon, white())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            if let Some(samples) =
                                doc.audio.as_ref().and_then(|a| a.waveform.clone())
                            {
                                crate::message_cards::waveform(samples, message.outgoing, selected)
                            } else {
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(crate::theme::window_fg())
                                    .child(
                                        doc.audio
                                            .as_ref()
                                            .and_then(|a| a.title.clone())
                                            .unwrap_or_else(|| doc.name.clone()),
                                    )
                                    .into_any_element()
                            },
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(meta_color)
                                .child(if can_show_download {
                                    format!("{size_label} · Saved")
                                } else {
                                    size_label
                                }),
                        ),
                );
            bubble = bubble.child(file_card);
            let caption = message.copy_text.as_deref().unwrap_or_default();
            if !caption.is_empty() {
                let spoiler_revealed = self.revealed_spoilers.contains(&target);
                bubble = bubble.child(inline_text_with_timestamp(
                    target,
                    caption,
                    &message.entities,
                    spoiler_revealed,
                    message.outgoing,
                    inline_status_row,
                    &status_spacer,
                    menu_entity.clone(),
                ));
            } else {
                bubble = bubble.child(inline_status_row);
            }
        } else if photo_only {
            if grouped_album {
                let grid =
                    self.render_album_grid(&album_photos, entity, !has_header, !has_reactions, cx);
                bubble = bubble.child(
                    div().relative().child(grid).child(
                        div()
                            .absolute()
                            .right(px(MSG_DATE_IMG_DELTA))
                            .bottom(px(MSG_DATE_IMG_DELTA))
                            .rounded(px(BUBBLE_RADIUS_SMALL))
                            .px(px(MSG_DATE_IMG_PADDING_X))
                            .py(px(MSG_DATE_IMG_PADDING_Y))
                            .bg(rgba(0x00_00_00_54))
                            .child(inline_status_row),
                    ),
                );
            } else if let (Some(key), Some(photo)) = (photo_key, &message.photo) {
                let tile = self.render_photo(key, photo, entity, !has_header, !has_reactions, cx);
                bubble = bubble.child(
                    div().relative().child(tile).child(
                        div()
                            .absolute()
                            .right(px(MSG_DATE_IMG_DELTA))
                            .bottom(px(MSG_DATE_IMG_DELTA))
                            .rounded(px(BUBBLE_RADIUS_SMALL))
                            .px(px(MSG_DATE_IMG_PADDING_X))
                            .py(px(MSG_DATE_IMG_PADDING_Y))
                            .bg(rgba(0x00_00_00_54))
                            .child(inline_status_row),
                    ),
                );
            }
        } else {
            if grouped_album {
                bubble = bubble.child(self.render_album_grid(
                    &album_photos,
                    entity,
                    !has_header,
                    body.is_empty() && !has_reactions,
                    cx,
                ));
            } else if let (Some(key), Some(photo)) = (photo_key, &message.photo) {
                bubble = bubble.child(self.render_photo(
                    key,
                    photo,
                    entity,
                    !has_header,
                    body.is_empty() && !has_reactions,
                    cx,
                ));
            }
            if !body.is_empty() {
                let spoiler_revealed = self.revealed_spoilers.contains(&target);
                let (text_status, text_spacer) = if has_reactions {
                    reactions_status = Some(inline_status_row);
                    (div().into_any_element(), "")
                } else {
                    (inline_status_row, status_spacer.as_str())
                };
                let time_block = inline_text_with_timestamp(
                    target,
                    body,
                    &message.entities,
                    spoiler_revealed,
                    message.outgoing,
                    text_status,
                    text_spacer,
                    menu_entity.clone(),
                );
                if has_photo {
                    bubble =
                        bubble.child(div().px(px(11.)).pt(px(7.)).pb(px(8.)).child(time_block));
                } else {
                    bubble = bubble.child(time_block);
                }
            } else if has_photo {
                bubble = bubble.child(
                    div()
                        .px(px(12.))
                        .pt(px(4.))
                        .pb(px(6.))
                        .child(inline_status_row),
                );
            } else {
                bubble = bubble.child(inline_status_row);
            }
        }
        if let Some(web_page) = message.web_page.as_deref() {
            let accent = if message.outgoing && !crate::theme::is_night_mode() {
                crate::theme::msg_out_reply_bar()
            } else {
                crate::theme::window_active()
            };
            let url = web_page.url.clone();
            bubble = bubble.child(
                div()
                    .id(("web-page", target.id as u64))
                    .mt(px(4.))
                    .min_w_0()
                    .rounded(px(5.))
                    .bg(accent.opacity(if crate::theme::is_night_mode() {
                        0.15
                    } else {
                        0.09
                    }))
                    .border_l(px(2.))
                    .border_color(accent)
                    .px(px(9.))
                    .py(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(accent.opacity(0.20)))
                    .on_click(move |_, _, cx| {
                        cx.open_url(&url);
                    })
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .when_some(web_page.site_name.clone(), |card, site| {
                        card.child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(accent)
                                .child(site),
                        )
                    })
                    .when_some(web_page.title.clone(), |card, title| {
                        card.child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(crate::theme::window_fg())
                                .child(crate::emoji::text_element(title, 13.)),
                        )
                    })
                    .when_some(web_page.description.clone(), |card, desc| {
                        let clipped: String = desc.chars().take(180).collect();
                        card.child(div().text_color(crate::theme::window_fg()).child(clipped))
                    }),
            );
        }
        if has_reactions {
            bubble = bubble.child(render_reaction_pills(
                target,
                &message.reactions,
                message.outgoing,
                has_photo,
                reactions_status,
                menu_entity.clone(),
            ));
        }
        let keyboard = match message.keyboard.as_deref() {
            Some(crate::session::BotKeyboard::Inline(rows)) => {
                let width = if body.is_empty() {
                    0.
                } else {
                    crate::bots::keyboard_width(rows, cx).min(BUBBLE_MAX_WIDTH)
                };
                Some((
                    width,
                    self.bot_buttons(target, rows, true, menu_entity.clone(), cx),
                ))
            }
            _ => None,
        };
        let row = div()
            .id(SharedString::from(format!(
                "message-{}-{}",
                target.chat, target.id
            )))
            .relative()
            .w_full()
            .pb(px(if last_in_cluster { 6. } else { 2. }))
            .flex()
            .items_end()
            .gap(px(8.))
            .when(selected, |row| row.bg(crate::theme::message_highlight()))
            .when(message.outgoing, |row| row.justify_end())
            .when_some(
                self.chats.row(target.chat).filter(|dialog| {
                    self.can_read_visible_history()
                        && message.regular
                        && !message.outgoing
                        && target.id > i64::from(dialog.read_inbox_through)
                }),
                |row, dialog| {
                    let broadcast = dialog.broadcast;
                    let candidate = Rc::clone(read_candidate);
                    let owner = menu_entity.clone();
                    row.child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, cx| {
                                if !window.is_window_active()
                                    || !unread_visible(
                                        bounds,
                                        window.content_mask().bounds,
                                        broadcast,
                                    )
                                {
                                    return;
                                }
                                let previous = candidate.get();
                                candidate
                                    .set(Some(previous.map_or(target.id, |id| id.max(target.id))));
                                if previous.is_none() {
                                    window.defer(cx, move |window, cx| {
                                        if let Some(id) = candidate.take() {
                                            let _ = owner.update(cx, |app, cx| {
                                                app.read_visible_history(
                                                    MessageKey { id, ..target },
                                                    window,
                                                    cx,
                                                );
                                            });
                                        }
                                    });
                                }
                            },
                        )
                        .absolute()
                        .inset_0()
                        .bottom_2(),
                    )
                },
            )
            .when(selecting && message.regular, |row| {
                let owner = menu_entity.clone();
                row.child(
                    Checkbox::new(("selected-message", target.id as u64))
                        .accessibility_label(format!("Select message {}", target.id))
                        .checked(selected)
                        .disabled(
                            !can_select
                                || (!selected
                                    && self.selected_messages.len()
                                        >= crate::session::MAX_SELECTED_MESSAGES),
                        )
                        .on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |app, cx| {
                                app.toggle_message_selection(target, window, cx)
                            });
                        }),
                )
            })
            .when(show_group_avatar, |row| {
                if last_in_cluster {
                    let sender_id = message.sender.unwrap_or(message.chat);
                    let sender_title = message
                        .sender_name
                        .as_deref()
                        .or(message.signature.as_deref())
                        .or_else(|| {
                            message
                                .sender
                                .and_then(|id| self.chats.row(id))
                                .map(|r| r.title.as_str())
                        })
                        .unwrap_or("?");
                    let owner = menu_entity.clone();
                    let name = sender_title.to_owned();
                    row.child(
                        div()
                            .id(("sender-photo", target.id as u64))
                            .flex_shrink_0()
                            .when(!selecting, |avatar| {
                                avatar.cursor_pointer().on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let _ = owner.update(cx, |app, cx| {
                                        app.show_peer_profile(sender_id, name.clone(), cx)
                                    });
                                })
                            })
                            .child(self.render_peer_avatar_cached(
                                sender_id,
                                sender_title,
                                false,
                                MSG_PHOTO_SIZE,
                                menu_entity.clone(),
                            )),
                    )
                } else {
                    row.child(div().w(px(MSG_PHOTO_SIZE)).flex_shrink_0())
                }
            })
            .child({
                let is_regular = message.regular;
                let retract_poll = message
                    .poll
                    .as_deref()
                    .filter(|poll| poll.can_retract() && !self.pending_votes.contains(&poll.id))
                    .map(|poll| poll.id);
                let show_tail = last_in_cluster && !photo_only && !frameless_sticker;
                // Message bubble `Corner::Tail`: the tail side keeps a square corner
                // so the tail joins the bubble edge.
                let bubble = match (show_tail, message.outgoing) {
                    (true, true) => bubble.rounded_br(px(0.)),
                    (true, false) => bubble.rounded_bl(px(0.)),
                    (false, _) => bubble,
                };
                let bubble = bubble.when(keyboard.is_some() && show_tail, |b| b.flex_grow(1.));
                let bubble_body = if can_reply
                    || can_edit
                    || can_delete
                    || can_copy
                    || can_forward
                    || can_save
                    || can_select
                    || is_regular
                    || pin_action.is_some()
                    || has_file_action
                    || link_label.is_some()
                {
                    bubble
                        .context_menu(move |mut menu, window, cx| {
                            if is_regular {
                                let entity = menu_entity.clone();
                                menu = menu.submenu("React", window, cx, move |mut sub, _, _| {
                                    for emoji in ["👍", "❤️", "🔥", "🎉", "👏", "😁", "😢", "🙏"]
                                    {
                                        let owner = entity.clone();
                                        let label = emoji.to_owned();
                                        sub = sub.item(PopupMenuItem::new(label).on_click(
                                            move |_, _, cx| {
                                                let _ = owner.update(cx, |app, cx| {
                                                    app.send_reaction(
                                                        target,
                                                        Some(crate::session::ReactionId::Emoji(
                                                            emoji.to_owned(),
                                                        )),
                                                        cx,
                                                    );
                                                });
                                            },
                                        ));
                                    }
                                    sub
                                });
                            }
                            if can_reply {
                                let entity = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Reply").on_click(
                                    move |_, window, cx| {
                                        let _ = entity.update(cx, |app, cx| {
                                            app.start_reply(target, window, cx)
                                        });
                                    },
                                ));
                            }
                            if can_edit {
                                let entity = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Edit").on_click(
                                    move |_, window, cx| {
                                        let _ = entity.update(cx, |app, cx| {
                                            app.start_edit(target, window, cx)
                                        });
                                    },
                                ));
                            }
                            if let Some(poll_id) = retract_poll {
                                let entity = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Retract vote").on_click(
                                    move |_, _, cx| {
                                        let _ = entity.update(cx, |app, cx| {
                                            app.retract_vote(target, poll_id, cx)
                                        });
                                    },
                                ));
                            }
                            if let Some(pinned) = pin_action {
                                let entity = menu_entity.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(if pinned { "Unpin…" } else { "Pin…" })
                                        .on_click(move |_, window, cx| {
                                            let _ = entity.update(cx, |app, cx| {
                                                app.confirm_message_pin(target, window, cx)
                                            });
                                        }),
                                );
                            }
                            if can_copy {
                                let entity = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Copy Text").on_click(
                                    move |_, _, cx| {
                                        let _ = entity.update(cx, |app, cx| {
                                            app.copy_message_text(target, cx)
                                        });
                                    },
                                ));
                            }
                            if let Some(label) = link_label {
                                let entity = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new(label).on_click(
                                    move |_, window, cx| {
                                        let private = window.modifiers().control;
                                        let _ = entity.update(cx, |app, cx| {
                                            app.copy_message_link(target, private, window, cx);
                                        });
                                    },
                                ));
                            }
                            if can_forward {
                                let owner = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Forward").on_click(
                                    move |_, window, cx| {
                                        let owner = owner.clone();
                                        window.defer(cx, move |window, cx| {
                                            let _ = owner.update(cx, |app, cx| {
                                                app.open_forward_picker(vec![target], window, cx);
                                            });
                                        });
                                    },
                                ));
                            }
                            if album
                                && can_forward
                                && menu_entity.upgrade().is_some_and(|entity| {
                                    let app = entity.read(cx);
                                    let members = app.chats.album_members(target);
                                    members.len() > 1
                                        && members
                                            .iter()
                                            .all(|member| app.chats.can_save_message(member.key()))
                                })
                            {
                                let owner = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Forward Album").on_click(
                                    move |_, window, cx| {
                                        let owner = owner.clone();
                                        window.defer(cx, move |window, cx| {
                                            let _ = owner.update(cx, |app, cx| {
                                                let targets: Vec<_> = app
                                                    .chats
                                                    .album_members(target)
                                                    .into_iter()
                                                    .map(Message::key)
                                                    .collect();
                                                if targets.len() > 1 {
                                                    app.open_forward_picker(targets, window, cx);
                                                }
                                            });
                                        });
                                    },
                                ));
                            }
                            if can_save {
                                let entity = menu_entity.clone();
                                menu = menu.item(
                                    PopupMenuItem::new("Forward to Saved Messages").on_click(
                                        move |_, _, cx| {
                                            let _ = entity
                                                .update(cx, |app, cx| app.save_message(target, cx));
                                        },
                                    ),
                                );
                            }
                            if can_cancel_download {
                                let entity = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Cancel Download").on_click(
                                    move |_, _, cx| {
                                        let _ = entity
                                            .update(cx, |app, cx| app.cancel_download(target, cx));
                                    },
                                ));
                            }
                            if can_show_download {
                                let entity = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Show in Folder").on_click(
                                    move |_, _, cx| {
                                        let _ = entity.update(cx, |app, cx| {
                                            app.show_saved_document(target, cx)
                                        });
                                    },
                                ));
                            }
                            if can_download {
                                let entity = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Save As…").on_click(
                                    move |_, _, cx| {
                                        let _ = entity
                                            .update(cx, |app, cx| app.save_media_as(target, cx));
                                    },
                                ));
                            }
                            if let Some(key) = copy_photo {
                                let entity = menu_entity.clone();
                                menu = menu.item(PopupMenuItem::new("Copy Image").on_click(
                                    move |_, _, cx| {
                                        let _ =
                                            entity.update(cx, |app, cx| app.copy_photo(key, cx));
                                    },
                                ));
                            }
                            if can_delete {
                                let entity = menu_entity.clone();
                                if can_reply
                                    || can_edit
                                    || can_copy
                                    || can_forward
                                    || can_save
                                    || pin_action.is_some()
                                    || has_file_action
                                    || link_label.is_some()
                                {
                                    menu = menu.separator();
                                }
                                menu = menu.item(PopupMenuItem::new("Delete").on_click(
                                    move |_, window, cx| {
                                        let _ = entity.update(cx, |app, cx| {
                                            app.confirm_message_deletion(target, window, cx);
                                        });
                                    },
                                ));
                            }
                            if can_select {
                                let owner = menu_entity.clone();
                                menu = menu.separator().item(
                                    PopupMenuItem::new(if selected {
                                        "Deselect"
                                    } else {
                                        "Select"
                                    })
                                    .on_click(
                                        move |_, window, cx| {
                                            let owner = owner.clone();
                                            window.defer(cx, move |window, cx| {
                                                let _ = owner.update(cx, |app, cx| {
                                                    app.toggle_message_selection(target, window, cx)
                                                });
                                            });
                                        },
                                    ),
                                );
                            }
                            menu
                        })
                        .into_any_element()
                } else {
                    bubble.into_any_element()
                };
                let body = if show_tail {
                    // PaintBubble draws the tail and its 1 px shadow below the bubble edge.
                    let tail_shadow = if message.outgoing {
                        crate::theme::outgoing_message_shadow()
                    } else {
                        crate::theme::incoming_message_shadow()
                    };
                    let (icon, outgoing) = if message.outgoing {
                        (TgIcon::BubbleTailRight, true)
                    } else {
                        (TgIcon::BubbleTailLeft, false)
                    };
                    let tail = |color: Hsla, bottom: f32| {
                        let tail = div().absolute().bottom(px(bottom));
                        if outgoing {
                            tail.right(px(-6.))
                        } else {
                            tail.left(px(-6.))
                        }
                        .child(icons::render(icon, color))
                    };
                    div()
                        .relative()
                        .flex()
                        .items_end()
                        .child(tail(tail_shadow, -1.))
                        .child(tail(bubble_bg, 0.))
                        .child(bubble_body)
                        .into_any_element()
                } else {
                    bubble_body
                };
                if let Some((width, keys)) = keyboard {
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .max_w(px(BUBBLE_MAX_WIDTH))
                        .child(div().w(px(width)).max_w_full().h(px(0.)))
                        .child(body)
                        .child(keys)
                        .into_any_element()
                } else {
                    body
                }
            });
        if self.history_highlight == Some(target) {
            if cx.reduce_motion() {
                return row.bg(crate::theme::message_highlight()).into_any_element();
            }
            let peak =
                MESSAGE_HIGHLIGHT_FADE_IN.as_secs_f32() / MESSAGE_HIGHLIGHT_DURATION.as_secs_f32();
            row.with_animation(
                ("message-highlight", self.history_highlight_sequence),
                Animation::new(MESSAGE_HIGHLIGHT_DURATION),
                move |row, progress| {
                    let opacity = (progress / peak).min((1. - progress) / (1. - peak));
                    row.bg(crate::theme::message_highlight().opacity(opacity))
                },
            )
            .into_any_element()
        } else {
            row.into_any_element()
        }
    }

    fn message_author<'a>(
        &'a self,
        message: &'a Message,
        previous: Option<&Message>,
    ) -> Option<&'a str> {
        let dialog = self.chats.row(message.chat)?;
        if !message.regular
            || message.outgoing
            || message.post
            || message.chat > 0
            || dialog.broadcast
        {
            return None;
        }
        if previous.is_some_and(|previous| {
            message.continues_author(previous)
                && crate::search_controls::message_date(previous.date)
                    == crate::search_controls::message_date(message.date)
        }) && self
            .chats
            .unread_divider()
            .is_none_or(|(anchor, _)| anchor != message.id)
        {
            return None;
        }
        message
            .signature
            .as_deref()
            .filter(|name| !name.is_empty())
            .or(message.sender_name.as_deref())
            .or_else(|| {
                message
                    .sender
                    .and_then(|id| self.chats.row(id))
                    .map(|row| row.title.as_str())
            })
    }

    pub(crate) fn confirm_message_deletion(
        &self,
        target: MessageKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let channel = is_channel_chat(target.chat);
        let checkbox_label = self
            .chats
            .revoke_peer(target, unix_time())
            .map(|peer| match peer {
                RevokePeer::User { first_name } if !first_name.trim().is_empty() => {
                    format!("Also delete for {first_name}")
                }
                _ => "Delete for everyone".to_owned(),
            });
        let revoke = Rc::new(Cell::new(channel || checkbox_label.is_some()));
        let entity = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            let selected_scope = revoke.clone();
            let alert = alert
                .confirm()
                .centered()
                .width(px(DELETE_DIALOG_WIDTH))
                .title("Delete this message")
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("Cancel")
                .on_ok(move |_, _, cx| {
                    let scope = if selected_scope.get() {
                        DeleteScope::Everyone
                    } else {
                        DeleteScope::OnlyForMe
                    };
                    let _ = entity.update(cx, |app, cx| app.delete_message(target, scope, cx));
                    true
                });
            if let Some(label) = &checkbox_label {
                let selected_scope = revoke.clone();
                alert.child(
                    Checkbox::new("delete-for-everyone")
                        .label(label.clone())
                        .checked(revoke.get())
                        .on_change(move |checked, window, _| {
                            selected_scope.set(*checked);
                            window.refresh();
                        }),
                )
            } else {
                alert.description(if channel {
                    "This will delete it for everyone in this chat."
                } else {
                    "This will delete it just for you."
                })
            }
        });
    }

    fn confirm_message_pin(&self, target: MessageKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some((peer, pinned)) = self.message_pin_state(target) else {
            return;
        };
        let peer = peer.clone();
        let older = self
            .pinned_messages
            .items()
            .first()
            .is_some_and(|item| item.key.id > target.id);
        let option = if pinned {
            None
        } else {
            match &peer {
                MessagePinPeer::Private(name) => Some((format!("Also pin for {name}"), false)),
                MessagePinPeer::Group if !older => Some(("Notify all members".to_owned(), true)),
                _ => None,
            }
        };
        let selected = Rc::new(Cell::new(
            option.as_ref().is_some_and(|(_, checked)| *checked),
        ));
        let entity = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let entity = entity.clone();
            let selected_option = selected.clone();
            let private = matches!(peer, MessagePinPeer::Private(_));
            let notify = !private && option.is_some();
            let alert = alert
                .confirm()
                .centered()
                .width(px(DELETE_DIALOG_WIDTH))
                .title(if pinned {
                    "Unpin this message?"
                } else if older {
                    "Pin this older message?"
                } else if matches!(peer, MessagePinPeer::Group) {
                    "Pin this message in the group?"
                } else {
                    "Pin this message?"
                })
                .ok_text(if pinned { "Unpin" } else { "Pin" })
                .cancel_text("Cancel")
                .on_ok(move |_, _, cx| {
                    let change = if pinned {
                        MessagePinChange::Unpin
                    } else {
                        MessagePinChange::Pin {
                            one_sided: private && !selected_option.get(),
                            silent: notify && !selected_option.get(),
                        }
                    };
                    let _ = entity.update(cx, |app, cx| app.change_message_pin(target, change, cx));
                    true
                });
            let alert = if !pinned && older {
                alert.description("This leaves the more recent message pinned.")
            } else {
                alert
            };
            if let Some((label, _)) = &option {
                let selected = selected.clone();
                alert.child(
                    Checkbox::new("message-pin-option")
                        .label(label.clone())
                        .checked(selected.get())
                        .on_change(move |checked, window, _| {
                            selected.set(*checked);
                            window.refresh();
                        }),
                )
            } else {
                alert
            }
        });
    }

    fn pinned_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let item = self.pinned_messages.items().first()?;
        let target = item.key;
        let can_pin = self.can_change_message_pins(target.chat);
        if !can_pin && self.hidden_pin_banners.get(&target.chat) == Some(&target.id) {
            return None;
        }
        let theme = cx.theme();
        let (border, primary, muted) = (
            theme.border,
            crate::theme::window_active_text(),
            crate::theme::window_subtext(),
        );
        let preview = self
            .chats
            .message_at(target)
            .map_or_else(|| item.preview.clone(), |message| message.text.clone());
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .bg(crate::theme::window_bg())
                .border_b_1()
                .border_color(border)
                .px_2()
                .child(
                    Button::new("pinned-preview")
                        .ghost()
                        .flex_1()
                        .min_w_0()
                        .h(px(COMPOSER_HEADER_HEIGHT))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .items_start()
                                .border_l_2()
                                .border_color(crate::theme::window_active())
                                .pl_2()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(primary)
                                        .child("Pinned message"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(muted)
                                        .child(crate::emoji::text_element(preview, 13.)),
                                ),
                        )
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.jump_to_pinned_message(target, window, cx)
                        })),
                )
                .child(
                    Button::new("show-pinned-list")
                        .small()
                        .ghost()
                        .p_0()
                        .size(px(36.))
                        .rounded_full()
                        .child(icons::render(
                            TgIcon::PinnedShowAll,
                            crate::theme::menu_icon_fg(),
                        ))
                        .accessibility_label("Pinned messages")
                        .tooltip("Pinned messages")
                        .on_click(
                            cx.listener(|app, _, window, cx| app.show_pinned_list(window, cx)),
                        ),
                )
                .child(
                    Button::new("dismiss-pinned-banner")
                        .small()
                        .ghost()
                        .p_0()
                        .size(px(36.))
                        .rounded_full()
                        .child(icons::render(TgIcon::Close, crate::theme::menu_icon_fg()))
                        .accessibility_label(if can_pin {
                            "Unpin message"
                        } else {
                            "Hide pinned message"
                        })
                        .tooltip(if can_pin {
                            "Unpin message"
                        } else {
                            "Hide pinned message"
                        })
                        .disabled(can_pin && self.pin_action_pending())
                        .on_click(cx.listener(move |app, _, window, cx| {
                            if can_pin {
                                app.confirm_message_pin(target, window, cx);
                            } else {
                                let entity = cx.weak_entity();
                                window.open_alert_dialog(cx, move |alert, _, _| {
                                    let entity = entity.clone();
                                    alert
                                        .confirm()
                                        .centered()
                                        .width(px(DELETE_DIALOG_WIDTH))
                                        .title("Hide the pinned message bar?")
                                        .description(
                                            "A new top pinned message will show the bar again.",
                                        )
                                        .ok_text("Hide")
                                        .cancel_text("Cancel")
                                        .on_ok(move |_, _, cx| {
                                            let _ = entity.update(cx, |app, cx| {
                                                app.hidden_pin_banners
                                                    .insert(target.chat, target.id);
                                                cx.notify();
                                            });
                                            true
                                        })
                                });
                            }
                        })),
                )
                .into_any_element(),
        )
    }

    fn render_pinned_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let entity = cx.weak_entity();
        list(self.pinned_scroll.clone(), move |index, _, cx| {
            let Some(owner) = entity.upgrade() else {
                return div().into_any_element();
            };
            let app = owner.read(cx);
            if let Some(item) = app.pinned_messages.items().get(index) {
                let target = item.key;
                let jump = entity.clone();
                let unpin = entity.clone();
                let preview = app
                    .chats
                    .message_at(target)
                    .map_or_else(|| item.preview.clone(), |message| message.text.clone());
                return div()
                    .id(("pinned-message", target.id as u64))
                    .flex()
                    .items_center()
                    .gap_1()
                    .pr_2()
                    .child(
                        Button::new(("open-pinned-message", target.id as u64))
                            .ghost()
                            .rounded_none()
                            .flex_1()
                            .min_w_0()
                            .h(px(DIALOG_ROW_HEIGHT))
                            .child(div().w_full().min_w_0().truncate().child(preview))
                            .on_click(move |_, window, cx| {
                                let _ = jump.update(cx, |app, cx| {
                                    app.jump_to_pinned_message(target, window, cx)
                                });
                            }),
                    )
                    .when(app.can_change_message_pins(target.chat), |row| {
                        row.child(
                            Button::new(("unpin-message", target.id as u64))
                                .ghost()
                                .small()
                                .disabled(app.pin_action_pending())
                                .label("Unpin…")
                                .on_click(move |_, window, cx| {
                                    let _ = unpin.update(cx, |app, cx| {
                                        app.confirm_message_pin(target, window, cx)
                                    });
                                }),
                        )
                    })
                    .into_any_element();
            }
            let state = app.pinned_messages.state();
            let owner = entity.clone();
            div()
                .p_3()
                .flex()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .when(state == PageState::Loading, |row| row.child(Spinner::new()))
                .when(
                    state == PageState::Complete && app.pinned_messages.items().is_empty(),
                    |row| row.child("No pinned messages"),
                )
                .when(
                    matches!(state, PageState::Failed | PageState::Available),
                    |row| {
                        row.child(
                            Button::new("load-pinned-messages")
                                .small()
                                .ghost()
                                .label(if state == PageState::Failed {
                                    "Retry"
                                } else {
                                    "Load more"
                                })
                                .on_click(move |_, _, cx| {
                                    let _ =
                                        owner.update(cx, |app, cx| app.load_pinned_messages(cx));
                                }),
                        )
                    },
                )
                .into_any_element()
        })
        .flex_1()
        .min_h_0()
    }

    /// `historyComposeButton`: the 46 px flat button Telegram Desktop shows instead
    /// of the field for channel readers (Mute / Unmute), non-members (Join), and
    /// restricted group members.
    fn render_compose_block(
        &self,
        block: crate::session::ComposeBlock,
        chat: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::session::ComposeBlock;
        let (label, action) = match block {
            ComposeBlock::Join { broadcast } => (
                if broadcast {
                    "Join Channel"
                } else {
                    "Join Group"
                },
                Some(DialogAction::Join),
            ),
            ComposeBlock::MuteToggle { muted } => (
                if muted { "Unmute" } else { "Mute" },
                Some(DialogAction::Mute(if muted {
                    MuteDuration::Unmute
                } else {
                    MuteDuration::Forever
                })),
            ),
            ComposeBlock::Restricted => (
                "The admins of this group have restricted your ability to send messages.",
                None,
            ),
        };
        let pending = self.pending_dialog_actions.contains(&chat);
        let button = div()
            .id("compose-block")
            .flex_shrink_0()
            .w_full()
            .h(px(46.))
            .border_t_1()
            .border_color(crate::theme::border_color())
            .bg(crate::theme::window_bg())
            .flex()
            .items_center()
            .justify_center()
            .px(px(16.))
            .when_some(action.filter(|_| !pending), |button, action| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(crate::theme::compose_button_hover()))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.change_dialog(chat, app.chats.list(), action, cx);
                    }))
            })
            .child(
                div()
                    .truncate()
                    .when(action.is_some(), |text| {
                        text.font_weight(FontWeight::SEMIBOLD)
                            .text_color(crate::theme::window_active_text())
                    })
                    .when(action.is_none(), |text| {
                        text.text_color(crate::theme::window_subtext())
                    })
                    .when(pending, |text| text.opacity(0.6))
                    .child(label),
            );
        crate::anim::enter(
            button,
            SharedString::from(format!("compose-block-{label}")),
            0.,
            0.,
            crate::anim::FAST_MS,
            cx.reduce_motion(),
        )
    }

    fn render_composer_header(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = self.chats.selected()?;
        if self.editing.is_none()
            && let Some(draft) = self.forwards.get(&chat)
        {
            return Some(self.render_forward_header(chat, draft, cx));
        }
        let (target, title, cancel) = if let Some(editing) = &self.editing {
            (editing.target, "Edit message", "Cancel editing")
        } else {
            (
                *self.replies.get(&chat)?,
                "Reply to Message",
                "Do Not Reply",
            )
        };
        let text = self
            .chats
            .message_at(target)
            .map_or("Message", |message| message.text.as_str());
        let theme = cx.theme();
        Some(
            div()
                .h(px(COMPOSER_HEADER_HEIGHT))
                .flex_shrink_0()
                .bg(crate::theme::window_bg())
                .px_3()
                .gap_2()
                .flex()
                .items_center()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .pl(px(10.))
                        .border_l_2()
                        .border_color(crate::theme::window_active())
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(crate::theme::window_active_text())
                                .child(crate::emoji::text_element(title, 13.)),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(crate::theme::window_bold_foreground())
                                .child(text.to_owned()),
                        ),
                )
                .child(
                    Button::new("cancel-composer-action")
                        .small()
                        .ghost()
                        .p_0()
                        .size(px(36.))
                        .rounded_full()
                        .child(icons::render(TgIcon::Close, crate::theme::menu_icon_fg()))
                        .accessibility_label(cancel)
                        .tooltip(cancel)
                        .disabled(self.send_pending)
                        .on_click(
                            cx.listener(|app, _, window, cx| {
                                app.cancel_composer_action(window, cx)
                            }),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_forward_header(
        &self,
        chat: i64,
        draft: &crate::forward::ForwardDraft,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let options = draft.options;
        let caption = draft.media_caption;
        let count = draft.batch.ids.len();
        let author = if count > 1 {
            format!("{count} forwarded messages")
        } else if options.show_sender() {
            draft.sender.as_ref().map_or_else(
                || "1 forwarded message".into(),
                |sender| format!("Forwarded from {sender}"),
            )
        } else {
            "Sender names removed".into()
        };
        let preview = if !options.show_caption() {
            draft
                .text
                .split_once(" · ")
                .map_or(draft.text.as_str(), |(media, _)| media)
        } else {
            &draft.text
        };
        let content = div()
            .min_w_0()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .pl_2()
            .border_l_2()
            .border_color(theme.primary)
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_sm()
                    .text_color(theme.primary)
                    .child(crate::emoji::text_element(author, 14.)),
            )
            .child(
                div()
                    .w_full()
                    .truncate()
                    .text_sm()
                    .child(crate::emoji::text_element(
                        single_line_preview(preview),
                        14.,
                    )),
            );
        let owner = cx.weak_entity();
        let content = if draft.preserve_sender {
            content.into_any_element()
        } else {
            Button::new("forward-options")
                .ghost()
                .w_full()
                .min_w_0()
                .child(content)
                .tooltip("Forwarding options")
                .accessibility_label("Forwarding options")
                .disabled(self.send_pending)
                .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                    let sender_owner = owner.clone();
                    let caption_owner = owner.clone();
                    let menu = menu.item(
                        PopupMenuItem::new("Show sender name")
                            .checked(options.show_sender())
                            .on_click(move |_, _, cx| {
                                let _ = sender_owner.update(cx, |app, cx| {
                                    app.change_forward_options(
                                        chat,
                                        options.with_sender(!options.show_sender()),
                                        cx,
                                    )
                                });
                            }),
                    );
                    if caption {
                        menu.item(
                            PopupMenuItem::new("Show caption")
                                .checked(options.show_caption())
                                .on_click(move |_, _, cx| {
                                    let _ = caption_owner.update(cx, |app, cx| {
                                        app.change_forward_options(
                                            chat,
                                            options.with_caption(!options.show_caption()),
                                            cx,
                                        )
                                    });
                                }),
                        )
                    } else {
                        menu
                    }
                })
                .into_any_element()
        };
        div()
            .h(px(COMPOSER_HEADER_HEIGHT))
            .flex_shrink_0()
            .bg(crate::theme::window_bg())
            .px_3()
            .gap_2()
            .flex()
            .items_center()
            .border_t_1()
            .border_color(theme.border)
            .child(div().flex_1().min_w_0().child(content))
            .child(
                Button::new("cancel-forward")
                    .small()
                    .ghost()
                    .p_0()
                    .size(px(36.))
                    .rounded_full()
                    .child(icons::render(TgIcon::Close, crate::theme::menu_icon_fg()))
                    .accessibility_label("Cancel forward")
                    .tooltip("Cancel")
                    .disabled(self.send_pending)
                    .on_click(
                        cx.listener(|app, _, window, cx| app.cancel_composer_action(window, cx)),
                    ),
            )
            .into_any_element()
    }

    fn render_message_search_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let entity = cx.weak_entity();
        list(self.message_search_scroll.clone(), move |index, _, cx| {
            let Some(owner) = entity.upgrade() else {
                return div().into_any_element();
            };
            let app = owner.read(cx);
            if let Some(result) = app.message_search.results().get(index) {
                let target = result.key;
                let owner = entity.clone();
                let preview = app.message_search.preview(&result.preview);
                let sender = result
                    .sender
                    .as_deref()
                    .or_else(|| app.chats.row(target.chat).map(|chat| chat.title.as_str()))
                    .unwrap_or_default()
                    .to_owned();
                return Button::new(("message-match", target.id as u64))
                    .w_full()
                    .h(px(DIALOG_ROW_HEIGHT))
                    .rounded_none()
                    .ghost()
                    .selected(app.message_search.is_current(target))
                    .child(search_match_content(sender, result.date, preview, cx))
                    .on_click(move |_, window, cx| {
                        let _ = owner.update(cx, |app, cx| {
                            if app
                                .message_search
                                .results()
                                .get(index)
                                .is_some_and(|result| result.key == target)
                            {
                                app.show_message_match(index, cx);
                                app.message_search_input.focus_handle(cx).focus(window, cx);
                            }
                        });
                    })
                    .into_any_element();
            }
            app.render_message_search_footer(cx, entity.clone())
        })
        .flex_1()
        .min_h_0()
    }

    fn render_message_search_footer(&self, cx: &App, owner: WeakEntity<Self>) -> AnyElement {
        let state = self.message_search.state();
        if state == PageState::Available || state == PageState::Failed {
            return div()
                .p_2()
                .flex()
                .justify_center()
                .child(
                    Button::new("load-message-results")
                        .small()
                        .ghost()
                        .label(if state == PageState::Failed {
                            "Retry search"
                        } else {
                            "Load more"
                        })
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |app, cx| app.load_message_matches(cx));
                        }),
                )
                .into_any_element();
        }
        div()
            .p_2()
            .flex()
            .justify_center()
            .text_color(cx.theme().muted_foreground)
            .when(state == PageState::Loading, |row| row.child(Spinner::new()))
            .when(
                state == PageState::Complete && self.message_search.results().is_empty(),
                |row| row.child("No results"),
            )
            .into_any_element()
    }

    fn render_message_search_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let count = self.message_search.total();
        let has_results = !self.message_search.results().is_empty();
        let state = self.message_search.state();
        let loading = self.message_search_timer.is_some() || state == PageState::Loading;
        let resolving_date = self.date_jump_pending.is_some();
        let has_sender = self.message_search.sender().is_some();
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .px_3()
            .h(px(MESSAGE_SEARCH_BAR_HEIGHT))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap_2()
                    .when(!has_sender, |bar| {
                        bar.child(
                            Button::new("search-calendar")
                                .small()
                                .ghost()
                                .p_0()
                                .size(px(34.))
                                .rounded_full()
                                .child(icons::render(
                                    TgIcon::DialogCalendar,
                                    crate::theme::window_active_text(),
                                ))
                                .accessibility_label("Jump to date")
                                .tooltip("Jump to date")
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.open_history_calendar(window, cx);
                                })),
                        )
                    })
                    .when(!has_sender && self.can_choose_search_sender(), |bar| {
                        bar.child(
                            Button::new("choose-search-sender")
                                .small()
                                .ghost()
                                .p_0()
                                .size(px(34.))
                                .rounded_full()
                                .child(icons::render(
                                    TgIcon::DialogSearchFrom,
                                    crate::theme::window_active_text(),
                                ))
                                .accessibility_label("Show messages from")
                                .tooltip("Show messages from")
                                .on_click(cx.listener(|app, _, window, cx| {
                                    app.open_search_sender(window, cx);
                                })),
                        )
                    })
                    .when(has_results, |bar| {
                        bar.child(
                            Button::new("show-message-matches")
                                .small()
                                .ghost()
                                .selected(self.message_search_list)
                                .label(self.message_search.current_index().map_or_else(
                                    || format!("{count} matches"),
                                    |index| format!("{} of {count}", index + 1),
                                ))
                                .tooltip(if self.message_search_list {
                                    "Hide search results"
                                } else {
                                    "Show search results"
                                })
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.message_search_list = !app.message_search_list;
                                    if app.message_search_list
                                        && let Some(index) = app.message_search.current_index()
                                    {
                                        app.message_search_scroll.scroll_to_reveal_item(index);
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .when(loading || resolving_date, |bar| bar.child(Spinner::new()))
                    .when(!has_results && state == PageState::Complete, |bar| {
                        bar.child("No results")
                    })
                    .when(state == PageState::Failed, |bar| {
                        bar.child(
                            Button::new("retry-message-search")
                                .small()
                                .ghost()
                                .label("Retry search")
                                .on_click(
                                    cx.listener(|app, _, _, cx| app.load_message_matches(cx)),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        Button::new("previous-message-match")
                            .small()
                            .ghost()
                            .p_0()
                            .size(px(32.))
                            .rounded_full()
                            .child(icons::render_sized(
                                TgIcon::HistoryDown,
                                32.,
                                crate::theme::menu_icon_fg(),
                            ))
                            .accessibility_label("Previous result")
                            .tooltip("Previous result (Shift+F3)")
                            .disabled(!self.message_search.can_step(false))
                            .on_click(
                                cx.listener(|app, _, _, cx| app.step_message_match(false, cx)),
                            ),
                    )
                    .child(
                        Button::new("next-message-match")
                            .small()
                            .ghost()
                            .p_0()
                            .size(px(32.))
                            .rounded_full()
                            .child(icons::render_sized(
                                TgIcon::HistoryUp,
                                32.,
                                crate::theme::menu_icon_fg(),
                            ))
                            .accessibility_label("Next result")
                            .tooltip("Next result (F3)")
                            .disabled(!self.message_search.can_step(true))
                            .on_click(
                                cx.listener(|app, _, _, cx| app.step_message_match(true, cx)),
                            ),
                    ),
            )
    }

    fn render_message_selection(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.selected_messages.len();
        let targets: Vec<_> = self
            .chats
            .selected()
            .into_iter()
            .flat_map(|chat| {
                self.selected_messages
                    .iter()
                    .map(move |&id| MessageKey { chat, id })
            })
            .collect();
        let can_forward = !self.send_pending
            && targets
                .iter()
                .all(|&target| self.chats.can_save_message(target));
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .p_3()
            .child(
                Button::new("clear-message-selection")
                    .ghost()
                    .p_0()
                    .size(px(36.))
                    .rounded_full()
                    .child(icons::render(TgIcon::Close, crate::theme::menu_icon_fg()))
                    .tooltip("Clear selection (Esc)")
                    .accessibility_label("Clear selection")
                    .on_click(
                        cx.listener(|app, _, window, cx| app.clear_message_selection(window, cx)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{count} selected")),
            )
            .child(
                Button::new("forward-selected-messages")
                    .primary()
                    .label("Forward")
                    .disabled(!can_forward)
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.open_forward_picker(targets.clone(), window, cx)
                    })),
            )
    }

    fn render_chats(
        &self,
        columns: ChatColumns,
        has_folders: bool,
        viewport: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (sidebar, border, muted, danger) = (
            theme.sidebar,
            theme.border,
            theme.muted_foreground,
            theme.danger,
        );
        let (unread_background, unread_foreground) = (theme.primary, theme.primary_foreground);
        let selected = self.chats.selected();
        let attachment = selected
            .and_then(|id| self.attachments.get(&id))
            .and_then(|attachment| {
                attachment
                    .path
                    .file_name()
                    .map(|name| (name.to_string_lossy().into_owned(), attachment.as_photo))
            });

        let editing = self.editing.is_some();
        let message_search_open = self.message_search.is_open();
        let selecting = !self.selected_messages.is_empty();
        let compose_block = selected
            .and_then(|chat| self.chats.row(chat))
            .and_then(crate::session::Dialog::compose_block);
        let can_compose =
            !message_search_open && !self.pinned_list_open && !selecting && compose_block.is_none();
        let bot_start = self.bot_start_chat().filter(|_| can_compose);
        let composer_visible = can_compose && bot_start.is_none();
        let composer_header_key = self
            .editing
            .as_ref()
            .map(|editing| (1u64 << 62) ^ editing.target.id as u64)
            .or_else(|| {
                selected.and_then(|chat| {
                    self.replies
                        .get(&chat)
                        .map(|target| target.id as u64)
                        .or_else(|| self.forwards.get(&chat).map(|_| (1u64 << 61) ^ chat as u64))
                })
            })
            .unwrap_or_default();
        let composer_header = composer_visible
            .then(|| self.render_composer_header(cx))
            .flatten()
            .map(|header| {
                crate::anim::enter(
                    header,
                    ("composer-header", composer_header_key),
                    0.,
                    8.,
                    crate::anim::FAST_MS,
                    cx.reduce_motion(),
                )
            });
        let pinned_banner = composer_visible.then(|| self.pinned_banner(cx)).flatten();
        let pinned_banner_hidden = self.pinned_messages.items().first().is_some_and(|item| {
            !self.can_change_message_pins(item.key.chat)
                && self.hidden_pin_banners.get(&item.key.chat) == Some(&item.key.id)
        });
        let pinned_count = self.pinned_messages.total();
        let searching = self.chat_search.active();
        let visible_list = self.chats.list();
        let menu_list = if searching {
            ChatList::Main
        } else {
            visible_list
        };
        let has_chat_actions = selected.is_some_and(|id| {
            self.chats
                .row(id)
                .is_some_and(|dialog| dialog.has_actions(menu_list))
        });
        let chat_actions = selected
            .filter(|&id| {
                self.chats
                    .row(id)
                    .is_some_and(|dialog| dialog.has_actions(menu_list))
            })
            .map(|id| {
                let entity = cx.weak_entity();
                Button::new(("chat-actions", id as u64))
                    .small()
                    .ghost()
                    .p_0()
                    .ml(px(-5.))
                    .w(px(44.))
                    .h(px(40.))
                    .rounded_full()
                    .child(icons::render(TgIcon::More, crate::theme::menu_icon_fg()))
                    .tooltip("Chat actions")
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                        Self::dialog_menu(menu, &entity, id, menu_list, window, cx)
                    })
            });
        let rail_items = self.chats.rail_choices().map(|(list, title)| {
            let id = match list {
                ChatList::Main => "all-chats".into(),
                ChatList::Archive => "archive".into(),
                ChatList::Folder(id) => format!("folder-{id}"),
            };
            let is_active = visible_list == list;
            let icon = match list {
                ChatList::Main => TgIcon::FolderAll,
                ChatList::Archive => TgIcon::ArchiveUserpic,
                ChatList::Folder(_) => match self.chats.folder_icon(list) {
                    FolderIcon::All => TgIcon::FolderAll,
                    FolderIcon::Private => TgIcon::FolderPrivate,
                    FolderIcon::Group => TgIcon::FolderGroup,
                    FolderIcon::Channels => TgIcon::FolderChannels,
                    FolderIcon::Bots => TgIcon::FolderBots,
                    FolderIcon::Unread => TgIcon::FolderUnread,
                    FolderIcon::Unmuted => TgIcon::FolderUnmuted,
                    FolderIcon::Cat => TgIcon::FolderCat,
                    FolderIcon::Favorite => TgIcon::FolderFavorite,
                    FolderIcon::Love => TgIcon::FolderLove,
                    FolderIcon::Work => TgIcon::FolderWork,
                    FolderIcon::Study => TgIcon::FolderStudy,
                    FolderIcon::Game => TgIcon::FolderGame,
                    FolderIcon::Crown => TgIcon::FolderCrown,
                    FolderIcon::Custom => TgIcon::FolderCustom,
                },
            };
            let label = match list {
                ChatList::Main => "All chats".to_owned(),
                ChatList::Archive => "Archive".to_owned(),
                ChatList::Folder(_) => title.to_owned(),
            };
            let (unmuted_unread, total_unread) = self.chats.unread_chats_in(list);
            let badge_count = if unmuted_unread > 0 {
                unmuted_unread
            } else {
                total_unread
            };
            // Telegram Desktop windowFiltersButton: minHeight 62, icon at y 6, label at
            // textTop 40 (11 px semibold, up to three lines), badge at (width / 2 + 3, 7).
            let item_bg = if is_active {
                crate::theme::sidebar_rail_active_bg()
            } else {
                crate::theme::sidebar_rail_bg()
            };
            let hover_bg = crate::theme::sidebar_rail_hover_bg();
            let group = SharedString::from(format!("rail-{id}"));
            let badge_text = badge_count.to_string();
            let badge_width = (badge_text.len() as f32 * RAIL_BADGE_DIGIT_WIDTH
                + 2. * RAIL_BADGE_SKIP)
                .max(RAIL_BADGE_HEIGHT)
                .round();
            let badge_left = (FOLDER_RAIL_WIDTH / 2. + 3.)
                .min(FOLDER_RAIL_WIDTH - badge_width - RAIL_SCROLL_WIDTH);
            div()
                .id(SharedString::from(id))
                .group(group.clone())
                .relative()
                .w_full()
                .pt(px(6.))
                .pb(px(7.))
                .cursor_pointer()
                .flex()
                .flex_col()
                .items_center()
                .bg(item_bg)
                .when(!is_active, |item| item.hover(|style| style.bg(hover_bg)))
                .child(
                    div()
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icons::render(
                            icon,
                            crate::theme::sidebar_rail_icon(is_active),
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .mt(px(-2.))
                        .px(px(6.))
                        .text_center()
                        .text_size(px(11.))
                        .line_height(px(crate::theme::line_height_for(11.)))
                        .line_clamp(3)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(crate::theme::sidebar_rail_text(is_active))
                        .child(label),
                )
                .when(badge_count > 0, |item| {
                    // badgeStroke: the badge is cut out of the icon with a 2 px ring.
                    item.child(
                        div()
                            .absolute()
                            .left(px(badge_left - RAIL_BADGE_STROKE))
                            .top(px(7. - RAIL_BADGE_STROKE))
                            .p(px(RAIL_BADGE_STROKE))
                            .rounded_full()
                            .bg(item_bg)
                            .when(!is_active, |ring| {
                                ring.group_hover(group.clone(), |style| style.bg(hover_bg))
                            })
                            .child(
                                div()
                                    .w(px(badge_width))
                                    .h(px(RAIL_BADGE_HEIGHT))
                                    .rounded_full()
                                    .bg(crate::theme::sidebar_badge_bg(
                                        unmuted_unread == 0 && !is_active,
                                    ))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.))
                                    .line_height(px(RAIL_BADGE_HEIGHT))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(white())
                                    .child(badge_text),
                            ),
                    )
                })
                .on_click(cx.listener(move |app, _, _, cx| app.select_list(list, cx)))
        });
        let sidebar_entity = cx.weak_entity();
        let dialog_list = list(self.chat_list_scroll.clone(), move |index, _, cx| {
            let Some(entity) = sidebar_entity.upgrade() else {
                return div().into_any_element();
            };
            let app = entity.read(cx);
            if let Some(&id) = app.dialog_ids().get(index) {
                let row = app.render_dialog(id, sidebar_entity.clone(), cx);
                if index == 0 && app.archive_row_visible() {
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .child(app.render_archive_row(sidebar_entity.clone(), cx))
                        .child(row)
                        .into_any_element()
                } else {
                    row
                }
            } else if app.chat_search.active() && index > app.dialog_ids().len() {
                app.render_global_search_row(
                    index - app.dialog_ids().len() - 1,
                    sidebar_entity.clone(),
                    cx,
                )
            } else {
                app.render_dialog_footer(sidebar_entity.clone(), cx)
            }
        })
        .size_full();
        let chat_list = div()
            .id("chat-list")
            .absolute()
            .top_0()
            .bottom_0()
            .w_full()
            .bg(sidebar)
            .child(dialog_list);
        let history_entity = cx.weak_entity();
        let read_candidate = Rc::new(Cell::new(None));
        let history = list(self.history_scroll.clone(), move |index, _, cx| {
            let Some(entity) = history_entity.upgrade() else {
                return div().into_any_element();
            };
            let app = entity.read(cx);
            let newer = index == app.history_ids.len() + 1;
            if index == 0 || newer {
                if (newer && !app.chats.historical_view())
                    || (!newer && app.chats.history_complete())
                {
                    return div().into_any_element();
                }
                let loading = matches!(
                    (newer, app.chats.loading_position()),
                    (true, Some(HistoryPosition::After(_)))
                        | (
                            false,
                            Some(HistoryPosition::Before(_) | HistoryPosition::Unread(_))
                        )
                );
                return div()
                    .w_full()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if loading {
                        Spinner::new().into_any_element()
                    } else {
                        let label = match (
                            newer,
                            if newer {
                                app.newer_history_failed
                            } else {
                                app.history_page_failed
                            },
                        ) {
                            (true, true) => "Retry loading newer messages",
                            (true, false) => "Load newer messages",
                            (false, true) => "Retry loading history",
                            (false, false) => "Load older messages",
                        };
                        let entity = history_entity.clone();
                        Button::new(if newer {
                            "load-newer-messages"
                        } else {
                            "load-older-messages"
                        })
                        .small()
                        .ghost()
                        .disabled(app.chats.is_loading())
                        .label(label)
                        .on_click(move |_, _, cx| {
                            let _ = entity.update(cx, |app, cx| {
                                if newer {
                                    app.load_newer_history_page(cx);
                                } else {
                                    app.load_history_page(cx);
                                }
                            });
                        })
                        .into_any_element()
                    })
                    .into_any_element();
            }
            let Some(&id) = app.history_ids.get(index - 1) else {
                return div().into_any_element();
            };
            app.chats.message(id).map_or_else(
                || div().into_any_element(),
                |message| {
                    let previous = index
                        .checked_sub(2)
                        .and_then(|index| app.history_ids.get(index))
                        .and_then(|&id| app.chats.message(id));
                    // Secondary photos in a loaded photo album are rendered inside the album's
                    // first message bubble as a Telegram Desktop mosaic grid.
                    if let Some(group) = message.album
                        && message.photo.is_some()
                        && previous.is_some_and(|p| p.album == Some(group) && p.photo.is_some())
                    {
                        return div().into_any_element();
                    }
                    let next = app
                        .history_ids
                        .get(index)
                        .and_then(|&id| app.chats.message(id));
                    let row = crate::anim::appear(
                        app.render_message(
                            message,
                            previous,
                            next,
                            history_entity.clone(),
                            &read_candidate,
                            cx,
                        ),
                        ("message-appear", message.id as u64),
                        app.fresh_messages.since(&message.key()),
                        // Outgoing messages rise from the composer like Telegram's
                        // MessageSendingAnimation; incoming ones use itemReveal.
                        if message.outgoing { 28. } else { 10. },
                        crate::anim::APPEAR_MS,
                        cx.reduce_motion(),
                    );
                    let show_date_divider = previous
                        .and_then(|p| crate::search_controls::message_date(p.date))
                        != crate::search_controls::message_date(message.date);
                    let date_pill = show_date_divider.then(|| {
                        div().w_full().flex().justify_center().py(px(6.)).child(
                            div()
                                .rounded_full()
                                .px(px(12.))
                                .pt(px(3.))
                                .pb(px(4.))
                                .bg(crate::theme::msg_service_bg())
                                .text_color(white())
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(crate::theme::message_day_divider(message.date)),
                        )
                    });
                    let unread_bar = app
                        .chats
                        .unread_divider()
                        .filter(|(anchor, _)| *anchor == id)
                        .map(|_| {
                            let (background, foreground) = crate::theme::unread_divider_colors();
                            div()
                                .h(px(crate::theme::UNREAD_DIVIDER_HEIGHT))
                                .mb(px(crate::theme::UNREAD_DIVIDER_MARGIN))
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(background)
                                .text_color(foreground)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Unread messages")
                        });
                    if date_pill.is_some() || unread_bar.is_some() {
                        div()
                            .children(date_pill)
                            .children(unread_bar)
                            .child(row)
                            .into_any_element()
                    } else {
                        row
                    }
                },
            )
        });
        let unread = selected
            .and_then(|id| self.chats.row(id))
            .map_or(0, |row| row.unread);
        let show_history_down = self.chats.historical_view()
            || self.chats.reply_return().is_some()
            || self.history_scroll.max_offset_for_scrollbar().y
                + self.history_scroll.scroll_px_offset_for_scrollbar().y
                > px(HISTORY_DOWN_SHOWN_AFTER);
        let composer_has_content =
            !self.composer.read(cx).value().trim().is_empty() || attachment.is_some() || editing;
        let now_unix = crate::unix_time();
        let selected_subtitle = selected.and_then(|id| self.chats.subtitle_for(id, now_unix));
        let reduce_motion = cx.reduce_motion();
        let sidebar_width = columns.sidebar;

        div()
            .relative()
            .size_full()
            .flex()
            .key_context("PhoenixgramChats")
            .on_action(cx.listener(|app, _: &OpenMessageSearch, window, cx| {
                app.open_message_search(window, cx);
            }))
            .on_action(cx.listener(|app, _: &PreviousChat, window, cx| {
                app.step_chat(-1, window, cx);
            }))
            .on_action(cx.listener(|app, _: &NextChat, window, cx| {
                app.step_chat(1, window, cx);
            }))
            .on_action(cx.listener(|app, _: &PreviousFolder, _, cx| {
                app.step_folder(-1, cx);
            }))
            .on_action(cx.listener(|app, _: &NextFolder, _, cx| {
                app.step_folder(1, cx);
            }))
            .on_action(cx.listener(|app, _: &JumpSavedMessages, window, cx| {
                app.open_saved_messages(window, cx);
            }))
            .on_action(cx.listener(|app, _: &FocusSidebarSearch, window, cx| {
                app.search_input.focus_handle(cx).focus(window, cx);
            }))
            .on_action(cx.listener(|app, _: &OpenSettingsShortcut, window, cx| {
                app.show_settings(SettingsPage::Main, window, cx);
            }))
            .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, _, cx| {
                if let Some((start_x, start_width)) = app.sidebar_drag_origin {
                    let delta = f32::from(event.position.x) - start_x;
                    app.sidebar_width =
                        (start_width + delta).clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    if app.sidebar_drag_origin.take().is_some() {
                        app.persist_ui_preferences();
                        cx.notify();
                    }
                }),
            )
            .when(has_folders, |layout| {
                layout.child(
                    div()
                        .w(px(FOLDER_RAIL_WIDTH))
                        .flex_shrink_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .bg(crate::theme::sidebar_rail_bg())
                        .child(self.render_main_menu(true, cx))
                        .child(
                            div()
                                .id("chat-filters")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .children(rail_items)
                                .child(
                                    div()
                                        .id("folder-rail-edit")
                                        .w_full()
                                        .pt(px(6.))
                                        .pb(px(7.))
                                        .cursor_pointer()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .hover(|style| {
                                            style.bg(crate::theme::sidebar_rail_hover_bg())
                                        })
                                        .child(
                                            div()
                                                .h(px(36.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(icons::render(
                                                    TgIcon::FolderEdit,
                                                    crate::theme::sidebar_rail_icon(false),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .mt(px(-2.))
                                                .px(px(6.))
                                                .truncate()
                                                .text_center()
                                                .text_size(px(11.))
                                                .line_height(px(crate::theme::line_height_for(
                                                    11.,
                                                )))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(crate::theme::sidebar_rail_text(false))
                                                .child("Edit"),
                                        )
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.show_settings(SettingsPage::Folders, window, cx);
                                        })),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .w(px(sidebar_width))
                    .flex_shrink_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .bg(sidebar)
                    .child(
                        div()
                            .h(px(TOP_BAR_HEIGHT))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .flex_shrink_0()
                            .pl(px(11.))
                            .pr(px(12.))
                            .when(!has_folders, |top| top.child(self.render_main_menu(false, cx)))
                            // Telegram Desktop dialogsFilter: 35 px pill with an 18 px radius,
                            // 13 px text, and the placeholder at textMargins.left (12) +
                            // placeholderMargins.left (5).
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(35.))
                                    .rounded(px(18.))
                                    .bg(crate::theme::filter_input_inactive_bg())
                                    .pl(px(17.))
                                    .pr(px(8.))
                                    .flex()
                                    .items_center()
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            Input::new(&self.search_input)
                                                .appearance(false)
                                                .bordered(false)
                                                .focus_bordered(false)
                                                .cleanable(true)
                                                .px_0()
                                                .text_size(px(crate::theme::UI_FONT_SIZE)),
                                        ),
                                    ),
                            ),
                    )
                    .when(!searching && visible_list == ChatList::Archive, |sidebar| {
                        sidebar.child(
                            div()
                                .h(px(40.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .px(px(10.))
                                .border_b_1()
                                .border_color(border)
                                .child(
                                    Button::new("all-chats")
                                        .small()
                                        .ghost()
                                        .p_0()
                                        .size(px(36.))
                                        .rounded_full()
                                        .child(icons::render(
                                            TgIcon::Back,
                                            crate::theme::menu_icon_fg(),
                                        ))
                                        .tooltip("Back to All Chats")
                                        .accessibility_label("Back to All Chats")
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.select_list(ChatList::Main, cx)
                                        })),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(crate::theme::window_bold_foreground())
                                        .child("Archived chats"),
                                ),
                        )
                    })
                    .child(
                        div().relative().flex_1().min_h_0().overflow_hidden().child(
                            match self.chat_list_slide {
                                Some((sequence, direction)) if !reduce_motion => chat_list
                                    .with_animation(
                                        ("chat-list-slide", sequence),
                                        Animation::new(Duration::from_millis(200))
                                            .with_easing(crate::theme::ease_out_circ),
                                        move |list, progress| {
                                            list.left(px(direction
                                                * sidebar_width
                                                * (1. - progress)))
                                        },
                                    )
                                    .into_any_element(),
                                _ if !reduce_motion => chat_list
                                    .left_0()
                                    .with_animation(
                                        ("chat-list-mode", u64::from(searching)),
                                        Animation::new(crate::theme::anim_duration(
                                            crate::anim::FAST_MS,
                                        ))
                                        .with_easing(crate::theme::ease_out_cubic),
                                        |list, progress| list.opacity(progress),
                                    )
                                    .into_any_element(),
                                _ => chat_list.left_0().into_any_element(),
                            },
                        ),
                    ),
            )
            // Draggable sidebar splitter (Telegram Desktop columnMinimalWidthLeft..columnMaximalWidthLeft).
            .child(
                div()
                    .id("sidebar-resize-handle")
                    .w(px(5.))
                    .ml(px(-2.))
                    .mr(px(-2.))
                    .h_full()
                    .flex_shrink_0()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .flex()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                            app.sidebar_drag_origin =
                                Some((f32::from(event.position.x), sidebar_width));
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .w(px(if self.sidebar_drag_origin.is_some() {
                                2.
                            } else {
                                1.
                            }))
                            .h_full()
                            .bg(if self.sidebar_drag_origin.is_some() {
                                crate::theme::window_active()
                            } else {
                                border
                            }),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .on_drop(cx.listener(|app, paths: &ExternalPaths, _, cx| {
                        app.attach_dropped_files(paths, cx);
                    }))
                    .when(selecting, |pane| {
                        pane.track_focus(&self.message_selection_focus)
                            .key_context("PhoenixgramMessageSelection")
                            .on_action(cx.listener(|app, _: &ClearMessageSelection, window, cx| {
                                app.clear_message_selection(window, cx);
                            }))
                    })
                    .when(message_search_open, |pane| {
                        pane.key_context("PhoenixgramMessageSearch")
                            .on_action(cx.listener(|app, _: &CloseMessageSearch, window, cx| {
                                if app.message_search_list {
                                    app.message_search_list = false;
                                    app.message_search_input.focus_handle(cx).focus(window, cx);
                                    cx.notify();
                                } else {
                                    app.close_message_search(window, cx);
                                }
                            }))
                            .on_action(cx.listener(|app, _: &NextMessageMatch, _, cx| {
                                app.step_message_match(true, cx)
                            }))
                            .on_action(cx.listener(|app, _: &PreviousMessageMatch, _, cx| {
                                app.step_message_match(false, cx)
                            }))
                    })
                    .when(self.pinned_list_open, |pane| {
                        pane.key_context("PhoenixgramPinnedMessages")
                            .on_action(cx.listener(|app, _: &ClosePinnedMessages, window, cx| {
                                app.pinned_list_open = false;
                                app.focus_composer(window, cx);
                                cx.notify();
                            }))
                    })
                    .when(selected.is_none(), |pane| {
                        pane.child(
                            div()
                                .relative()
                                .size_full()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    img(crate::theme::wallpaper_asset_path())
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .absolute()
                                        .inset_0(),
                                )
                                .child(
                                    div()
                                        .rounded_full()
                                        .px_4()
                                        .py(px(6.))
                                        .bg(crate::theme::msg_service_bg())
                                        .text_color(white())
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Select a chat to start messaging"),
                                ),
                        )
                    })
                    .when(selected.is_some(), |pane| {
                        pane.child(if self.pinned_list_open {
                            div()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_2()
                                .border_b_1()
                                .border_color(border)
                                .px_3()
                                .py_2()
                                .child(
                                    Button::new("back-from-pins")
                                        .small()
                                        .track_focus(&self.pinned_back_focus)
                                        .ghost()
                                        .p_0()
                                        .size(px(38.))
                                        .rounded_full()
                                        .child(icons::render(
                                            TgIcon::Back,
                                            crate::theme::menu_icon_fg(),
                                        ))
                                        .accessibility_label("Back to chat")
                                        .tooltip("Back to chat")
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.pinned_list_open = false;
                                            app.focus_composer(window, cx);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(match pinned_count {
                                            0 => "Pinned messages".to_owned(),
                                            1 => "1 pinned message".to_owned(),
                                            _ => format!("{pinned_count} pinned messages"),
                                        }),
                                )
                                .when(pinned_banner_hidden, |header| {
                                    header.child(
                                        Button::new("restore-pin-banner")
                                            .small()
                                            .ghost()
                                            .label("Show banner")
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                if let Some(chat) = app.chats.selected() {
                                                    app.hidden_pin_banners.remove(&chat);
                                                    cx.notify();
                                                }
                                            })),
                                    )
                                })
                                .into_any_element()
                        } else if message_search_open {
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .flex_shrink_0()
                                .border_b_1()
                                .border_color(border)
                                .px_3()
                                .py_2()
                                .when_some(self.message_search.sender(), |bar, sender| {
                                    let label = format!("From: {}", sender.name);
                                    bar.child(
                                        Button::new("clear-search-sender")
                                            .small()
                                            .ghost()
                                            .max_w_40()
                                            .accessibility_label(format!("Clear sender filter, {label}"))
                                            .tooltip(format!("{label} · Clear sender filter"))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(icons::render_sized(
                                                        TgIcon::Close,
                                                        18.,
                                                        crate::theme::menu_icon_fg(),
                                                    ))
                                                    .child(div().min_w_0().truncate().child(label)),
                                            )
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.set_search_sender(None, window, cx);
                                            })),
                                    )
                                })
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new(&self.message_search_input).cleanable(true),
                                    ),
                                )
                                .child(
                                    Button::new("close-message-search")
                                        .small()
                                        .ghost()
                                        .p_0()
                                        .size(px(38.))
                                        .rounded_full()
                                        .child(icons::render(
                                            TgIcon::Close,
                                            crate::theme::menu_icon_fg(),
                                        ))
                                        .accessibility_label("Close search")
                                        .tooltip("Close search")
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.close_message_search(window, cx)
                                        })),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .h(px(TOP_BAR_HEIGHT))
                                .bg(crate::theme::window_bg())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .flex_shrink_0()
                                .border_b_1()
                                .border_color(border)
                                .pl_4()
                                .child(
                                    div()
                                        .id("top-bar-peer-info")
                                        .min_w_0()
                                        .flex_1()
                                        .h_full()
                                        .pt(px(8.))
                                        .flex()
                                        .flex_col()
                                        .line_height(px(MSG_LINE_HEIGHT))
                                        .when_some(selected, |header, id| {
                                            header.cursor_pointer().on_click(cx.listener(
                                                move |app, _, window, cx| {
                                                    app.toggle_info_panel(id, window, cx);
                                                },
                                            ))
                                        })
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(
                                                            crate::theme::window_bold_foreground(),
                                                        )
                                                        .child(crate::emoji::text_element(
                                                            self.chats.title().to_owned(),
                                                            13.,
                                                        )),
                                                )
                                                .children(
                                                    selected
                                                        .and_then(|chat| self.chats.row(chat))
                                                        .map(|dialog| {
                                                            peer_badges(
                                                                dialog,
                                                                &PeerBadgeStyle::top_bar(),
                                                            )
                                                        })
                                                        .unwrap_or_default(),
                                                ),
                                        )
                                        .when_some(
                                            selected_subtitle,
                                            |col, (subtitle, is_online)| {
                                                let typing = selected
                                                    .and_then(|chat| {
                                                        self.chats.typing_label_for(chat, now_unix)
                                                    })
                                                    .is_some();
                                                let color = if is_online {
                                                    crate::theme::window_active_text()
                                                } else {
                                                    crate::theme::window_subtext()
                                                };
                                                col.child(
                                                    div()
                                                        .min_w_0()
                                                        .mt(px(2.))
                                                        .truncate()
                                                        .text_color(color)
                                                        .child(if typing {
                                                            crate::anim::typing_label(
                                                                &subtitle,
                                                                color,
                                                                "top-bar-typing",
                                                                reduce_motion,
                                                            )
                                                        } else {
                                                            subtitle.into_any_element()
                                                        }),
                                                )
                                            },
                                        ),
                                )
                                // TopBarWidget::updateControlsGeometry: 40 px search and info
                                // buttons, then the 44 px menu toggle flush right with
                                // topBarSkip (-5). Without the menu the info button keeps
                                // the 4 px width difference.
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .when(!has_chat_actions, |actions| actions.pr(px(4.)))
                                        .when(
                                            pinned_banner_hidden
                                                || self.pinned_messages.state()
                                                    == PageState::Failed,
                                            |actions| {
                                                actions.child(
                                                    Button::new("open-pinned-messages")
                                                        .small()
                                                        .ghost()
                                                        .p_0()
                                                        .size(px(40.))
                                                        .rounded_full()
                                                        .child(icons::render(
                                                            TgIcon::HistoryPin,
                                                            crate::theme::menu_icon_fg(),
                                                        ))
                                                        .accessibility_label("Pinned messages")
                                                        .tooltip("Pinned messages")
                                                        .on_click(cx.listener(|app, _, window, cx| {
                                                            app.show_pinned_list(window, cx)
                                                        })),
                                                )
                                            },
                                        )
                                        .child(
                                            Button::new("open-message-search")
                                                .small()
                                                .ghost()
                                                .p_0()
                                                .size(px(40.))
                                                .rounded_full()
                                                .child(icons::render(
                                                    TgIcon::Search,
                                                    crate::theme::menu_icon_fg(),
                                                ))
                                                .accessibility_label("Search messages")
                                                .tooltip("Search messages (Ctrl+F)")
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.open_message_search(window, cx)
                                                })),
                                        )
                                        .when_some(selected, |actions, id| {
                                            let info_open = self.info_panel.is_open();
                                            actions.child(
                                                Button::new("toggle-info-panel")
                                                    .small()
                                                    .ghost()
                                                    .p_0()
                                                    .size(px(40.))
                                                    .rounded_full()
                                                    .child(icons::render(
                                                        TgIcon::InfoPanel,
                                                        if info_open {
                                                            crate::theme::window_active_text()
                                                        } else {
                                                            crate::theme::menu_icon_fg()
                                                        },
                                                    ))
                                                    .accessibility_label("Chat info")
                                                    .tooltip("Chat info")
                                                    .on_click(cx.listener(
                                                        move |app, _, window, cx| {
                                                            app.toggle_info_panel(id, window, cx);
                                                        },
                                                    )),
                                            )
                                        })
                                        .children(chat_actions),
                                )
                                .into_any_element()
                        })
                        .children(pinned_banner.map(|banner| {
                            if reduce_motion {
                                div().child(banner).into_any_element()
                            } else {
                                div()
                                    .child(banner)
                                    .with_animation(
                                        "pinned-banner-fade",
                                        Animation::new(crate::theme::anim_duration(
                                            crate::theme::ANIM_FAST_MS,
                                        ))
                                        .with_easing(crate::theme::ease_out_cubic),
                                        |el, p| el.opacity(0.25 + 0.75 * p),
                                    )
                                    .into_any_element()
                            }
                        }))
                        .child(if self.pinned_list_open {
                            self.render_pinned_list(cx).into_any_element()
                        } else if self.message_search_list {
                            self.render_message_search_list(cx).into_any_element()
                        } else {
                            div()
                                .relative()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .overflow_hidden()
                                .child(
                                    img(crate::theme::wallpaper_asset_path())
                                        .size_full()
                                        .object_fit(ObjectFit::Cover)
                                        .absolute()
                                        .inset_0(),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .flex()
                                        .flex_col()
                                        .child({
                                            let history =
                                                history.flex_1().min_h_0().px(px(16.)).py(px(8.));
                                            match selected.filter(|_| !reduce_motion) {
                                                Some(chat) => history
                                                    .with_animation(
                                                        ("chat-open", chat as u64),
                                                        Animation::new(crate::theme::anim_duration(
                                                            crate::anim::APPEAR_MS,
                                                        ))
                                                        .with_easing(crate::theme::ease_out_cubic),
                                                        |el, p| el.opacity(p),
                                                    )
                                                    .into_any_element(),
                                                None => history.into_any_element(),
                                            }
                                        }),
                                )
                                .when_some(bot_start.and_then(|chat| self.bot_description(chat, cx)), |history, card| {
                                    history.child(div().id("bot-description-scroll").absolute().inset_0().overflow_y_scroll()
                                        .child(div().min_h_full().flex().flex_col().justify_center().py(px(16.)).child(card)))
                                })
                                .when(show_history_down, |history| {
                                    let return_to = self.chats.reply_return();
                                    let label = if return_to.is_some() {
                                        "Back to reply"
                                    } else {
                                        "Jump to bottom"
                                    };
                                    let down_button = div()
                                        .absolute()
                                        .right(px(HISTORY_DOWN_RIGHT))
                                        .bottom(px(HISTORY_DOWN_BOTTOM))
                                        .child(
                                            Button::new("jump-to-bottom")
                                                .ghost()
                                                .p_0()
                                                .size(px(HISTORY_DOWN_SIZE))
                                                .rounded_full()
                                                .bg(crate::theme::history_to_down_bg())
                                                .shadow(vec![BoxShadow {
                                                    color: crate::theme::history_to_down_shadow(),
                                                    offset: point(px(0.), px(2.)),
                                                    blur_radius: px(6.),
                                                    spread_radius: px(0.),
                                                    inset: false,
                                                }])
                                                .child(icons::render_sized(
                                                    TgIcon::HistoryDown,
                                                    HISTORY_DOWN_SIZE,
                                                    crate::theme::history_to_down_fg(),
                                                ))
                                                .accessibility_label(label)
                                                .tooltip(label)
                                                .loading(
                                                    return_to.is_some()
                                                        && self.chats.history_target() == return_to,
                                                )
                                                .disabled(
                                                    self.send_pending
                                                        || self.chats.history_target().is_some(),
                                                )
                                                .on_click(cx.listener(
                                                    |app, click: &ClickEvent, window, cx| {
                                                        if !click.modifiers().control
                                                            && let Some(target) =
                                                                app.chats.reply_return()
                                                        {
                                                            app.reveal_message(target, None, cx);
                                                            return;
                                                        }
                                                        app.jump_to_history_end(window, cx);
                                                    },
                                                )),
                                        )
                                        .when(unread > 0, |container| {
                                            container.child(
                                                div()
                                                    .absolute()
                                                    .top(px(-7.))
                                                    .right_0()
                                                    .min_w(px(DIALOG_UNREAD_HEIGHT))
                                                    .h(px(DIALOG_UNREAD_HEIGHT))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded_full()
                                                    .px_1()
                                                    .text_xs()
                                                    .font_weight(FontWeight::BOLD)
                                                    .bg(unread_background)
                                                    .text_color(unread_foreground)
                                                    .child(unread.to_string()),
                                            )
                                        });
                                    history.child(if reduce_motion {
                                        down_button.into_any_element()
                                    } else {
                                        down_button
                                            .with_animation(
                                                "history-down-pop",
                                                Animation::new(crate::theme::anim_duration(
                                                    crate::theme::ANIM_FAST_MS,
                                                ))
                                                .with_easing(crate::theme::ease_out_cubic),
                                                |el, p| el.opacity(p).mb(px(-12.0 * (1.0 - p))),
                                            )
                                            .into_any_element()
                                    })
                                })
                                .into_any_element()
                        })
                        .children(composer_header)
                        .when_some(selected.filter(|&chat| self.pinned_list_open && self.can_unpin_all(chat)), |pane, chat| {
                            pane.child(div().flex().justify_center().border_t_1().border_color(border).p_2()
                                .child(Button::new("unpin-all-messages").ghost()
                                    .label("Unpin all…")
                                    .disabled(self.pin_action_pending())
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        let entity = cx.weak_entity();
                                        window.open_alert_dialog(cx, move |alert, _, _| {
                                            let entity = entity.clone();
                                            alert.confirm().centered().width(px(DELETE_DIALOG_WIDTH))
                                                .title("Unpin all messages in this chat?")
                                                .ok_text("Unpin all").ok_variant(ButtonVariant::Danger)
                                                .cancel_text("Cancel")
                                                .on_ok(move |_, _, cx| {
                                                    let _ = entity.update(cx, |app, cx| app.unpin_all_messages(chat, cx));
                                                    true
                                                })
                                        });
                                    }))))
                        })
                        .when_some(self.active_download.as_ref(), |pane, download| {
                            let target = download.target;
                            let progress = 100. * download.received as f32
                                / download.size.max(1) as f32;
                            let status = if download.cancelling {
                                "Cancelling…".to_owned()
                            } else if download.received == 0 {
                                "Downloading…".to_owned()
                            } else {
                                format!("{progress:.0}%")
                            };
                            pane.child(
                                div()
                                    .flex_shrink_0()
                                    .border_t_1()
                                    .border_color(border)
                                    .px_3()
                                    .py_2()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .text_sm()
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .child(download.name.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_color(muted)
                                                            .child(status),
                                                    ),
                                            )
                                            .child(
                                                Progress::new("document-download-progress")
                                                    .h(px(FILE_PROGRESS_HEIGHT))
                                                    .w_full()
                                                    .accessibility_label("Download progress")
                                                    .loading(
                                                        download.received == 0
                                                            && !download.cancelling,
                                                    )
                                                    .value(progress),
                                            ),
                                    )
                                    .child(
                                        Button::new("cancel-document-download")
                                            .ghost()
                                            .small()
                                            .label("Cancel Download")
                                            .disabled(download.cancelling)
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                app.cancel_download(target, cx)
                                            })),
                                    ),
                            )
                        })
                        .when_some(
                            attachment.filter(|_| !editing && composer_visible),
                            |pane, (name, as_photo)| {
                                pane.child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .px_3()
                                        .py_2()
                                        .items_center()
                                        .child(div().flex_1().min_w_0().truncate().child(name))
                                        .when_some(as_photo, |row, as_photo| {
                                            row.child(
                                                Checkbox::new("send-image-as-document")
                                                    .label("Send as a document")
                                                    .checked(!as_photo)
                                                    .disabled(self.send_pending)
                                                    .on_change(cx.listener(|app, as_document: &bool, _, cx| {
                                                        app.set_attachment_as_photo(!*as_document, cx);
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("remove-attachment")
                                                .ghost()
                                                .label("Remove")
                                                .disabled(self.send_pending)
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.remove_attachment(cx)
                                                })),
                                        ),
                                )
                            },
                        )
                        .when(message_search_open, |pane| {
                            pane.child(self.render_message_search_controls(cx))
                        })
                        .when(selecting, |pane| pane.child(self.render_message_selection(cx)))
                        .when_some(
                            compose_block
                                .zip(selected)
                                .filter(|_| !message_search_open && !self.pinned_list_open && !selecting),
                            |pane, (block, chat)| pane.child(self.render_compose_block(block, chat, cx)),
                        )
                        .when_some(bot_start, |pane, chat| {
                            let start = Button::new("bot-start").ghost().w_full().h(px(46.)).bg(crate::theme::window_bg())
                                .disabled(self.send_pending).child(div().font_weight(FontWeight::SEMIBOLD).text_color(crate::theme::window_active_text()).child("Start"))
                                .on_click(cx.listener(move |app,_,_,cx| app.send_bot_text(chat,"/start".into(),None,cx)));
                            pane.child(crate::anim::enter(start, ("bot-start-bar",chat as u64), 0., 4., crate::theme::ANIM_FAST_MS, cx.reduce_motion()))
                        })
                        .when(composer_visible && !editing, |pane| pane.children(self.bot_command_list(cx)))
                        .when(composer_visible, |pane| {
                            pane.child(
                                div()
                                    .flex_shrink_0()
                                    .min_h(px(46.))
                                    .bg(crate::theme::window_bg())
                                    .border_t_1()
                                    .border_color(border)
                                    .px(px(6.))
                                    .py(px(4.))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when(!editing, |row| {
                                        row.child(
                                            Button::new("attach-file")
                                                .ghost()
                                                .p_0()
                                                .size(px(40.))
                                                .rounded_full()
                                                .accessibility_label("Attach file")
                                                .tooltip("Attach file")
                                                .child(icons::render(
                                                    TgIcon::Attach,
                                                    crate::theme::menu_icon_fg(),
                                                ))
                                                .disabled(
                                                    self.send_pending || self.file_picker_open,
                                                )
                                                .on_click(
                                                    cx.listener(|app, _, _, cx| {
                                                        app.attach_file(cx)
                                                    }),
                                                ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .key_context("PhoenixgramComposer")
                                            .capture_action(cx.listener(|app, _: &input::MoveUp, _, cx| app.move_bot_selection(false,cx)))
                                            .capture_action(cx.listener(|app, _: &input::MoveDown, _, cx| app.move_bot_selection(true,cx)))
                                            .capture_action(cx.listener(|app, _: &input::Escape, _, cx| app.hide_bot_suggestions(cx)))
                                            .capture_action(cx.listener(|app, _: &input::IndentInline, window, cx| app.select_bot_command(None,true,window,cx)))
                                            .capture_action(cx.listener(|app, action: &input::Enter, window, cx| {
                                                if !action.secondary && !action.shift { app.select_bot_command(None,false,window,cx); }
                                            }))
                                            .on_action(cx.listener(
                                                |app, _: &EditLastMessage, window, cx| {
                                                    app.edit_last_message(window, cx);
                                                },
                                            ))
                                            .on_action(cx.listener(
                                                |app, _: &ReplyToPreviousMessage, window, cx| {
                                                    app.move_reply(true, window, cx);
                                                },
                                            ))
                                            .on_action(cx.listener(
                                                |app, _: &ReplyToNextMessage, window, cx| {
                                                    app.move_reply(false, window, cx);
                                                },
                                            ))
                                            .on_action(cx.listener(
                                                |app, _: &CancelComposerAction, window, cx| {
                                                    if !app.dismiss_emoji_suggestions(cx) {
                                                        app.cancel_composer_action(window, cx);
                                                    }
                                                },
                                            ))
                                            .on_action(cx.listener(
                                                |app, _: &FormatBold, window, cx| {
                                                    app.apply_composer_format("**", window, cx);
                                                },
                                            ))
                                            .on_action(cx.listener(
                                                |app, _: &FormatItalic, window, cx| {
                                                    app.apply_composer_format("__", window, cx);
                                                },
                                            ))
                                            .on_action(cx.listener(
                                                |app, _: &FormatStrike, window, cx| {
                                                    app.apply_composer_format("~~", window, cx);
                                                },
                                            ))
                                            .on_action(cx.listener(
                                                |app, _: &FormatMono, window, cx| {
                                                    app.apply_composer_format("`", window, cx);
                                                },
                                            ))
                                            .on_action(cx.listener(
                                                |app, _: &FormatSpoiler, window, cx| {
                                                    app.apply_composer_format("||", window, cx);
                                                },
                                            ))
                                            .child(
                                                Input::new(&self.composer)
                                                    .appearance(false)
                                                    .bordered(false)
                                                    .focus_bordered(false)
                                                    .disabled(self.send_pending),
                                            ),
                                    )
                                    .when(!editing, |row| row.children(self.bot_controls(cx)))
                                    .child(
                                        Button::new("toggle-emoji-picker")
                                            .ghost()
                                            .p_0()
                                            .size(px(40.))
                                            .rounded_full()
                                            .accessibility_label("Emoji")
                                            .tooltip("Emoji")
                                            .child(icons::render(
                                                TgIcon::Emoji,
                                                if self.emoji_picker_open {
                                                    crate::theme::window_active()
                                                } else {
                                                    crate::theme::menu_icon_fg()
                                                },
                                            ))
                                            .disabled(self.send_pending)
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                app.emoji_picker_open = !app.emoji_picker_open;
                                                if app.emoji_picker_open {
                                                    app.ensure_picker_media_loaded();
                                                    app.emoji_picker_focus.focus(window, cx);
                                                } else {
                                                    app.focus_composer(window, cx);
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("send")
                                            .ghost()
                                            .p_0()
                                            .size(px(40.))
                                            .rounded_full()
                                            .accessibility_label(if editing { "Save" } else { "Send" })
                                            .tooltip(if editing { "Save" } else { "Send" })
                                            .child(if editing {
                                                icons::render(
                                                    TgIcon::Save,
                                                    if composer_has_content {
                                                        crate::theme::window_active()
                                                    } else {
                                                        crate::theme::menu_icon_fg()
                                                    },
                                                )
                                            } else {
                                                icons::render(
                                                    TgIcon::Send,
                                                    if composer_has_content {
                                                        crate::theme::window_active()
                                                    } else {
                                                        crate::theme::menu_icon_fg()
                                                    },
                                                )
                                            })
                                            .disabled(self.send_pending || self.file_picker_open)
                                            .on_click(
                                                cx.listener(|app, _, _, cx| app.send_message(cx)),
                                            ),
                                    ),
                            )
                        })
                    })
                    .when(composer_visible && !editing && !self.emoji_picker_open, |pane| pane.children(self.bot_panel(cx)))
                    .when_some(self.error.clone(), |pane, error| {
                        pane.child(div().px_4().py_2().text_color(danger).child(error))
                    })
                    .when(self.emoji_picker_open && composer_visible && selected.is_some(), |pane| {
                        pane.child(self.render_emoji_picker(cx))
                    })
                    .when(
                        !self.emoji_picker_open && composer_visible && selected.is_some(),
                        |pane| pane.children(self.render_emoji_suggestions(cx)),
                    ),
            )
            .when_some(self.render_info_panel(now_unix, columns.third, viewport.width.into(), f32::from(viewport.height) - WINDOW_TITLE_HEIGHT, cx), |layout, panel| {
                layout.child(panel)
            })
            .when(self.settings_state.is_visible(), |layout| {
                if let Some(page) = self.settings_page {
                    layout.child(self.render_settings_workspace(page, cx))
                } else {
                    layout
                }
            })
            .when(self.profile.avatar_lightbox.is_some(), |layout| {
                layout.child(self.render_profile_avatar_viewer(cx))
            })
            .when(self.main_menu_state.is_visible(), |layout| {
                layout.child(self.render_main_menu_drawer(cx))
            })
    }

    /// Telegram Desktop's `SuggestionsWidget` above the field: 40 px cells
    /// (`emojiSuggestionSize`) with 24 px emoji, `emojiSuggestionsPadding`, and a
    /// 240 px scrolled width past seven results.
    fn render_emoji_suggestions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const CELL: f32 = 40.;
        const PADDING: f32 = 8.;
        let (_, results) = self.emoji_suggestions(cx)?;
        let selected = self.emoji_suggest_selected;
        let scrolled = results.len() > 7;
        let strip = div()
            .id("emoji-suggestions")
            .occlude()
            .absolute()
            .left(px(52.))
            .bottom(px(50.))
            .when(scrolled, |strip| strip.w(px(240. + 2. * PADDING)))
            .rounded(px(6.))
            .bg(crate::theme::window_bg())
            .border_1()
            .border_color(crate::theme::border_color())
            .shadow(vec![BoxShadow {
                color: rgba(0x00_00_00_26).into(),
                offset: point(px(0.), px(2.)),
                blur_radius: px(8.),
                spread_radius: px(0.),
                inset: false,
            }])
            .py(px(PADDING))
            .child(
                div()
                    .id("emoji-suggestions-scroll")
                    .overflow_x_scroll()
                    .px(px(PADDING))
                    .flex()
                    .children(results.into_iter().enumerate().map(|(position, index)| {
                        div()
                            .id(("emoji-suggestion", position))
                            .flex_shrink_0()
                            .size(px(CELL))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected == Some(position), |cell| {
                                cell.bg(crate::theme::window_hover())
                            })
                            .hover(|cell| cell.bg(crate::theme::window_hover()))
                            .child(crate::emoji::image(index, crate::emoji::PANEL_EMOJI_SIZE))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.choose_emoji_suggestion(Some(position), window, cx);
                                app.focus_composer(window, cx);
                            }))
                    })),
            );
        // InnerDropdown fades in when the suggestions appear.
        Some(if cx.reduce_motion() {
            strip.into_any_element()
        } else {
            strip
                .with_animation(
                    "emoji-suggestions-open",
                    Animation::new(crate::theme::anim_duration(crate::theme::ANIM_FAST_MS))
                        .with_easing(crate::theme::ease_out_cubic),
                    |el, p| el.opacity(p),
                )
                .into_any_element()
        })
    }

    fn render_emoji_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let section = self.media_thumbs.picker_section;
        let reduce_motion = cx.reduce_motion();
        let owner = cx.weak_entity();

        let body_el = match section {
            PickerSection::Emoji => self.render_emoji_panel(cx),
            PickerSection::Stickers => {
                let stickers = self.media_thumbs.recent_stickers.clone();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(36.))
                            .px(px(12.))
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(crate::theme::border_color())
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(crate::theme::window_bold_foreground())
                                    .child("Stickers"),
                            )
                            .child(
                                Button::new("close-stickers-picker")
                                    .small()
                                    .ghost()
                                    .p_0()
                                    .size(px(28.))
                                    .rounded_full()
                                    .child(icons::render_sized(
                                        TgIcon::Close,
                                        20.,
                                        crate::theme::menu_icon_fg(),
                                    ))
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.emoji_picker_open = false;
                                        app.focus_composer(window, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(if stickers.is_empty() {
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.))
                            .text_color(crate::theme::window_subtext())
                            .child("Loading stickers…")
                            .into_any_element()
                    } else {
                        div()
                            .id("stickers-picker-grid")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p(px(8.))
                            .flex()
                            .flex_wrap()
                            .content_start()
                            .gap(px(6.))
                            .children(stickers.into_iter().map(|doc| {
                                let send_doc = doc.clone();
                                let tile =
                                    self.render_media_thumb_box(&doc, 58., 58., owner.clone());
                                div()
                                    .id(("picker-sticker", doc.doc_id as u64))
                                    .size(px(62.))
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(crate::theme::window_hover()))
                                    .child(tile)
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.send_sticker_or_gif(send_doc.clone(), cx);
                                    }))
                            }))
                            .into_any_element()
                    })
                    .into_any_element()
            }
            PickerSection::Gifs => {
                let gifs = self.media_thumbs.saved_gifs.clone();
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(36.))
                            .px(px(12.))
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(crate::theme::border_color())
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(crate::theme::window_bold_foreground())
                                    .child("Saved GIFs"),
                            )
                            .child(
                                Button::new("close-gifs-picker")
                                    .small()
                                    .ghost()
                                    .p_0()
                                    .size(px(28.))
                                    .rounded_full()
                                    .child(icons::render_sized(
                                        TgIcon::Close,
                                        20.,
                                        crate::theme::menu_icon_fg(),
                                    ))
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.emoji_picker_open = false;
                                        app.focus_composer(window, cx);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(if gifs.is_empty() {
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.))
                            .text_color(crate::theme::window_subtext())
                            .child("No saved GIFs yet")
                            .into_any_element()
                    } else {
                        div()
                            .id("gifs-picker-grid")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p(px(8.))
                            .flex()
                            .flex_wrap()
                            .content_start()
                            .gap(px(6.))
                            .children(gifs.into_iter().map(|doc| {
                                let send_doc = doc.clone();
                                let tile =
                                    self.render_media_thumb_box(&doc, 104., 82., owner.clone());
                                div()
                                    .id(("picker-gif", doc.doc_id as u64))
                                    .w(px(106.))
                                    .h(px(84.))
                                    .rounded(px(6.))
                                    .overflow_hidden()
                                    .bg(crate::theme::filter_input_inactive_bg())
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.opacity(0.88))
                                    .child(tile)
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.send_sticker_or_gif(send_doc.clone(), cx);
                                    }))
                            }))
                            .into_any_element()
                    })
                    .into_any_element()
            }
        };

        let picker = div()
            .id("emoji-picker-popover")
            .occlude()
            .track_focus(&self.emoji_picker_focus)
            .key_context("PhoenixgramEmojiPicker")
            .on_action(cx.listener(|app, _: &CloseEmojiPicker, window, cx| {
                app.emoji_picker_open = false;
                app.focus_composer(window, cx);
                cx.notify();
            }))
            .absolute()
            .right(px(12.))
            .bottom(px(54.))
            .w(px(356.))
            .h(px(356.))
            .rounded(px(10.))
            .bg(crate::theme::window_bg())
            .border_1()
            .border_color(crate::theme::border_color())
            .shadow(vec![BoxShadow {
                color: rgba(0x00_00_00_33).into(),
                offset: point(px(0.), px(4.)),
                blur_radius: px(16.),
                spread_radius: px(0.),
                inset: false,
            }])
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                // `emojiTabs` (defaultTabsSlider): 43 px, semibold labels at labelTop 12 px,
                // and a 6 px bar at barTop 40 px clipped to 3 px under the active label.
                div().h(px(43.)).flex_shrink_0().flex().children(
                    [
                        ("picker-tab-emoji", PickerSection::Emoji, "Emoji"),
                        ("picker-tab-stickers", PickerSection::Stickers, "Stickers"),
                        ("picker-tab-gifs", PickerSection::Gifs, "GIFs"),
                    ]
                    .into_iter()
                    .map(|(id, target_sec, label)| {
                        let active = section == target_sec;
                        div()
                            .id(id)
                            .flex_1()
                            .h_full()
                            .cursor_pointer()
                            .flex()
                            .justify_center()
                            .hover(|s| s.bg(crate::theme::window_hover()))
                            .child(
                                div()
                                    .relative()
                                    .h_full()
                                    .pt(px(12.))
                                    .overflow_hidden()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if active {
                                        crate::theme::window_active_text()
                                    } else {
                                        crate::theme::window_subtext()
                                    })
                                    .child(label)
                                    .when(active, |tab| {
                                        tab.child(
                                            div()
                                                .absolute()
                                                .left_0()
                                                .right_0()
                                                .top(px(40.))
                                                .h(px(6.))
                                                .rounded(px(2.))
                                                .bg(crate::theme::window_active()),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.media_thumbs.picker_section = target_sec;
                                app.emoji_panel.tones_for = None;
                                app.ensure_picker_media_loaded();
                                cx.notify();
                            }))
                    }),
                ),
            )
            .child(body_el);

        if reduce_motion {
            picker.into_any_element()
        } else {
            picker
                .with_animation(
                    "emoji-picker-open",
                    Animation::new(crate::theme::anim_duration(crate::theme::ANIM_FAST_MS))
                        .with_easing(crate::theme::ease_out_cubic),
                    |el, p| el.opacity(p).mb(px(-8.0 * (1.0 - p))),
                )
                .into_any_element()
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum TextClickAction {
    OpenUrl(String),
    BotCommand(String),
    Mention(String),
    NamedPeer(i64, String),
    ToggleSpoiler,
}

type RichHighlights = (
    Vec<(std::ops::Range<usize>, HighlightStyle)>,
    Vec<std::ops::Range<usize>>,
    Vec<TextClickAction>,
);

fn build_rich_highlights(
    body: &str,
    spacer_range: std::ops::Range<usize>,
    entities: &[crate::session::TextEntity],
    spoiler_revealed: bool,
    outgoing: bool,
) -> RichHighlights {
    use crate::session::TextEntityKind;

    let body_len = body.len();
    let hidden_spacer = HighlightStyle {
        fade_out: Some(1.),
        ..Default::default()
    };
    if entities.is_empty() || body_len == 0 {
        return (vec![(spacer_range, hidden_spacer)], Vec::new(), Vec::new());
    }

    let valid_entities: Vec<_> = entities
        .iter()
        .filter(|e| {
            e.start < e.end
                && e.end <= body_len
                && body.is_char_boundary(e.start)
                && body.is_char_boundary(e.end)
        })
        .collect();
    if valid_entities.is_empty() {
        return (vec![(spacer_range, hidden_spacer)], Vec::new(), Vec::new());
    }

    let mut boundaries = Vec::with_capacity(valid_entities.len() * 2 + 2);
    boundaries.push(0);
    boundaries.push(body_len);
    for entity in &valid_entities {
        boundaries.push(entity.start);
        boundaries.push(entity.end);
    }
    boundaries.sort_unstable();
    boundaries.dedup();

    let link_color: Hsla = crate::theme::window_active_text();
    let code_bg: Hsla = if crate::theme::is_night_mode() {
        rgba(0xff_ff_ff_14).into()
    } else if outgoing {
        rgba(0x4f_9c_46_1a).into()
    } else {
        rgba(0x00_00_00_0e).into()
    };
    let spoiler_bg: Hsla = if outgoing {
        rgba(0x4f_9c_46_42).into()
    } else {
        rgba(0x70_75_79_42).into()
    };
    let spoiler_revealed_bg: Hsla = rgba(0x70_75_79_18).into();

    let mut highlights = Vec::new();
    let mut clickable_ranges = Vec::new();
    let mut click_actions = Vec::new();

    for window in boundaries.windows(2) {
        let seg_start = window[0];
        let seg_end = window[1];
        if seg_start >= seg_end {
            continue;
        }
        let mut style = HighlightStyle::default();
        let mut has_style = false;
        let mut hidden_by_spoiler = false;
        let mut seg_link = None;

        for entity in &valid_entities {
            if entity.start <= seg_start && seg_end <= entity.end {
                has_style = true;
                match &entity.kind {
                    TextEntityKind::Bold => style.font_weight = Some(FontWeight::BOLD),
                    TextEntityKind::Italic => style.font_style = Some(FontStyle::Italic),
                    TextEntityKind::Underline => {
                        style.underline = Some(UnderlineStyle {
                            thickness: px(1.),
                            color: None,
                            wavy: false,
                        });
                    }
                    TextEntityKind::Strike => {
                        style.strikethrough = Some(StrikethroughStyle {
                            thickness: px(1.),
                            color: None,
                        });
                    }
                    TextEntityKind::Code | TextEntityKind::Pre => {
                        style.background_color = Some(code_bg);
                        style.color = Some(if outgoing {
                            crate::theme::msg_out_mono()
                        } else {
                            crate::theme::msg_in_mono()
                        });
                    }
                    TextEntityKind::Spoiler => {
                        if !spoiler_revealed {
                            hidden_by_spoiler = true;
                            style.fade_out = Some(1.);
                            style.background_color = Some(spoiler_bg);
                        } else if style.background_color.is_none() {
                            style.background_color = Some(spoiler_revealed_bg);
                        }
                    }
                    TextEntityKind::Link(url) => {
                        seg_link = Some(TextClickAction::OpenUrl(url.clone()));
                    }
                    TextEntityKind::Mention(name) => {
                        seg_link = Some(TextClickAction::Mention(name.clone()))
                    }
                    TextEntityKind::NamedPeer(id, name) => {
                        seg_link = Some(TextClickAction::NamedPeer(*id, name.clone()))
                    }
                    TextEntityKind::BotCommand(command) => {
                        seg_link = Some(TextClickAction::BotCommand(command.clone()));
                    }
                    TextEntityKind::CustomEmoji(_) => {}
                }
            }
        }

        if let Some(url) = seg_link
            && !hidden_by_spoiler
        {
            style.color = Some(link_color);
            if style.underline.is_none() {
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(link_color),
                    wavy: false,
                });
            }
            clickable_ranges.push(seg_start..seg_end);
            click_actions.push(url);
        }
        if hidden_by_spoiler {
            clickable_ranges.push(seg_start..seg_end);
            click_actions.push(TextClickAction::ToggleSpoiler);
        }
        if has_style {
            highlights.push((seg_start..seg_end, style));
        }
    }

    highlights.push((spacer_range, hidden_spacer));
    (highlights, clickable_ranges, click_actions)
}

/// Icons, colors, and rules of one `Ui::PeerBadge` descriptor.
pub(crate) struct PeerBadgeStyle {
    verified_star: TgIcon,
    verified_check: TgIcon,
    premium: TgIcon,
    icon_width: f32,
    line_height: f32,
    verified_bg: Hsla,
    verified_fg: Hsla,
    premium_fg: Hsla,
    scam: Hsla,
    /// The top bar and profile show the emoji status next to the verified check.
    both_verify_and_status: bool,
}

impl PeerBadgeStyle {
    /// `dialogsVerifiedIcon`, `dialogsPremiumIcon`, and their active variants.
    pub(crate) fn dialogs(active: bool, active_bg: Hsla) -> Self {
        let verified_bg = if active {
            white()
        } else {
            crate::theme::window_active()
        };
        Self {
            verified_star: TgIcon::DialogVerifiedStar,
            verified_check: TgIcon::DialogVerifiedCheck,
            premium: TgIcon::DialogPremium,
            icon_width: 18.,
            line_height: DIALOG_LINE_HEIGHT,
            verified_bg,
            verified_fg: if active { active_bg } else { white() },
            premium_fg: verified_bg,
            scam: crate::theme::dialog_draft_fg(active),
            both_verify_and_status: false,
        }
    }

    /// `TopBarWidget::paintTopBar` badge.
    pub(crate) fn top_bar() -> Self {
        Self {
            scam: crate::theme::attention_button_fg(),
            line_height: MSG_LINE_HEIGHT,
            both_verify_and_status: true,
            ..Self::dialogs(false, white())
        }
    }

    /// `infoPeerBadge`: `profile_verified_star`, `profile_premium`.
    pub(crate) fn profile() -> Self {
        Self {
            verified_star: TgIcon::ProfileVerifiedStar,
            verified_check: TgIcon::ProfileVerifiedCheck,
            premium: TgIcon::ProfilePremium,
            line_height: 22.,
            scam: crate::theme::attention_button_fg(),
            both_verify_and_status: true,
            ..Self::dialogs(false, white())
        }
    }
}

/// `Ui::PeerBadge::drawGetWidth`: a SCAM or FAKE label, otherwise the emoji
/// status, the verified check, or the Premium star after a peer name.
pub(crate) fn peer_badges(
    dialog: &crate::session::Dialog,
    style: &PeerBadgeStyle,
) -> Vec<AnyElement> {
    if dialog.is_self {
        return Vec::new();
    }
    if let Some(badge) = dialog.badge {
        // DrawTextBadge: dialogsScamFont 9 px semibold, padding (2, 0), radius 2,
        // dialogsScamSkip 4 after the name.
        return vec![
            div()
                .flex_shrink_0()
                .ml(px(4.))
                .px(px(2.))
                .border_1()
                .rounded(px(2.))
                .border_color(style.scam)
                .text_color(style.scam)
                .text_size(px(9.))
                .line_height(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(badge.label())
                .into_any_element(),
        ];
    }
    let paint_verify =
        dialog.verified && (style.both_verify_and_status || dialog.emoji_status.is_none());
    let paint_emoji = dialog
        .emoji_status
        .filter(|_| !paint_verify || style.both_verify_and_status);
    let paint_star = dialog.premium && dialog.emoji_status.is_none() && !paint_verify;
    let mut badges = Vec::new();
    if let Some(doc_id) = paint_emoji {
        // drawPremiumEmojiStatus: the 20 px emoji sits 2 px right of the icon slot
        // and takes the icon width plus 4 px.
        const STATUS: f32 = 20.;
        badges.push(
            div()
                .relative()
                .flex_shrink_0()
                .w(px(style.icon_width + 4.))
                .h(px(style.line_height))
                .child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .top(px((style.line_height - STATUS) / 2.))
                        .child(crate::custom_emoji::element(
                            doc_id,
                            STATUS,
                            style.premium_fg,
                            crate::custom_emoji::status_playback(),
                        )),
                )
                .into_any_element(),
        );
    }
    if paint_verify {
        badges.push(
            div()
                .relative()
                .flex_shrink_0()
                .child(icons::render(style.verified_star, style.verified_bg))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .child(icons::render(style.verified_check, style.verified_fg)),
                )
                .into_any_element(),
        );
    } else if paint_star {
        badges.push(
            div()
                .flex_shrink_0()
                .child(icons::render(style.premium, style.premium_fg))
                .into_any_element(),
        );
    }
    badges
}

/// Byte ranges and document IDs of `messageEntityCustomEmoji` entities.
fn custom_emoji_ranges(
    entities: &[crate::session::TextEntity],
) -> Vec<(std::ops::Range<usize>, i64)> {
    entities
        .iter()
        .filter_map(|entity| match entity.kind {
            crate::session::TextEntityKind::CustomEmoji(doc_id) => {
                Some((entity.start..entity.end, doc_id))
            }
            _ => None,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn inline_text_with_timestamp(
    target: crate::session::MessageKey,
    body: &str,
    entities: &[crate::session::TextEntity],
    spoiler_revealed: bool,
    outgoing: bool,
    status_row: AnyElement,
    status_spacer: &str,
    owner: WeakEntity<Phoenixgram>,
) -> impl IntoElement {
    let mut display = String::with_capacity(body.len() + status_spacer.len());
    display.push_str(body);
    display.push_str(status_spacer);
    let start = body.len();
    let end = display.len();
    let (highlights, clickable_ranges, click_actions) =
        build_rich_highlights(body, start..end, entities, spoiler_revealed, outgoing);
    let prepared = crate::emoji::Prepared::with_custom(
        &display,
        MSG_FONT_SIZE,
        &custom_emoji_ranges(entities),
    );
    let highlights = highlights
        .into_iter()
        .map(|(range, style)| (prepared.map_range(&range), style))
        .filter(|(range, _)| !range.is_empty())
        .collect::<Vec<_>>();
    let clickable_ranges = clickable_ranges
        .iter()
        .map(|range| prepared.map_range(range))
        .collect::<Vec<_>>();
    let hidden_emoji = clickable_ranges
        .iter()
        .zip(&click_actions)
        .filter(|(_, action)| **action == TextClickAction::ToggleSpoiler)
        .map(|(range, _)| range.clone())
        .collect::<Vec<_>>();
    let styled = StyledText::new(prepared.display.clone()).with_highlights(highlights);
    let layout = styled.layout().clone();
    let text_el = if clickable_ranges.is_empty() {
        styled.into_any_element()
    } else {
        InteractiveText::new(
            SharedString::from(format!("msg-text-{}-{}", target.chat, target.id)),
            styled,
        )
        .on_click(clickable_ranges, move |index, window, cx| {
            let Some(action) = click_actions.get(index) else {
                return;
            };
            match action {
                TextClickAction::OpenUrl(url) => cx.open_url(url),
                TextClickAction::Mention(name) => {
                    let _ = owner.update(cx, |app, cx| app.resolve_mention(name, window, cx));
                }
                TextClickAction::NamedPeer(id, name) => {
                    let _ =
                        owner.update(cx, |app, cx| app.show_peer_profile(*id, name.clone(), cx));
                }
                TextClickAction::BotCommand(cmd) => {
                    let _ = owner.update(cx, |app, cx| {
                        if app.chats.message_at(target).is_some()
                            && app.selected_messages.is_empty()
                        {
                            app.send_bot_text(target.chat, cmd.clone(), None, cx);
                        }
                    });
                }
                TextClickAction::ToggleSpoiler => {
                    let _ = owner.update(cx, |app, cx| app.toggle_spoiler(target, cx));
                }
            }
        })
        .into_any_element()
    };
    let text_el = if prepared.has_emoji() {
        prepared
            .overlay(text_el, layout, hidden_emoji)
            .into_any_element()
    } else {
        text_el
    };
    // The info sits msgDateDelta (2, 5) outside the text box, i.e. 9 px from the
    // bubble's right edge and 3 px above its bottom edge.
    div()
        .relative()
        .w_full()
        .text_size(px(MSG_FONT_SIZE))
        .line_height(px(MSG_LINE_HEIGHT))
        .text_color(crate::theme::window_fg())
        .child(text_el)
        .child(
            div()
                .absolute()
                .right(px(-MSG_DATE_DELTA_X))
                .bottom(px(-MSG_DATE_DELTA_Y))
                .child(status_row),
        )
}

/// Invisible text appended to a message body so its last line keeps room for the
/// bottom info, like Telegram Desktop's skip block (`msgDateSpace + info width -
/// msgDateDelta.x`). Open Sans no-break spaces are 532 / 2048 em wide.
fn message_info_spacer(views: Option<&str>, pinned: bool, date_text: &str, checks: bool) -> String {
    const NBSP: char = '\u{00A0}';
    let nbsp_width = MSG_DATE_FONT_SIZE * 532. / 2048.;
    let gap = |width: f32| {
        std::iter::repeat_n(NBSP, (width / nbsp_width).round() as usize).collect::<String>()
    };
    let mut spacer = String::from(" ");
    spacer.push_str(&gap(MSG_DATE_SPACE - MSG_DATE_DELTA_X - nbsp_width));
    if let Some(views) = views {
        spacer.push_str(&gap(HISTORY_VIEWS_WIDTH));
        spacer.push_str(views);
        spacer.push_str(&gap(HISTORY_VIEWS_SPACE));
    }
    if pinned {
        spacer.push_str(&gap(HISTORY_PIN_WIDTH));
    }
    spacer.extend(date_text.chars().map(|c| if c == ' ' { NBSP } else { c }));
    if checks {
        spacer.push_str(&gap(HISTORY_SEND_STATE_SPACE));
    }
    spacer
}

fn render_reaction_pills(
    target: crate::session::MessageKey,
    reactions: &[crate::session::MessageReaction],
    outgoing: bool,
    has_photo: bool,
    status: Option<AnyElement>,
    owner: WeakEntity<Phoenixgram>,
) -> impl IntoElement {
    let pills = reactions.iter().map(|reaction| {
        let id = reaction.id.clone();
        let owner = owner.clone();
        let bg: Hsla = if reaction.chosen {
            if outgoing && !crate::theme::is_night_mode() {
                rgb(0x4f_ae_4e).into()
            } else {
                crate::theme::window_active()
            }
        } else if crate::theme::is_night_mode() {
            rgba(0x71_ba_fa_24).into()
        } else if outgoing {
            rgba(0x4f_9c_46_20).into()
        } else {
            rgba(0x40_a7_e3_1f).into()
        };
        let fg: Hsla = if reaction.chosen {
            white()
        } else if outgoing && !crate::theme::is_night_mode() {
            rgb(0x3a_8c32).into()
        } else {
            crate::theme::window_active_text()
        };
        div()
            .id(SharedString::from(format!(
                "reaction-{}-{}-{}",
                target.chat,
                target.id,
                reaction.id.key()
            )))
            .h(px(24.))
            .rounded_full()
            .px(px(8.))
            .bg(bg)
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .child(match &reaction.id {
                // reactionInlineSize: 18 px.
                crate::session::ReactionId::CustomEmoji(doc_id) => crate::custom_emoji::element(
                    *doc_id,
                    crate::emoji::TEXT_EMOJI_SIZE,
                    fg,
                    crate::custom_emoji::chat_playback(),
                ),
                crate::session::ReactionId::Emoji(emoji) => crate::emoji::find_index(emoji)
                    .map_or_else(
                        || {
                            div()
                                .text_size(px(13.))
                                .child(emoji.clone())
                                .into_any_element()
                        },
                        |index| crate::emoji::image(index, crate::emoji::TEXT_EMOJI_SIZE),
                    ),
                crate::session::ReactionId::Paid => {
                    div().text_size(px(13.)).child("⭐").into_any_element()
                }
            })
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(reaction.count.to_string()),
            )
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |app, cx| {
                    app.send_reaction(target, Some(id.clone()), cx);
                });
            })
    });
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap(px(4.))
        .when(has_photo, |row| row.px(px(11.)).pb(px(6.)).pt(px(2.)))
        .when(!has_photo, |row| row.pt(px(3.)))
        .items_end()
        .children(pills)
        .children(status.map(|status| {
            div()
                .ml_auto()
                .pl(px(MSG_DATE_SPACE - MSG_DATE_DELTA_X))
                .mr(px(-MSG_DATE_DELTA_X))
                .mb(px(-MSG_DATE_DELTA_Y + 2.))
                .child(status)
        }))
}

fn qr_canvas(qr: Rc<QrCode>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let width = qr.width();
            let module = (bounds.size.width / (width + 8) as f32).floor();
            let code_size = module * (width + 8) as f32;
            let inset = (bounds.size.width - code_size) / 2. + module * 4.;
            window.paint_quad(fill(bounds, white()));
            for y in 0..width {
                for x in 0..width {
                    if qr[(x, y)] == Color::Dark {
                        let corner = bounds.origin
                            + point(inset + module * x as f32, inset + module * y as f32);
                        window.paint_quad(fill(Bounds::new(corner, size(module, module)), black()));
                    }
                }
            }
        },
    )
    .size(px(QR_WIDTH))
    .flex_shrink_0()
}
