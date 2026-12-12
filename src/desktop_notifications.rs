//! Telegram Desktop's own notification popups (`window/notifications_manager_default.cpp`,
//! `window/window.style`).
//!
//! `Manager::moveWidgets` keeps the newest 320 x 80 popup above the bottom-right corner
//! of the work area and shifts older ones up by their height plus `notifyDeltaY`,
//! animating over `notifyFastAnim`. With two or more popups a "Hide all" button sits
//! above the stack. A popup shows the chat photo, chat type icon and name, a two-line
//! preview in `dialogsTextFg` with the group sender in `dialogsTextFgService`, an
//! always visible close button, and on hover a REPLY button that grows the popup by
//! an inline reply field. Popups wait `notifyWaitLongHide`, then fade the whole
//! window over `notifySlowHide` with `easeInCirc`; hovering any popup stops the fade
//! and leaving starts it again.

use std::time::Duration;

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, AnyWindowHandle, App, AppContext as _, Bounds,
    Context, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowKind, WindowOptions,
    component::input::{Input, InputEvent, InputState},
    div, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder as _,
    px, size,
};

use crate::{
    Phoenixgram,
    icons::{self, TgIcon},
    session::{ChatKind, Message, MessageKey},
};

/// `notifyWidth`, `notifyMinHeight`, `notifyDeltaX`, `notifyDeltaY`, `notifyBorderWidth`.
const WIDTH: f32 = 320.;
const HEIGHT: f32 = 80.;
const DELTA_X: f32 = 6.;
const DELTA_Y: f32 = 7.;
const BORDER: f32 = 1.;
/// `notifyHideAllHeight`.
const HIDE_ALL_HEIGHT: f32 = 36.;
/// `notifyPhotoSize`, `notifyPhotoPos`, `notifyTextLeft`, `notifyTextTop`, `notifyItemTop`.
const PHOTO: f32 = 62.;
const PHOTO_POS: f32 = 9.;
const TEXT_LEFT: f32 = 12.;
const TEXT_TOP: f32 = 7.;
const ITEM_TOP: f32 = 12.;
/// `semiboldFont->height` and `dialogsTextFont->height` at 13 px.
const LINE: f32 = 18.;
/// `notifyClose` (30 x 30, icon at 10, 10) placed by `notifyClosePos`.
const CLOSE_SIZE: f32 = 30.;
const CLOSE_RIGHT: f32 = 1.;
const CLOSE_TOP: f32 = 2.;
/// `dialogsChatTypeSkip`.
const CHAT_TYPE_SKIP: f32 = 3.;
/// `defaultBoxButton` (height 34, textTop 7, width -30) and `_replyPadding`.
const REPLY_HEIGHT: f32 = 34.;
const REPLY_PADDING_X: f32 = 15.;
const REPLY_MARGIN: f32 = HEIGHT - PHOTO_POS - PHOTO;
/// `notifyFadeRight` width.
const FADE_WIDTH: f32 = 40.;
/// `notifySendReply` (36 x 36) and the reply area height.
const SEND_SIZE: f32 = 36.;
const REPLY_AREA: f32 = SEND_SIZE + BORDER;
/// `notifyWaitLongHide`, `notifySlowHide`, `notifyFastAnim`, `notifyActionsDuration`.
const WAIT_LONG_HIDE: Duration = Duration::from_millis(3000);
const SLOW_HIDE: Duration = Duration::from_millis(4000);
const FAST_ANIM: Duration = Duration::from_millis(150);
const ACTIONS_DURATION: Duration = Duration::from_millis(200);
const SHIFT_STEPS: u32 = 8;
/// Telegram Desktop's default notification count.
const MAX_SHOWN: usize = 3;

struct Popup {
    handle: WindowHandle<NotificationView>,
    height: f32,
}

#[derive(Default)]
pub(crate) struct DesktopNotifications {
    /// Oldest first; the last popup sits at the bottom.
    shown: Vec<Popup>,
    hide_all: Option<WindowHandle<HideAllButton>>,
    /// Bumped by every relayout so stale shift animations stop.
    layout_seq: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// `Widget` construction: fade in over `notifyFastAnim`.
    Appearing,
    Shown,
    /// `hideStop`: back to full opacity from where the slow fade was.
    Restoring {
        seq: u64,
        from: f32,
    },
    /// `hideSlow`: `notifySlowHide` with `easeInCirc`.
    Hiding(u64),
    /// `hideFast`: `notifyFastAnim` linear, then the popup is removed.
    Closing(u64),
}

/// `toggleActionButtons`: the REPLY area fades in and out over `notifyActionsDuration`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Actions {
    Hidden,
    Showing(u64),
    Leaving(u64),
}

/// Desktop never shows text without also showing the chat identity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum NotifyView {
    #[default]
    Preview,
    Name,
    Nothing,
}

impl NotifyView {
    pub(crate) fn toggle_name(self) -> Self {
        if self == Self::Nothing {
            Self::Name
        } else {
            Self::Nothing
        }
    }
    pub(crate) fn toggle_text(self) -> Self {
        if self == Self::Preview {
            Self::Name
        } else {
            Self::Preview
        }
    }
    pub(crate) fn title(self, title: &str) -> &str {
        if self == Self::Nothing {
            "Phoenixgram"
        } else {
            title
        }
    }
    pub(crate) fn text(self, text: &str) -> &str {
        if self == Self::Preview {
            text
        } else {
            "You have a new message"
        }
    }
}

pub(crate) fn logo(side: f32) -> impl IntoElement {
    gpui_kit::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let pixels = (side * window.scale_factor()).round() as u32;
            if let Some(image) = crate::theme::cached_brand_avatar(pixels) {
                let _ = window.paint_image(bounds, bounds, Default::default(), image, 0, false);
            }
        },
    )
    .size(px(side))
}

#[derive(Clone)]
struct Content {
    target: MessageKey,
    title: SharedString,
    sender: Option<SharedString>,
    text: SharedString,
    chat_type: Option<TgIcon>,
    owner: WeakEntity<Phoenixgram>,
    main_window: AnyWindowHandle,
}

pub(crate) struct NotificationView {
    content: Content,
    phase: Phase,
    hide_seq: u64,
    hide_started: Option<std::time::Instant>,
    actions: Actions,
    hovered: bool,
    reply: Option<(Entity<InputState>, Subscription)>,
}

pub(crate) struct HideAllButton {
    owner: WeakEntity<Phoenixgram>,
}

/// The preview text (`HistoryItem::toPreview`) without the group sender prefix.
fn preview(message: &Message) -> String {
    if !message.text.trim().is_empty() {
        message
            .text
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ")
    } else if let Some(thumb) = message.media_thumb.as_deref() {
        if thumb.is_sticker {
            format!("{} Sticker", thumb.emoji).trim().to_owned()
        } else if thumb.is_gif {
            "GIF".into()
        } else {
            "Video".into()
        }
    } else if message.photo.is_some() {
        "Photo".into()
    } else if let Some(document) = &message.document {
        document.name.clone()
    } else if let Some(poll) = &message.poll {
        format!("📊 {}", poll.question)
    } else {
        "Message".into()
    }
}

fn popup_options(bounds: Bounds<Pixels>, focus: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        // The fade reveals the desktop like Qt's `setWindowOpacity`.
        window_background: WindowBackgroundAppearance::Transparent,
        ..WindowOptions::default()
    }
}

/// The work area corner and the bottom of the newest popup.
fn anchor(cx: &App) -> Option<(Pixels, Pixels)> {
    let area = cx.primary_display()?.visible_bounds();
    Some((
        area.right() - px(WIDTH + DELTA_X),
        area.bottom() - px(DELTA_Y),
    ))
}

impl Phoenixgram {
    /// Shows a popup for an incoming message unless its chat is open in the active
    /// window or muted.
    pub(crate) fn notify_incoming(
        &mut self,
        message: &Message,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if message.outgoing || !message.regular {
            return;
        }
        if window.is_window_active() && self.chats.selected() == Some(message.chat) {
            return;
        }
        let Some(dialog) = self.chats.row(message.chat) else {
            return;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        if std::env::var_os("PG_FAKE_NOTIFY").is_none() && !self.notifies_despite_mute(message, now)
        {
            return;
        }
        // computeSkipState: silent messages and chats without sound alert quietly.
        let peer_sound = dialog.notification_sound && !message.silent;
        self.alert(peer_sound, window);
        if !self.desktop_notifications_enabled || system::skip_toast() {
            return;
        }
        let Some(dialog) = self.chats.row(message.chat) else {
            return;
        };
        let sender = (message.chat < 0 && !dialog.broadcast)
            .then(|| {
                message.sender_name.clone().or_else(|| {
                    message
                        .sender
                        .and_then(|id| self.chats.row(id))
                        .map(|row| row.title.clone())
                })
            })
            .flatten()
            .map(SharedString::from);
        let chat_type = match dialog.kind {
            ChatKind::Group => Some(TgIcon::DialogChat),
            ChatKind::Channel => Some(TgIcon::DialogChannel),
            ChatKind::Bot => Some(TgIcon::DialogBot),
            ChatKind::User => None,
        };
        let content = Content {
            target: message.key(),
            title: SharedString::from(dialog.title.clone()),
            sender,
            text: SharedString::from(preview(message)),
            chat_type,
            owner: cx.weak_entity(),
            main_window: window.window_handle(),
        };
        // Popups render as soon as they open and read the app state, so they open
        // after the current update of `Phoenixgram` finishes.
        cx.defer(move |cx| open_notification(content, cx));
    }

    /// `System::computeSkipState`: unmuted chats always notify; in a muted group a
    /// message that mentions the account or replies to it still notifies unless
    /// its sender is muted too (`HistoryItem::specialNotificationPeer`).
    fn notifies_despite_mute(&self, message: &Message, now: i64) -> bool {
        let muted = |chat: i64| {
            self.chats
                .row(chat)
                .and_then(|row| row.muted_until)
                .is_some_and(|until| i64::from(until) > now)
        };
        notifies(
            muted(message.chat),
            message.mentioned && message.chat < 0,
            message.sender.is_some_and(muted),
        )
    }

    /// `System::showNext` alerts: the taskbar flash and the notification sound,
    /// at most once per `kMinimalAlertDelay`.
    fn alert(&mut self, peer_sound: bool, window: &Window) {
        let now = std::time::Instant::now();
        if self
            .last_alert
            .is_some_and(|last| now.duration_since(last) < MINIMAL_ALERT_DELAY)
        {
            return;
        }
        self.last_alert = Some(now);
        if self.notify_flash && !window.is_window_active() && !system::skip_toast() {
            #[cfg(windows)]
            if let Some(hwnd) = hwnd(window) {
                system::flash(hwnd);
            }
        }
        if self.notify_sound
            && peer_sound
            && !system::skip_sound()
            && let Some(path) = incoming_sound_path()
        {
            crate::video_player::play_sound(path, 1.);
        }
    }

    fn notification_closed(&mut self, handle: AnyWindowHandle, cx: &mut Context<Self>) {
        self.notifications
            .shown
            .retain(|popup| AnyWindowHandle::from(popup.handle) != handle);
        let owner = cx.weak_entity();
        cx.defer(move |cx| relayout(owner, cx));
    }

    fn notification_resized(
        &mut self,
        handle: AnyWindowHandle,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        if let Some(popup) = self
            .notifications
            .shown
            .iter_mut()
            .find(|popup| AnyWindowHandle::from(popup.handle) == handle)
        {
            popup.height = height;
        }
        let owner = cx.weak_entity();
        cx.defer(move |cx| relayout(owner, cx));
    }

    /// `Manager::stopAllHiding` / `startAllHiding`.
    fn set_all_hiding(&mut self, hiding: bool, cx: &mut Context<Self>) {
        let handles: Vec<_> = self
            .notifications
            .shown
            .iter()
            .map(|popup| popup.handle)
            .collect();
        cx.defer(move |cx| {
            for handle in handles {
                let _ = handle.update(cx, |view, window, cx| {
                    if hiding {
                        view.start_hiding(Duration::ZERO, window, cx);
                    } else {
                        view.stop_hiding(cx);
                    }
                });
            }
        });
    }

    pub(crate) fn change_notify_view(&mut self, mode: NotifyView, cx: &mut Context<Self>) {
        self.notify_view = mode;
        self.persist_ui_preferences();
        cx.notify();
        // Refresh the separate popup windows after releasing the owner.
        let handles: Vec<_> = self.notifications.shown.iter().map(|p| p.handle).collect();
        cx.defer(move |cx| {
            for handle in handles {
                let _ = handle.update(cx, |view, window, cx| {
                    if view.mode(cx) != NotifyView::Preview && view.reply.take().is_some() {
                        let id = window.window_handle();
                        let _ = view.content.owner.update(cx, |app, cx| {
                            app.notification_resized(id, HEIGHT, cx);
                        });
                        view.start_hiding(Duration::ZERO, window, cx);
                    }
                    cx.notify();
                });
            }
        });
    }

    /// `Manager::clearAll`.
    pub(crate) fn clear_all_notifications(&mut self, cx: &mut Context<Self>) {
        let popups = std::mem::take(&mut self.notifications.shown);
        let hide_all = self.notifications.hide_all.take();
        cx.defer(move |cx| {
            for popup in popups {
                let _ = popup
                    .handle
                    .update(cx, |view, window, cx| view.close_fast(false, window, cx));
            }
            if let Some(button) = hide_all {
                let _ = button.update(cx, |_, window, _| window.remove_window());
            }
        });
    }

    /// `Manager::notificationReplied`: sends the text as a reply to the message.
    pub(crate) fn send_notification_reply(&mut self, target: MessageKey, text: String) {
        if text.trim().is_empty() {
            return;
        }
        self.send(crate::session::Request::Send {
            origin: crate::session::SendOrigin::Notification,
            chat: target.chat,
            text,
            attachment: None,
            reply_to: Some(target.id),
        });
    }
}

fn open_notification(content: Content, cx: &mut App) {
    let Some((left, bottom)) = anchor(cx) else {
        return;
    };
    let owner = content.owner.clone();
    if !owner
        .upgrade()
        .is_some_and(|app| app.read(cx).desktop_notifications_enabled)
    {
        return;
    }
    let oldest = owner
        .update(cx, |app, _| {
            (app.notifications.shown.len() >= MAX_SHOWN).then(|| app.notifications.shown.remove(0))
        })
        .ok()
        .flatten();
    if let Some(oldest) = oldest {
        let _ = oldest
            .handle
            .update(cx, |_, window, _| window.remove_window());
    }
    let bounds = Bounds::new(
        point(left, bottom - px(HEIGHT)),
        size(px(WIDTH), px(HEIGHT)),
    );
    let opened = cx.open_window(popup_options(bounds, false), move |window, cx| {
        square_frame(window);
        no_activate(window, cx);
        cx.new(|cx| {
            let mut view = NotificationView {
                content,
                phase: Phase::Appearing,
                hide_seq: 0,
                hide_started: None,
                actions: Actions::Hidden,
                hovered: false,
                reply: None,
            };
            view.start_hiding(WAIT_LONG_HIDE, window, cx);
            view
        })
    });
    if let Ok(handle) = opened {
        let _ = owner.update(cx, |app, _| {
            app.notifications.shown.push(Popup {
                handle,
                height: HEIGHT,
            });
        });
        relayout(owner, cx);
    }
}

/// `Manager::moveWidgets`: stacks popups from the bottom, newest first, and places
/// the "Hide all" button above them when more than one is shown.
fn relayout(owner: WeakEntity<Phoenixgram>, cx: &mut App) {
    let Some((left, bottom)) = anchor(cx) else {
        return;
    };
    let Some(owner) = owner.upgrade() else {
        return;
    };
    let (popups, hide_all, seq) = owner.update(cx, |app, _| {
        app.notifications.layout_seq += 1;
        (
            app.notifications
                .shown
                .iter()
                .map(|popup| (popup.handle, popup.height))
                .collect::<Vec<_>>(),
            app.notifications.hide_all,
            app.notifications.layout_seq,
        )
    });
    let mut shift = 0.;
    for (handle, height) in popups.iter().rev() {
        let target = Bounds::new(
            point(left, bottom - px(shift + height)),
            size(px(WIDTH), px(*height)),
        );
        animate_to(
            AnyWindowHandle::from(*handle),
            target,
            seq,
            owner.downgrade(),
            cx,
        );
        shift += height + DELTA_Y;
    }
    let button_bounds = Bounds::new(
        point(left, bottom - px(shift + HIDE_ALL_HEIGHT)),
        size(px(WIDTH), px(HIDE_ALL_HEIGHT)),
    );
    match (popups.len() > 1, hide_all) {
        (true, Some(button)) => {
            animate_to(button.into(), button_bounds, seq, owner.downgrade(), cx);
        }
        (true, None) => {
            let weak = owner.downgrade();
            let opened = cx.open_window(popup_options(button_bounds, false), move |window, cx| {
                square_frame(window);
                no_activate(window, cx);
                cx.new(|_| HideAllButton { owner: weak })
            });
            if let Ok(button) = opened {
                owner.update(cx, |app, _| app.notifications.hide_all = Some(button));
            }
        }
        (false, Some(button)) => {
            owner.update(cx, |app, _| app.notifications.hide_all = None);
            let _ = button.update(cx, |_, window, _| window.remove_window());
        }
        (false, None) => {}
    }
}

/// Moves a popup to `target` over `notifyFastAnim` with linear steps.
fn animate_to(
    handle: AnyWindowHandle,
    target: Bounds<Pixels>,
    seq: u64,
    owner: WeakEntity<Phoenixgram>,
    cx: &mut App,
) {
    let Ok(start) = handle.update(cx, |_, window, _| window.bounds()) else {
        return;
    };
    let reduce_motion = cx.reduce_motion();
    if reduce_motion || start == target {
        if let Ok(Some(rect)) = handle.update(cx, |_, window, _| physical_rect(window, target)) {
            place(rect, cx);
        }
        return;
    }
    cx.spawn(async move |cx| {
        for step in 1..=SHIFT_STEPS {
            cx.background_executor()
                .timer(FAST_ANIM / SHIFT_STEPS)
                .await;
            let current = owner
                .read_with(cx, |app, _| app.notifications.layout_seq)
                .unwrap_or(0);
            if current != seq {
                return;
            }
            let t = step as f32 / SHIFT_STEPS as f32;
            let lerp = |a: Pixels, b: Pixels| a + (b - a) * t;
            let bounds = Bounds::new(
                point(
                    lerp(start.origin.x, target.origin.x),
                    lerp(start.origin.y, target.origin.y),
                ),
                target.size,
            );
            if let Ok(Some(rect)) = handle.update(cx, |_, window, _| physical_rect(window, bounds))
            {
                cx.update(|cx| place(rect, cx));
            }
        }
    })
    .detach();
}

/// `computeSkipState` for a message: muted chats notify only for mentions and
/// replies in groups whose sender is not muted as well.
fn notifies(chat_muted: bool, group_mention: bool, sender_muted: bool) -> bool {
    !chat_muted || (group_mention && !sender_muted)
}

/// `kMinimalAlertDelay`.
const MINIMAL_ALERT_DELAY: std::time::Duration = std::time::Duration::from_millis(500);
const INCOMING_SOUND: &[u8] = include_bytes!("../assets/sounds/msg_incoming.mp3");

/// Telegram's bundled `msg_incoming.mp3`, written once beside the profiles so
/// Media Foundation can open it.
fn incoming_sound_path() -> Option<std::path::PathBuf> {
    static PATH: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let dirs = directories::ProjectDirs::from("", "", "Phoenixgram")?;
        let dir = dirs.data_local_dir().join("sounds");
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join("msg_incoming.mp3");
        let current =
            std::fs::metadata(&path).is_ok_and(|meta| meta.len() == INCOMING_SOUND.len() as u64);
        if !current {
            let temp = path.with_extension("part");
            std::fs::write(&temp, INCOMING_SOUND).ok()?;
            std::fs::rename(&temp, &path).ok()?;
        }
        Some(path)
    })
    .clone()
}

/// `platform/win/notifications_manager_win.cpp`: the shell's user notification
/// state decides whether custom alerts play.
mod system {
    #[cfg(windows)]
    fn state() -> i32 {
        use windows_sys::Win32::UI::Shell::SHQueryUserNotificationState;
        let mut state = 0;
        // SAFETY: the shell writes one QUERY_USER_NOTIFICATION_STATE value.
        if unsafe { SHQueryUserNotificationState(&mut state) } >= 0 {
            state
        } else {
            0
        }
    }

    /// `SkipSoundForCustom`: nobody is present or a presentation is running.
    #[cfg(windows)]
    pub(super) fn skip_sound() -> bool {
        use windows_sys::Win32::UI::Shell::{QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE};
        matches!(state(), QUNS_NOT_PRESENT | QUNS_PRESENTATION_MODE)
    }

    /// `SkipToastForCustom`: a presentation or a full-screen Direct3D app.
    #[cfg(windows)]
    pub(super) fn skip_toast() -> bool {
        use windows_sys::Win32::UI::Shell::{QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
        matches!(
            state(),
            QUNS_PRESENTATION_MODE | QUNS_RUNNING_D3D_FULL_SCREEN
        )
    }

    /// `QWindow::alert(0)`: flash the taskbar button until the window is activated.
    #[cfg(windows)]
    pub(super) fn flash(hwnd: *mut core::ffi::c_void) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
        };
        let info = FLASHWINFO {
            cbSize: size_of::<FLASHWINFO>() as u32,
            hwnd,
            dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount: 0,
            dwTimeout: 0,
        };
        // SAFETY: `info` describes a live top-level window owned by this process.
        unsafe { FlashWindowEx(&info) };
    }

    #[cfg(not(windows))]
    pub(super) fn skip_sound() -> bool {
        false
    }

    #[cfg(not(windows))]
    pub(super) fn skip_toast() -> bool {
        false
    }
}

#[cfg(windows)]
fn hwnd(window: &Window) -> Option<*mut core::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as *mut core::ffi::c_void),
        _ => None,
    }
}

/// A popup position in physical pixels with its window handle.
#[derive(Clone, Copy)]
struct PhysicalRect {
    hwnd: usize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[cfg(windows)]
fn physical_rect(window: &Window, bounds: Bounds<Pixels>) -> Option<PhysicalRect> {
    let scale = window.scale_factor();
    let physical = |value: Pixels| (f32::from(value) * scale).round() as i32;
    Some(PhysicalRect {
        hwnd: hwnd(window)? as usize,
        x: physical(bounds.origin.x),
        y: physical(bounds.origin.y),
        width: physical(bounds.size.width),
        height: physical(bounds.size.height),
    })
}

#[cfg(not(windows))]
fn physical_rect(_window: &Window, _bounds: Bounds<Pixels>) -> Option<PhysicalRect> {
    None
}

/// Moves the popup. `SetWindowPos` delivers `WM_SIZE` synchronously, which
/// re-enters GPUI, so the request is posted from another thread with
/// `SWP_ASYNCWINDOWPOS` and applied by the window thread's message loop.
fn place(rect: PhysicalRect, cx: &App) {
    cx.background_executor()
        .spawn(async move {
            #[cfg(windows)]
            {
                use windows_sys::Win32::{
                    Foundation::{POINT, RECT},
                    Graphics::Gdi::ClientToScreen,
                    UI::WindowsAndMessaging::{
                        GetClientRect, GetWindowRect, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
                        SWP_NOZORDER, SetWindowPos,
                    },
                };
                let hwnd = rect.hwnd as *mut core::ffi::c_void;
                let mut window = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                let mut client = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                let mut origin = POINT { x: 0, y: 0 };
                // SAFETY: the HWND belongs to a popup of this process. These calls only
                // read geometry, and asynchronous positioning posts to its thread.
                unsafe {
                    if GetWindowRect(hwnd, &mut window) == 0
                        || GetClientRect(hwnd, &mut client) == 0
                        || ClientToScreen(hwnd, &mut origin) == 0
                    {
                        return;
                    }
                    // GPUI keeps the invisible resize frame around popups, so the
                    // window rect grows by it and the client area matches Telegram's.
                    let left = origin.x - window.left;
                    let top = origin.y - window.top;
                    let right = (window.right - window.left) - client.right - left;
                    let bottom = (window.bottom - window.top) - client.bottom - top;
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        rect.x - left,
                        rect.y - top,
                        rect.width + left + right,
                        rect.height + top + bottom,
                        SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            #[cfg(not(windows))]
            let _ = rect;
        })
        .detach();
}

/// Telegram's notification widgets are square; Windows 11 would otherwise round the
/// popup and draw its frame border around it.
#[cfg(windows)]
fn square_frame(window: &Window) {
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DwmSetWindowAttribute,
    };
    let Some(hwnd) = hwnd(window) else {
        return;
    };
    let corner = DWMWCP_DONOTROUND;
    let border = DWMWA_COLOR_NONE;
    // SAFETY: a valid HWND of a window owned by this process and 4-byte attributes.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const corner).cast(),
            size_of_val(&corner) as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&raw const border).cast(),
            size_of_val(&border) as u32,
        );
    }
}

#[cfg(not(windows))]
fn square_frame(_window: &Window) {}

/// `Qt::WindowDoesNotAcceptFocus`: clicks reach the popup without activating it
/// first. The style change is posted from another thread because it notifies the
/// window procedure synchronously.
#[cfg(windows)]
fn no_activate(window: &Window, cx: &App) {
    let Some(hwnd) = hwnd(window) else {
        return;
    };
    let hwnd = hwnd as usize;
    cx.background_executor()
        .spawn(async move {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, WS_EX_NOACTIVATE,
            };
            let hwnd = hwnd as *mut core::ffi::c_void;
            // SAFETY: the HWND belongs to a popup of this process.
            unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as isize);
            }
        })
        .detach();
}

#[cfg(not(windows))]
fn no_activate(_window: &Window, _cx: &App) {}

impl NotificationView {
    fn mode(&self, cx: &App) -> NotifyView {
        self.content
            .owner
            .upgrade()
            .map_or(NotifyView::Nothing, |owner| owner.read(cx).notify_view)
    }

    /// `hideSlow` after `delay`, unless the pointer is over the popup or it replies.
    fn start_hiding(&mut self, delay: Duration, window: &mut Window, cx: &mut Context<Self>) {
        if self.hovered || self.reply.is_some() {
            return;
        }
        self.hide_seq += 1;
        let seq = self.hide_seq;
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(delay).await;
            let _ = view.update(cx, |view: &mut NotificationView, cx| {
                if view.hide_seq == seq && !view.hovered && view.reply.is_none() {
                    view.phase = Phase::Hiding(seq);
                    view.hide_started = Some(std::time::Instant::now());
                    cx.notify();
                }
            });
            cx.background_executor().timer(SLOW_HIDE).await;
            let _ = view.update_in(cx, |view, window, cx| {
                if view.phase == Phase::Hiding(seq) {
                    view.dismiss(window, cx);
                }
            });
        })
        .detach();
    }

    /// `hideStop`: fade back to full opacity from the current slow-fade value.
    fn stop_hiding(&mut self, cx: &mut Context<Self>) {
        self.hide_seq += 1;
        if matches!(self.phase, Phase::Hiding(_)) {
            let elapsed = self.hide_started.take().map_or(0., |started| {
                started.elapsed().as_secs_f32() / SLOW_HIDE.as_secs_f32()
            });
            self.phase = Phase::Restoring {
                seq: self.hide_seq,
                from: 1. - ease_in_circ(elapsed),
            };
            cx.notify();
        }
    }

    /// `hideFast`: fade out over `notifyFastAnim` and remove the popup. The manager
    /// forgets it at once so the others move into place while it fades.
    fn close_fast(&mut self, notify_owner: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Closing(_)) {
            return;
        }
        self.hide_seq += 1;
        let seq = self.hide_seq;
        self.phase = Phase::Closing(seq);
        if notify_owner {
            let handle = window.window_handle();
            let _ = self
                .content
                .owner
                .update(cx, |app, cx| app.notification_closed(handle, cx));
        }
        cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(FAST_ANIM).await;
            let _ = cx.update(|window, _| window.remove_window());
        })
        .detach();
        cx.notify();
    }

    fn set_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.hovered == hovered {
            return;
        }
        self.hovered = hovered;
        if self.reply.is_none() {
            let seq = match self.actions {
                Actions::Showing(seq) | Actions::Leaving(seq) => seq + 1,
                Actions::Hidden => 1,
            };
            self.actions = if hovered {
                Actions::Showing(seq)
            } else {
                Actions::Leaving(seq)
            };
            if !hovered {
                cx.spawn(async move |view, cx| {
                    cx.background_executor().timer(ACTIONS_DURATION).await;
                    let _ = view.update(cx, |view: &mut NotificationView, cx| {
                        if view.actions == Actions::Leaving(seq) {
                            view.actions = Actions::Hidden;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        let _ = self
            .content
            .owner
            .update(cx, |app, cx| app.set_all_hiding(!hovered, cx));
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = window.window_handle();
        let _ = self
            .content
            .owner
            .update(cx, |app, cx| app.notification_closed(handle, cx));
        window.remove_window();
    }

    fn open_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.content.target;
        let owner = self.content.owner.clone();
        let _ = self
            .content
            .main_window
            .update(cx, move |_, window, cx: &mut App| {
                window.activate_window();
                let _ = owner.update(cx, |app, cx| {
                    app.open_notification_target(target, window, cx)
                });
            });
        self.close_fast(true, window, cx);
    }

    /// `showReplyField`: the popup grows by a 36 px field and send button; the
    /// manager moves it up so its bottom edge stays in place.
    fn show_reply_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reply.is_some() || self.mode(cx) != NotifyView::Preview {
            return;
        }
        self.hide_seq += 1;
        self.phase = Phase::Shown;
        self.actions = Actions::Hidden;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Write a message…"));
        let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.send_reply(window, cx);
            }
        });
        window.activate_window();
        input.update(cx, |input, cx| input.focus(window, cx));
        self.reply = Some((input, subscription));
        let handle = window.window_handle();
        let _ = self.content.owner.update(cx, |app, cx| {
            app.notification_resized(handle, HEIGHT + REPLY_AREA, cx)
        });
        cx.notify();
    }

    fn send_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode(cx) != NotifyView::Preview {
            return;
        }
        let Some((input, _)) = &self.reply else {
            return;
        };
        let text = input.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        let target = self.content.target;
        let _ = self
            .content
            .owner
            .update(cx, |app, _| app.send_notification_reply(target, text));
        self.close_fast(true, window, cx);
    }
}

impl Render for NotificationView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let item_left = PHOTO_POS + PHOTO + TEXT_LEFT;
        let item_width = WIDTH - item_left - CLOSE_RIGHT - CLOSE_SIZE;
        let content = &self.content;
        let mode = self.mode(cx);
        let avatar = if mode == NotifyView::Nothing {
            Some(logo(PHOTO).into_any_element())
        } else {
            content.owner.upgrade().map(|owner| {
                let app = owner.read(cx);
                app.render_peer_avatar_cached(
                    content.target.chat,
                    &content.title,
                    false,
                    PHOTO,
                    content.owner.clone(),
                )
                .into_any_element()
            })
        };
        let replying = self.reply.is_some();
        let bg = crate::theme::window_bg();
        // `toPreview` colorizes the group sender (`dialogsTextFgService`) in the
        // same paragraph as the text.
        let (line, highlights) = match content
            .sender
            .as_ref()
            .filter(|_| mode == NotifyView::Preview)
        {
            Some(sender) => {
                let prefix = format!("{sender}: ");
                let highlight = gpui_kit::HighlightStyle {
                    color: Some(crate::theme::window_active_text()),
                    ..Default::default()
                };
                (
                    format!("{prefix}{}", content.text),
                    vec![(0..prefix.len() - 1, highlight)],
                )
            }
            None => (mode.text(&content.text).to_owned(), Vec::new()),
        };
        let text_line = div()
            .line_clamp(2)
            .text_color(if mode == NotifyView::Preview {
                crate::theme::window_subtext()
            } else {
                crate::theme::window_active_text()
            })
            .child(crate::emoji::highlighted_text_element(
                &line, 13., highlights,
            ));
        let actions_state = if replying || mode != NotifyView::Preview {
            Actions::Hidden
        } else {
            self.actions
        };
        let actions = (actions_state != Actions::Hidden).then(|| {
            // `prepareActionsCache`: the REPLY button over a fade into notificationBg.
            let fade = |bg: Hsla| {
                linear_gradient(
                    90.,
                    linear_color_stop(bg.opacity(0.), 0.),
                    linear_color_stop(bg, 1.),
                )
            };
            let button = div()
                .id("notification-reply")
                .h(px(REPLY_HEIGHT))
                .px(px(REPLY_PADDING_X))
                .pt(px(7.))
                .rounded(px(4.))
                .bg(bg)
                .hover(|style| style.bg(crate::theme::light_button_bg_over()))
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(crate::theme::window_active_text())
                .line_height(px(LINE))
                .child("REPLY")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| {
                        cx.stop_propagation();
                        view.show_reply_field(window, cx);
                    }),
                );
            div()
                .absolute()
                .right(px(BORDER))
                .top(px(TEXT_TOP + LINE))
                .h(px(HEIGHT - TEXT_TOP - LINE - BORDER))
                .flex()
                .child(div().w(px(FADE_WIDTH)).h_full().bg(fade(bg)))
                .child(
                    div()
                        .h_full()
                        .bg(bg)
                        .pr(px(REPLY_MARGIN - BORDER))
                        .flex()
                        .items_end()
                        .pb(px(REPLY_MARGIN - BORDER))
                        .child(button),
                )
                .with_animation(
                    match actions_state {
                        Actions::Leaving(seq) => ("notification-actions-out", seq),
                        Actions::Showing(seq) => ("notification-actions-in", seq),
                        Actions::Hidden => ("notification-actions-in", 0),
                    },
                    Animation::new(ACTIONS_DURATION),
                    move |el, p| {
                        el.opacity(if matches!(actions_state, Actions::Leaving(_)) {
                            1. - p
                        } else {
                            p
                        })
                    },
                )
                .into_any_element()
        });
        let reply_area: Option<AnyElement> = self.reply.as_ref().map(|(input, _)| {
            div()
                .absolute()
                .left(px(BORDER))
                .right(px(BORDER))
                .top(px(HEIGHT))
                .h(px(SEND_SIZE))
                .border_t_1()
                .border_color(crate::theme::notify_border())
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(8.))
                        .child(Input::new(input).appearance(false)),
                )
                .child(
                    div()
                        .id("notification-send")
                        .size(px(SEND_SIZE))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .child(icons::render(TgIcon::Send, crate::theme::window_active()))
                        .on_click(cx.listener(|view, _, window, cx| view.send_reply(window, cx))),
                )
                .into_any_element()
        });
        let card =
            div()
                .id("notification")
                .size_full()
                .relative()
                .bg(bg)
                .border_1()
                .border_color(crate::theme::notify_border())
                .text_size(px(13.))
                .line_height(px(LINE))
                .font_family(crate::theme::UI_FONT_FAMILY)
                .cursor_pointer()
                .on_hover(cx.listener(|view, hovered: &bool, _, cx| view.set_hovered(*hovered, cx)))
                .on_click(cx.listener(|view, _, window, cx| {
                    if view.reply.is_none() {
                        view.open_chat(window, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|view, _, window, cx| view.close_fast(true, window, cx)),
                )
                // `replyCancel`: Escape in the reply field closes the popup.
                .on_key_down(
                    cx.listener(|view, event: &gpui_kit::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" && view.reply.is_some() {
                            view.close_fast(true, window, cx);
                        }
                    }),
                )
                .children(avatar.map(|avatar| {
                    div()
                        .absolute()
                        .left(px(PHOTO_POS - BORDER))
                        .top(px(PHOTO_POS - BORDER))
                        .child(avatar)
                }))
                .child(
                    div()
                        .absolute()
                        .left(px(item_left - BORDER))
                        .top(px(TEXT_TOP - BORDER))
                        .w(px(item_width))
                        .h(px(LINE))
                        .flex()
                        .items_center()
                        .when_some(
                            content.chat_type.filter(|_| mode != NotifyView::Nothing),
                            |title, icon| {
                                title.child(div().flex_shrink_0().mr(px(CHAT_TYPE_SKIP)).child(
                                    icons::render(icon, crate::theme::window_bold_foreground()),
                                ))
                            },
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(crate::theme::window_bold_foreground())
                                .child(crate::emoji::text_element(
                                    mode.title(&content.title).to_owned(),
                                    13.,
                                )),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(item_left - BORDER))
                        .top(px(ITEM_TOP + LINE - BORDER))
                        .w(px(item_width))
                        .h(px(2. * LINE))
                        .overflow_hidden()
                        .child(text_line),
                )
                .children(actions)
                .child(
                    div()
                        .id("notification-close")
                        .group("notification-close")
                        .absolute()
                        .top(px(CLOSE_TOP - BORDER))
                        .right(px(CLOSE_RIGHT - BORDER))
                        .size(px(CLOSE_SIZE))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|view, _, window, cx| {
                                cx.stop_propagation();
                                view.close_fast(true, window, cx);
                            }),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(10.))
                                .top(px(10.))
                                .group_hover("notification-close", |style| style.invisible())
                                .child(icons::render(
                                    TgIcon::SmallClose,
                                    crate::theme::small_close_icon_fg(false),
                                )),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(10.))
                                .top(px(10.))
                                .invisible()
                                .group_hover("notification-close", |style| style.visible())
                                .child(icons::render(
                                    TgIcon::SmallClose,
                                    crate::theme::small_close_icon_fg(true),
                                )),
                        ),
                )
                .children(reply_area);
        match self.phase {
            Phase::Hiding(seq) => card
                .with_animation(
                    ("notification-hide", seq),
                    Animation::new(SLOW_HIDE).with_easing(ease_in_circ),
                    |el, p| el.opacity(1. - p),
                )
                .into_any_element(),
            Phase::Appearing => card
                .with_animation("notification-show", Animation::new(FAST_ANIM), |el, p| {
                    el.opacity(p)
                })
                .into_any_element(),
            Phase::Restoring { seq, from } => card
                .with_animation(
                    ("notification-restore", seq),
                    Animation::new(FAST_ANIM),
                    move |el, p| el.opacity(from + (1. - from) * p),
                )
                .into_any_element(),
            Phase::Closing(seq) => card
                .with_animation(
                    ("notification-close", seq),
                    Animation::new(FAST_ANIM),
                    |el, p| el.opacity(1. - p),
                )
                .into_any_element(),
            Phase::Shown => card.into_any_element(),
        }
    }
}

impl Render for HideAllButton {
    /// `HideAllButton::paintEvent`: a bordered `lightButtonBg` bar with the
    /// centered "Hide all" link text.
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("notifications-hide-all")
            .size_full()
            .bg(crate::theme::window_bg())
            .hover(|style| style.bg(crate::theme::light_button_bg_over()))
            .border_1()
            .border_color(crate::theme::notify_border())
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .font_family(crate::theme::UI_FONT_FAMILY)
            .text_size(px(13.))
            .text_color(crate::theme::window_active_text())
            .child("Hide all")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|button, _, _, cx| {
                    let _ = button
                        .owner
                        .update(cx, |app, cx| app.clear_all_notifications(cx));
                }),
            )
            .with_animation(
                "notifications-hide-all-show",
                Animation::new(FAST_ANIM),
                |el, p| el.opacity(p),
            )
    }
}

/// `anim::easeInCirc`.
fn ease_in_circ(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::{ease_in_circ, notifies, preview};
    use crate::session::tests::message;

    #[test]
    fn notification_privacy_follows_linked_desktop_checkboxes() {
        use super::NotifyView::*;
        assert_eq!(Preview.toggle_name(), Nothing);
        assert_eq!(Name.toggle_name(), Nothing);
        assert_eq!(Nothing.toggle_name(), Name);
        assert_eq!(Nothing.toggle_text(), Preview);
        assert_eq!(Name.toggle_text(), Preview);
        assert_eq!(Preview.toggle_text(), Name);
        assert_eq!(Nothing.title("Alice"), "Phoenixgram");
        assert_eq!(Name.title("Alice"), "Alice");
        for mode in [Name, Nothing] {
            assert_eq!(mode.text("secret"), "You have a new message");
        }
        assert_eq!(Preview.text("secret"), "secret");
    }

    #[test]
    fn notification_privacy_survives_preferences_round_trip() {
        use super::NotifyView::*;
        use crate::theme::UiPreferences;
        let mut prefs: UiPreferences = serde_json::from_str(r#"{"notify_flash":false}"#).unwrap();
        assert_eq!(prefs.notify_view, Preview);
        for mode in [Nothing, Name, Preview] {
            prefs.notify_view = mode;
            let stored = serde_json::to_string(&prefs).unwrap();
            let restored: UiPreferences = serde_json::from_str(&stored).unwrap();
            assert_eq!(restored.notify_view, mode);
            assert!(!restored.notify_flash);
        }
    }

    #[test]
    fn mentions_and_replies_notify_from_muted_groups() {
        assert!(notifies(false, false, false));
        assert!(!notifies(true, false, false));
        assert!(notifies(true, true, false));
        assert!(!notifies(true, true, true));
    }

    #[test]
    fn previews_join_lines_and_label_media() {
        assert_eq!(preview(&message(1, 2, "hello\nthere")), "hello there");
        assert_eq!(preview(&message(1, 2, "")), "Message");
    }

    #[test]
    fn slow_hide_stays_visible_most_of_the_time() {
        assert!(ease_in_circ(0.5) < 0.14);
        assert!((ease_in_circ(1.) - 1.).abs() < 1e-6);
    }
}
