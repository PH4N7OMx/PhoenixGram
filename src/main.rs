mod anim;
mod avatars;
mod bots;
mod custom_emoji;
mod desktop_notifications;
mod device_settings;
mod devices;
mod emoji;
mod emoji_keywords;
mod emoji_panel;
mod folder_model;
mod folder_settings;
mod forward;
mod icons;
mod info_panel;
mod lottie;
mod media_player;
mod media_zoom;
mod message_cards;
mod mtproto;
mod notification_settings;
mod photo_upload;
mod photos;
mod pins;
mod profile_workspace;
mod search;
mod search_controls;
mod session;
mod settings_workspace;
mod stickers;
mod theme;
mod video_player;
mod video_viewer;
mod view;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use gpui_kit::{
    component::{
        TitleBar, WindowExt as _,
        input::{InputEvent, InputState},
        notification::Notification,
    },
    *,
};
use qrcode::QrCode;

use avatars::Avatars;
use forward::{ForwardDraft, ForwardPicker};
use info_panel::InfoPanelState;
use mtproto::Client;
use notification_settings::NotificationSettings;
use photos::Photos;
use pins::PinnedMessages;
use profile_workspace::ProfileWorkspace;
use search::{ChatSearch, GlobalSearch, MemberSearch, MessageSearch};
use session::{
    AuthAction, Authorization, ChatList, Chats, DeleteScope, DialogAction, DownloadMedia,
    DownloadResult, Event, ForwardDestination, ForwardOptions, HistoryPosition, MessageAction,
    MessageKey, MessagePinChange, MessagePinPeer, OutgoingAttachment, PageState, PeerSearchScope,
    Request,
};
use settings_workspace::{OverlayVisibility, SettingsPage};

actions!(
    phoenixgram,
    [
        EditLastMessage,
        ReplyToPreviousMessage,
        ReplyToNextMessage,
        CancelComposerAction,
        FormatBold,
        FormatItalic,
        FormatStrike,
        FormatMono,
        FormatSpoiler,
        OpenMessageSearch,
        PreviousChat,
        NextChat,
        PreviousFolder,
        NextFolder,
        JumpSavedMessages,
        FocusSidebarSearch,
        OpenSettingsShortcut,
        CloseMessageSearch,
        NextMessageMatch,
        PreviousMessageMatch,
        ClosePinnedMessages,
        BackFromSettings,
        CloseMainMenu,
        CloseInfoLayer,
        ClosePhotoViewer,
        CloseVideoViewer,
        VideoTogglePlay,
        VideoSeekBackward,
        VideoSeekForward,
        VideoSeekBackwardLong,
        VideoSeekForwardLong,
        VideoToggleFullscreen,
        CloseProfileAvatarViewer,
        ViewerZoomIn,
        ViewerZoomOut,
        ViewerZoomReset,
        CloseEmojiPicker,
        PreviousPhotoViewer,
        NextPhotoViewer,
        ClearMessageSelection
    ]
);

const NETWORK_EVENTS_PER_BATCH: usize = 64;
const NETWORK_BATCH_BUDGET: Duration = Duration::from_millis(4);
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(900);
const MESSAGE_HIGHLIGHT_FADE_IN: Duration = Duration::from_millis(500);
const MESSAGE_HIGHLIGHT_FADE_OUT: Duration = Duration::from_millis(3000);
const MESSAGE_HIGHLIGHT_DURATION: Duration =
    MESSAGE_HIGHLIGHT_FADE_IN.saturating_add(MESSAGE_HIGHLIGHT_FADE_OUT);

pub(crate) struct VanishingMessage {
    pub message: session::Message,
    pub bounds: Bounds<Pixels>,
    pub duration: Duration,
    pub seq: u64,
}

fn drafts_path() -> Option<PathBuf> {
    let test_dc = std::env::var("PHOENIXGRAM_TEST_API").as_deref() == Ok("1");
    let dirs = directories::ProjectDirs::from("", "", "Phoenixgram")?;
    Some(
        dirs.data_local_dir()
            .join("mtproto")
            .join(if test_dc { "test" } else { "production" })
            .join("drafts.json"),
    )
}

fn load_drafts() -> HashMap<i64, SharedString> {
    let Some(path) = drafts_path() else {
        return HashMap::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<i64, String>>(&text)
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k, SharedString::from(v)))
        .collect()
}

fn save_drafts(drafts: &HashMap<i64, SharedString>) {
    let Some(path) = drafts_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let map: HashMap<i64, &str> = drafts
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(&k, v)| (k, v.as_ref()))
        .collect();
    if let Ok(json) = serde_json::to_string(&map) {
        let _ = std::fs::write(path, json);
    }
}

pub(crate) fn unix_time() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

struct MessageEdit {
    target: MessageKey,
    draft: SharedString,
}

struct ActiveDownload {
    target: MessageKey,
    media: DownloadMedia,
    name: String,
    size: u64,
    received: u64,
    cancelling: bool,
    /// Telegram Desktop opens a clicked document or video once it is downloaded.
    open_when_done: bool,
}

/// Profile-isolated cache for media opened from the chat (`cache/media`).
fn media_cache_dir() -> Option<PathBuf> {
    let test_dc = std::env::var("PHOENIXGRAM_TEST_API").as_deref() == Ok("1");
    let dirs = directories::ProjectDirs::from("", "", "Phoenixgram")?;
    let dir = dirs
        .data_local_dir()
        .join("mtproto")
        .join(if test_dc { "test" } else { "production" })
        .join("cache")
        .join("media");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn suggested_download_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .take(100)
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches([' ', '.']);
    if cleaned.is_empty() {
        return "File".into();
    }
    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let reserved_port = ["COM", "LPT"].into_iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if reserved_port
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
    {
        format!("_{cleaned}")
    } else {
        cleaned.into()
    }
}

struct Phoenixgram {
    client: Option<Client>,
    authorization: Authorization,
    auth_input: Entity<InputState>,
    composer: Entity<InputState>,
    search_input: Entity<InputState>,
    notification_settings: NotificationSettings,
    folder_settings: folder_settings::FolderSettings,
    device_settings: device_settings::DeviceSettings,
    settings_page: Option<SettingsPage>,
    settings_state: OverlayVisibility,
    settings_nav_seq: u64,
    settings_nav_forward: bool,
    settings_focus: FocusHandle,
    main_menu_state: OverlayVisibility,
    main_menu_focus: FocusHandle,
    overlay_seq: u64,
    photo_viewer_focus: FocusHandle,
    video_view: Option<video_viewer::VideoView>,
    video_open_seq: u64,
    video_viewer_focus: FocusHandle,
    video_volume: f64,
    video_volume_before_mute: f64,
    video_speed: f64,
    viewer_zoom: Rc<std::cell::RefCell<media_zoom::ViewerZoom>>,
    profile_avatar_viewer_focus: FocusHandle,
    sidebar_width: f32,
    sidebar_drag_origin: Option<(f32, f32)>,
    emoji_picker_open: bool,
    emoji_panel: emoji_panel::EmojiPanel,
    emoji_keywords: emoji_keywords::EmojiKeywords,
    archive_collapsed: bool,
    archive_in_main_menu: bool,
    interface_animations: bool,
    autoplay_stickers: bool,
    autoplay_gifs: bool,
    autoplay_emoji_chat: bool,
    autoplay_emoji_status: bool,
    /// Highlighted suggestion; `:queries` select the first result like Telegram.
    emoji_suggest_selected: Option<usize>,
    /// Composer text at the moment Escape hid the suggestions.
    emoji_suggest_dismissed: Option<String>,
    emoji_picker_focus: FocusHandle,
    last_typing_sent: Option<(i64, std::time::Instant)>,
    typing_cleanup_task: Option<Task<()>>,
    saved_messages: Option<i64>,
    navigation_generation: u64,
    chat_search: ChatSearch,
    global_search: GlobalSearch,
    search_timer: Option<Task<()>>,
    message_search_input: Entity<InputState>,
    message_search: MessageSearch,
    message_search_timer: Option<Task<()>>,
    message_search_scroll: ListState,
    message_search_list: bool,
    message_search_next: bool,
    message_search_follow_results: bool,
    message_search_jump: Option<MessageKey>,
    member_search: MemberSearch,
    member_search_input: Entity<InputState>,
    member_search_timer: Option<Task<()>>,
    date_jump_generation: u64,
    date_jump_pending: Option<(u64, i64)>,
    pinned_messages: PinnedMessages,
    pinned_scroll: ListState,
    pinned_back_focus: FocusHandle,
    pinned_list_open: bool,
    hidden_pin_banners: HashMap<i64, i64>,
    pending_message_pin: Option<MessageKey>,
    pending_unpin_chat: Option<i64>,
    private_pin_permissions: HashMap<i64, bool>,
    chats: Chats,
    chat_list_scroll: ListState,
    /// Live messages that arrived while their chat was open slide in once.
    fresh_messages: anim::Fresh<MessageKey>,
    /// Deleted bubbles still dissolving at their last on-screen bounds.
    vanishing: Vec<VanishingMessage>,
    media_files: media_player::MediaFiles,
    notifications: desktop_notifications::DesktopNotifications,
    desktop_notifications_enabled: bool,
    notify_sound: bool,
    notify_flash: bool,
    notify_view: desktop_notifications::NotifyView,
    /// `kMinimalAlertDelay` throttle for sounds and taskbar flashes.
    last_alert: Option<std::time::Instant>,
    bots: bots::BotUi,
    pending_tasks: HashSet<(MessageKey, i32)>,
    poll_choices: HashMap<i64, HashSet<Vec<u8>>>,
    pending_votes: HashSet<i64>,
    vanish_seq: u64,
    pending_dialog_actions: HashSet<i64>,
    recent_mute_periods: Vec<i32>,
    search_dialog_ids: Vec<i64>,
    chat_list_slide: Option<(u64, f32)>,
    history_scroll: ListState,
    history_ids: Vec<i64>,
    selected_messages: BTreeSet<i64>,
    message_selection_focus: FocusHandle,
    history_highlight: Option<MessageKey>,
    history_highlight_sequence: u64,
    first_history_page: bool,
    history_page_failed: bool,
    newer_history_failed: bool,
    pending_history_reads: HashMap<i64, i64>,
    failed_history_read: Option<MessageKey>,
    qr: Option<Rc<QrCode>>,
    drafts: HashMap<i64, SharedString>,
    replies: HashMap<i64, MessageKey>,
    editing: Option<MessageEdit>,
    pending_delete: Option<MessageKey>,
    pending_private_copy: Option<MessageKey>,
    message_links: HashMap<i64, String>,
    pending_save_message: Option<MessageKey>,
    saved_forward_retry: Option<session::ForwardBatch>,
    forward_picker: ForwardPicker,
    forwards: HashMap<i64, ForwardDraft>,
    pending_forward: Option<(i64, MessageKey)>,
    forward_after_comment: bool,
    active_download: Option<ActiveDownload>,
    saved_documents: HashMap<MessageKey, (DownloadMedia, PathBuf)>,
    photos: Photos,
    avatars: Avatars,
    media_thumbs: stickers::MediaThumbs,
    contacts: Vec<session::ContactRow>,
    contacts_loading: bool,
    contacts_error: Option<String>,
    contacts_search_input: Entity<InputState>,
    create_title_input: Entity<InputState>,
    create_about_input: Entity<InputState>,
    create_members: HashSet<i64>,
    create_pending: bool,
    create_error: Option<String>,
    logout_pending: bool,
    profile: ProfileWorkspace,
    info_panel: InfoPanelState,
    info_layer_focus: FocusHandle,
    revealed_spoilers: HashSet<MessageKey>,
    attachments: HashMap<i64, OutgoingAttachment>,
    file_picker_open: bool,
    auth_pending: bool,
    send_pending: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Phoenixgram {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prefs = theme::load_ui_preferences();
        let (forward_picker, forward_subscription) = ForwardPicker::new(window, cx);
        let (notification_settings, notification_settings_subscription) =
            NotificationSettings::new(window, cx);
        let (folder_settings, [folder_name_subscription, folder_query_subscription]) =
            folder_settings::FolderSettings::new(window, cx);
        let (profile, [prof_first_sub, prof_last_sub, prof_bio_sub, prof_user_sub]) =
            ProfileWorkspace::new(window, cx);
        let auth_input = cx.new(|cx| InputState::new(window, cx));
        let contacts_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search contacts"));
        let create_title_input = cx.new(|cx| InputState::new(window, cx).placeholder("Name"));
        let create_about_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Description (optional)"));
        let contacts_search_sub =
            cx.subscribe_in(&contacts_search_input, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let composer = cx.new(|cx| InputState::new(window, cx).placeholder("Write a message…"));
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search")
                .clean_on_escape()
        });
        let search_subscription =
            cx.subscribe_in(&search_input, window, |app, _, event, _, cx| match event {
                InputEvent::Change => app.update_search(cx),
                InputEvent::PressEnter { .. } if app.search_timer.take().is_some() => {
                    app.send(app.chat_search.request(PeerSearchScope::Sidebar));
                    app.load_global_matches(cx);
                }
                _ => {}
            });
        let message_search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let message_search_subscription = cx.subscribe_in(
            &message_search_input,
            window,
            |app, _, event, _, cx| match event {
                InputEvent::Change => app.update_message_search(cx),
                InputEvent::PressEnter { .. } if app.message_search_timer.take().is_some() => {
                    app.load_message_matches(cx);
                }
                _ => {}
            },
        );
        let message_search_scroll = ListState::new(1, ListAlignment::Top, px(360.));
        let member_search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let member_search_subscription = cx.subscribe_in(
            &member_search_input,
            window,
            |app, _, event, window, cx| match event {
                InputEvent::Change => app.update_member_search(window, cx),
                InputEvent::PressEnter { .. } if app.member_search_timer.take().is_some() => {
                    app.load_search_members(cx);
                    window.refresh();
                }
                _ => {}
            },
        );
        let entity = cx.weak_entity();
        message_search_scroll.set_scroll_handler(move |event, window, cx| {
            if event.count.saturating_sub(event.visible_range.end) <= event.visible_range.len() {
                let entity = entity.clone();
                window.defer(cx, move |_, cx| {
                    let _ = entity.update(cx, |app, cx| {
                        if app.message_search_list
                            && app.message_search.state() == PageState::Available
                        {
                            app.load_message_matches(cx);
                        }
                    });
                });
            }
        });
        let auth_subscription =
            cx.subscribe_in(&auth_input, window, |app, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    app.submit_auth(window, cx);
                }
            });
        let send_subscription =
            cx.subscribe_in(&composer, window, |app, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => {
                    if !app.choose_emoji_suggestion(None, window, cx) {
                        app.send_message(cx);
                    }
                }
                InputEvent::Change => {
                    app.update_bot_query(cx);
                    app.composer_changed_for_suggestions(cx);
                    app.maybe_send_typing(cx);
                    cx.notify();
                }
                _ => {}
            });
        let history_scroll = ListState::new(2, ListAlignment::Bottom, px(480.));
        let history_activation = cx.observe_window_activation(window, |app, window, cx| {
            if window.is_window_active() {
                app.failed_history_read = None;
                cx.notify();
            }
        });
        let entity = cx.weak_entity();
        history_scroll.set_scroll_handler(move |event, window, cx| {
            let visible = &event.visible_range;
            let near_top = visible.start <= 3 * visible.len().max(1);
            let near_end = event.count.saturating_sub(visible.end) <= 3 * visible.len().max(1);
            let entity = entity.clone();
            window.defer(cx, move |_, cx| {
                let _ = entity.update(cx, |app, cx| {
                    if app.failed_history_read.take().is_some() {
                        cx.notify();
                    }
                    let top = app.history_scroll.logical_scroll_top().item_ix;
                    if app.chats.history_target().is_none()
                        && let Some(&first) = app.history_ids.get(top.max(1) - 1)
                        && app.chats.discard_passed_replies(first)
                    {
                        cx.notify();
                    }
                    if near_end && app.chats.historical_view() && !app.newer_history_failed {
                        app.load_newer_history_page(cx);
                    } else if near_top && !app.history_page_failed {
                        app.load_history_page(cx);
                    }
                });
            });
        });
        let chat_list_scroll = ListState::new(1, ListAlignment::Top, px(360.));
        let entity = cx.weak_entity();
        chat_list_scroll.set_scroll_handler(move |event, window, cx| {
            if event.count.saturating_sub(event.visible_range.end) > event.visible_range.len() {
                return;
            }
            let Some(app) = entity.upgrade() else {
                return;
            };
            let list = app.read(cx).chats.list();
            let entity = entity.clone();
            window.defer(cx, move |_, cx| {
                let _ = entity.update(cx, |app, cx| {
                    if app.chat_search.active() {
                        if app.global_search.state == PageState::Available {
                            app.load_global_matches(cx);
                        }
                    } else if app.chats.list() == list
                        && app.chats.list_state() == PageState::Available
                    {
                        app.load_chat_list(cx);
                    }
                });
            });
        });
        let connection = cx.background_executor().spawn(async { Client::connect() });
        let pinned_scroll = ListState::new(1, ListAlignment::Top, px(360.));
        let entity = cx.weak_entity();
        pinned_scroll.set_scroll_handler(move |event, window, cx| {
            if event.count.saturating_sub(event.visible_range.end) <= event.visible_range.len() {
                let entity = entity.clone();
                window.defer(cx, move |_, cx| {
                    let _ = entity.update(cx, |app, cx| {
                        if app.pinned_list_open
                            && app.pinned_messages.state() == PageState::Available
                        {
                            app.load_pinned_messages(cx);
                        }
                    });
                });
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let events = match connection.await {
                Ok((client, events)) => {
                    if this
                        .update(cx, |app, _| {
                            app.client = Some(client);
                        })
                        .is_err()
                    {
                        return;
                    }
                    events
                }
                Err(error) => {
                    let _ = this.update(cx, |app, cx| {
                        app.error = Some(format!("{error:#}"));
                        cx.notify();
                    });
                    return;
                }
            };
            while let Ok(first) = events.recv().await {
                let batch = std::iter::once(first).chain(
                    std::iter::from_fn(|| events.try_recv().ok())
                        .take(NETWORK_EVENTS_PER_BATCH - 1),
                );
                let result = this.update_in(cx, |app, window, cx| {
                    let previous_list = app.chats.list();
                    let previous_footer = app.dialog_footer();
                    let mut changed = false;
                    let started = Instant::now();
                    let mut budget_spent = false;
                    for (index, event) in batch.enumerate() {
                        changed |= app.on_event(event, window, cx);
                        if index + 1 == NETWORK_EVENTS_PER_BATCH
                            || started.elapsed() >= NETWORK_BATCH_BUDGET
                        {
                            budget_spent = true;
                            break;
                        }
                    }
                    if changed {
                        app.sync_dialog_list(previous_list != app.chats.list(), previous_footer);
                        cx.notify();
                    }
                    budget_spent
                });
                match result {
                    Ok(true) => {
                        // Let input and paint run when the event queue stays full.
                        cx.background_executor()
                            .timer(Duration::from_millis(1))
                            .await;
                    }
                    Ok(false) => {}
                    Err(_) => break,
                }
            }
        })
        .detach();
        custom_emoji::set_autoplay(prefs.autoplay_emoji_chat, prefs.autoplay_emoji_status);
        let (custom_emoji_wanted, custom_emoji_wake) = async_channel::bounded::<()>(1);
        custom_emoji::install_notifier(custom_emoji_wanted);
        cx.spawn(async move |app, cx| {
            while custom_emoji_wake.recv().await.is_ok() {
                if app.update(cx, |app, _| app.request_custom_emoji()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            client: None,
            authorization: Authorization::Connecting,
            auth_input,
            composer,
            search_input,
            notification_settings,
            folder_settings,
            device_settings: Default::default(),
            settings_page: None,
            settings_state: OverlayVisibility::Hidden,
            settings_nav_seq: 0,
            settings_nav_forward: true,
            settings_focus: cx.focus_handle(),
            main_menu_state: OverlayVisibility::Hidden,
            main_menu_focus: cx.focus_handle(),
            overlay_seq: 0,
            photo_viewer_focus: cx.focus_handle(),
            video_view: None,
            video_open_seq: 0,
            video_viewer_focus: cx.focus_handle(),
            video_volume: prefs.video_volume.clamp(0., 1.),
            video_volume_before_mute: 1.,
            video_speed: prefs.video_speed.clamp(0.5, 2.5),
            viewer_zoom: Rc::default(),
            profile_avatar_viewer_focus: cx.focus_handle(),
            sidebar_width: prefs.sidebar_width.clamp(260., 540.),
            sidebar_drag_origin: None,
            emoji_picker_open: false,
            emoji_panel: emoji_panel::EmojiPanel::new(prefs.recent_emoji, prefs.emoji_variants),
            emoji_keywords: emoji_keywords::EmojiKeywords::load(),
            archive_collapsed: prefs.archive_collapsed,
            archive_in_main_menu: prefs.archive_in_main_menu,
            interface_animations: prefs.interface_animations,
            autoplay_stickers: prefs.autoplay_stickers,
            autoplay_gifs: prefs.autoplay_gifs,
            autoplay_emoji_chat: prefs.autoplay_emoji_chat,
            autoplay_emoji_status: prefs.autoplay_emoji_status,
            emoji_suggest_selected: None,
            emoji_suggest_dismissed: None,
            emoji_picker_focus: cx.focus_handle(),
            last_typing_sent: None,
            typing_cleanup_task: None,
            saved_messages: None,
            navigation_generation: 0,
            chat_search: ChatSearch::default(),
            global_search: GlobalSearch::default(),
            search_timer: None,
            message_search_input,
            message_search: MessageSearch::default(),
            message_search_timer: None,
            message_search_scroll,
            message_search_list: false,
            message_search_next: false,
            message_search_follow_results: true,
            message_search_jump: None,
            member_search: MemberSearch::default(),
            member_search_input,
            member_search_timer: None,
            date_jump_generation: 0,
            date_jump_pending: None,
            pinned_messages: PinnedMessages::default(),
            pinned_scroll,
            pinned_back_focus: cx.focus_handle(),
            pinned_list_open: false,
            hidden_pin_banners: HashMap::new(),
            pending_message_pin: None,
            pending_unpin_chat: None,
            private_pin_permissions: HashMap::new(),
            chats: Chats::default(),
            chat_list_scroll,
            fresh_messages: anim::Fresh::default(),
            vanishing: Vec::new(),
            media_files: media_player::MediaFiles::default(),
            notifications: desktop_notifications::DesktopNotifications::default(),
            desktop_notifications_enabled: prefs.desktop_notifications,
            notify_sound: prefs.notify_sound,
            notify_flash: prefs.notify_flash,
            notify_view: prefs.notify_view,
            last_alert: None,
            bots: Default::default(),
            pending_tasks: HashSet::new(),
            poll_choices: HashMap::new(),
            pending_votes: HashSet::new(),
            vanish_seq: 0,
            pending_dialog_actions: HashSet::new(),
            recent_mute_periods: Vec::new(),
            search_dialog_ids: Vec::new(),
            chat_list_slide: None,
            history_scroll,
            history_ids: Vec::new(),
            selected_messages: BTreeSet::new(),
            message_selection_focus: cx.focus_handle(),
            history_highlight: None,
            history_highlight_sequence: 0,
            first_history_page: true,
            history_page_failed: false,
            newer_history_failed: false,
            pending_history_reads: HashMap::new(),
            failed_history_read: None,
            qr: None,
            drafts: load_drafts(),
            replies: HashMap::new(),
            editing: None,
            pending_delete: None,
            pending_private_copy: None,
            message_links: HashMap::new(),
            pending_save_message: None,
            saved_forward_retry: None,
            forward_picker,
            forwards: HashMap::new(),
            pending_forward: None,
            forward_after_comment: false,
            active_download: None,
            saved_documents: HashMap::new(),
            photos: Photos::default(),
            avatars: Avatars::default(),
            media_thumbs: stickers::MediaThumbs::default(),
            contacts: Vec::new(),
            contacts_loading: false,
            contacts_error: None,
            contacts_search_input,
            create_title_input,
            create_about_input,
            create_members: HashSet::new(),
            create_pending: false,
            create_error: None,
            logout_pending: false,
            profile,
            info_panel: InfoPanelState::default(),
            info_layer_focus: cx.focus_handle(),
            revealed_spoilers: HashSet::new(),
            attachments: HashMap::new(),
            file_picker_open: false,
            auth_pending: false,
            send_pending: false,
            error: None,
            _subscriptions: vec![
                auth_subscription,
                send_subscription,
                search_subscription,
                message_search_subscription,
                member_search_subscription,
                forward_subscription,
                notification_settings_subscription,
                folder_name_subscription,
                folder_query_subscription,
                prof_first_sub,
                prof_last_sub,
                prof_bio_sub,
                prof_user_sub,
                contacts_search_sub,
                history_activation,
            ],
        }
    }

    fn send(&self, request: Request) {
        if let Some(client) = &self.client {
            client.send(request);
        }
    }

    fn change_dialog(
        &mut self,
        chat: i64,
        list: ChatList,
        action: DialogAction,
        cx: &mut Context<Self>,
    ) {
        if self.authorization != Authorization::Ready
            || self
                .chats
                .row(chat)
                .is_none_or(|dialog| !dialog.allows_action(list, action))
            || !self.pending_dialog_actions.insert(chat)
        {
            return;
        }
        self.send(Request::DialogAction(chat, action));
        cx.notify();
    }

    fn request_qr(&mut self, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Phone || self.auth_pending {
            return;
        }
        self.send_auth(AuthAction::Qr);
        cx.notify();
    }

    fn update_auth_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        let stage = self.authorization;
        self.auth_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.set_masked(stage == Authorization::Password, window, cx);
            if let Some(field) = view::auth_field(stage) {
                input.set_placeholder(field, window, cx);
            }
        });
        if view::auth_field(stage).is_some() {
            self.auth_input.focus_handle(cx).focus(window, cx);
        }
    }

    fn submit_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.auth_pending {
            return;
        }
        let input = self.auth_input.read(cx).value().to_string();
        let value = if self.authorization == Authorization::Password {
            input.as_str()
        } else {
            input.trim()
        };
        if value.is_empty() {
            return;
        }
        let action = match self.authorization {
            Authorization::Phone => AuthAction::Phone(value.into()),
            Authorization::Code => AuthAction::Code(value.into()),
            Authorization::Password => AuthAction::Password(value.into()),
            Authorization::Email => AuthAction::Email(value.into()),
            Authorization::EmailCode => AuthAction::EmailCode(value.into()),
            _ => return,
        };
        self.send_auth(action);
        if self.authorization == Authorization::Password {
            self.auth_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        cx.notify();
    }

    fn send_auth(&mut self, action: AuthAction) {
        self.auth_pending = true;
        self.error = None;
        self.send(Request::Auth(action));
    }

    fn back_to_phone(&mut self, cx: &mut Context<Self>) {
        if !self.auth_pending {
            self.send_auth(AuthAction::Back);
            cx.notify();
        }
    }

    fn select_chat(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.select_chat_target(id, None, window, cx);
    }

    fn select_chat_target(
        &mut self,
        id: i64,
        target: Option<MessageKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation_generation = self.navigation_generation.wrapping_add(1);
        self.close_settings(window, cx);
        if self.send_pending {
            return;
        }
        if self.chats.selected() == Some(id) {
            if let Some(target) = target {
                self.clear_message_search();
                self.pinned_list_open = false;
                if let Some(pending) = self.chats.history_target() {
                    self.chats.cancel_history_jump(pending);
                }
                self.reveal_message(target, None, cx);
            }
            return;
        }
        self.clear_message_search();
        self.pinned_list_open = false;
        self.pinned_messages.select(id);
        self.pinned_scroll.reset(1);
        self.restore_draft(window, cx);
        if let Some(previous) = self.chats.selected() {
            let draft = self.composer.read(cx).value();
            if draft.is_empty() {
                self.drafts.remove(&previous);
            } else {
                self.drafts.insert(previous, draft);
            }
            save_drafts(&self.drafts);
        }
        let draft = self.drafts.remove(&id).unwrap_or_default();
        if !draft.is_empty() {
            save_drafts(&self.drafts);
        }
        self.composer
            .update(cx, |input, cx| input.set_value(draft, window, cx));
        self.reset_history(id);
        self.emoji_picker_open = false;
        if self.info_panel.is_open() && self.info_panel.peer != Some(id) {
            self.info_panel.peer = Some(id);
            self.request_peer_info(id);
        }
        if let Some(target) = target {
            self.reveal_message(target, None, cx);
        } else {
            self.chats.prepare_unread_history();
            self.load_history_page(cx);
        }
        self.load_pinned_messages(cx);
    }

    fn open_history(&mut self, id: i64, at_unread: bool, cx: &mut Context<Self>) {
        self.reset_history(id);
        self.emoji_picker_open = false;
        if self.info_panel.is_open() && self.info_panel.peer != Some(id) {
            self.info_panel.peer = Some(id);
            self.request_peer_info(id);
        }
        if at_unread {
            self.chats.prepare_unread_history();
        }
        self.load_history_page(cx);
    }

    fn reset_history(&mut self, id: i64) {
        self.pending_private_copy = None;
        self.message_links.clear();
        self.reset_bot_controls();
        self.poll_choices.clear();
        self.chats.select(id);
        if self
            .chats
            .row(id)
            .is_some_and(|row| row.kind == session::ChatKind::Bot)
            && !self.info_panel.is_open()
            && self.chats.peer_info(id).is_none()
        {
            self.request_peer_info(id);
        }
        self.history_ids.clear();
        self.selected_messages.clear();
        self.history_highlight = None;
        self.history_scroll.reset(2);
        self.history_scroll.set_follow_mode(FollowMode::Tail);
        self.first_history_page = true;
        self.newer_history_failed = false;
        self.failed_history_read = None;
        self.history_page_failed = false;
        self.error = None;
    }

    fn select_list(&mut self, list: ChatList, cx: &mut Context<Self>) {
        self.navigation_generation = self.navigation_generation.wrapping_add(1);
        let current = self.chats.list();
        if current != list {
            let direction = if self.chats.list_index(list) < self.chats.list_index(current) {
                -1.
            } else {
                1.
            };
            let sequence = self.chat_list_slide.map_or(1, |(sequence, _)| sequence + 1);
            self.chat_list_slide = Some((sequence, direction));
            self.chats.select_list(list);
            self.sync_dialog_list(true, None);
            if !self.chats.list_started() {
                self.load_chat_list(cx);
            }
            cx.notify();
        }
    }

    fn update_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value();
        if self.authorization != Authorization::Ready || !self.chat_search.update_query(&query) {
            return;
        }
        self.search_timer = None;
        self.global_search.reset(&query);
        self.sync_dialog_list(true, None);
        if self.chat_search.active() {
            let request = self.chat_search.request(PeerSearchScope::Sidebar);
            let delay = cx.background_executor().timer(SEARCH_DEBOUNCE);
            self.search_timer = Some(cx.spawn(async move |entity, cx| {
                delay.await;
                let _ = entity.update(cx, |app, cx| {
                    app.search_timer.take();
                    if app.authorization == Authorization::Ready {
                        app.send(request);
                        app.load_global_matches(cx);
                    }
                });
            }));
        }
        cx.notify();
    }

    fn load_global_matches(&mut self, cx: &mut Context<Self>) {
        if self.search_timer.is_none()
            && let Some(request) = self.global_search.begin()
        {
            self.send(request);
            self.remeasure_global_search_rows();
            cx.notify();
        }
    }

    fn remeasure_global_search_rows(&self) {
        let count = self.chat_list_scroll.item_count();
        if count > 0 {
            self.chat_list_scroll.remeasure_items(count - 1..count);
        }
    }

    fn open_message_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.selected() else {
            return;
        };
        if self.pinned_list_open || self.settings_page.is_some() {
            return;
        }
        if !self.message_search.is_open() {
            self.selected_messages.clear();
            self.message_search_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.message_search.set_chat(Some(chat));
            self.error = None;
        }
        self.message_search_input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn clear_message_search(&mut self) {
        self.message_search.set_chat(None);
        self.clear_member_search();
        self.reset_message_matches();
    }

    fn reset_message_matches(&mut self) {
        self.date_jump_pending = None;
        self.message_search_timer = None;
        self.message_search_list = false;
        self.message_search_next = false;
        self.message_search_follow_results = true;
        self.message_search_scroll.reset(1);
        if let Some(target) = self.message_search_jump.take() {
            self.chats.cancel_history_jump(target);
        }
    }

    fn close_message_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_message_search();
        self.resume_initial_history(cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn resume_initial_history(&mut self, cx: &mut Context<Self>) {
        if self.first_history_page && self.history_ids.is_empty() && !self.chats.is_loading() {
            self.load_history_page(cx);
        }
    }

    fn update_message_search(&mut self, cx: &mut Context<Self>) {
        let query = self.message_search_input.read(cx).value();
        if !self.message_search.update_query(&query) {
            return;
        }
        self.reset_message_matches();
        self.resume_initial_history(cx);
        if self.message_search.has_query() {
            let delay = cx.background_executor().timer(SEARCH_DEBOUNCE);
            self.message_search_timer = Some(cx.spawn(async move |entity, cx| {
                delay.await;
                let _ = entity.update(cx, |app, cx| {
                    app.message_search_timer.take();
                    app.load_message_matches(cx);
                });
            }));
        }
        cx.notify();
    }

    fn load_message_matches(&mut self, cx: &mut Context<Self>) {
        if self.authorization == Authorization::Ready
            && let Some(request) = self.message_search.begin()
        {
            self.send(request);
            self.refresh_message_search_footer();
            cx.notify();
        }
    }

    fn refresh_message_search_footer(&self) {
        let count = self.message_search.results().len();
        self.message_search_scroll.remeasure_items(count..count + 1);
    }

    fn show_message_match(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(target) = self.message_search.select(index) else {
            return;
        };
        self.message_search_next = false;
        self.date_jump_pending = None;
        self.message_search_list = false;
        if let Some(pending) = self.chats.history_target() {
            if pending == target {
                cx.notify();
                return;
            }
            self.chats.cancel_history_jump(pending);
        }
        self.reveal_message(target, None, cx);
        self.message_search_jump = self.chats.history_target();
        cx.notify();
    }

    fn step_message_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        if !self.message_search.can_step(forward) {
            return;
        }
        let index = self
            .message_search
            .current_index()
            .map_or(0, |index| if forward { index + 1 } else { index - 1 });
        if index < self.message_search.results().len() {
            self.show_message_match(index, cx);
        } else {
            self.message_search_next = true;
            self.load_message_matches(cx);
        }
    }

    fn apply_message_matches(
        &mut self,
        generation: u64,
        before: i32,
        page: Result<session::MessageSearchPage, ()>,
        cx: &mut Context<Self>,
    ) -> bool {
        let previous_count = self.message_search.results().len();
        if !self.message_search.apply(generation, before, page) {
            return false;
        }
        let count = self.message_search.results().len();
        self.message_search_scroll.splice(
            previous_count..previous_count + 1,
            count - previous_count + 1,
        );
        if count > 0
            && (self.message_search_follow_results && previous_count == 0
                || self.message_search_next && count > previous_count)
        {
            self.show_message_match(previous_count, cx);
        } else if count == previous_count
            && (count == 0 || self.message_search_next)
            && self.message_search.state() == PageState::Available
        {
            self.load_message_matches(cx);
        } else if self.message_search.state() == PageState::Complete {
            self.message_search_next = false;
        }
        true
    }

    fn load_pinned_messages(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.pinned_messages.begin() {
            self.send(request);
            let count = self.pinned_messages.items().len();
            self.pinned_scroll.remeasure_items(count..count + 1);
            cx.notify();
        }
    }

    fn refresh_pinned_messages(&mut self, cx: &mut Context<Self>) {
        self.pinned_messages.refresh();
        self.load_pinned_messages(cx);
    }

    fn show_pinned_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_messages.clear();
        self.clear_message_search();
        self.pinned_scroll.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        self.pinned_list_open = true;
        self.pinned_back_focus.focus(window, cx);
        cx.notify();
    }

    fn jump_to_pinned_message(
        &mut self,
        target: MessageKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pinned_messages.by_key(target).is_none() {
            return;
        }
        if self.pinned_list_open {
            self.pinned_list_open = false;
            self.focus_composer(window, cx);
        }
        if let Some(pending) = self
            .chats
            .history_target()
            .filter(|&pending| pending != target)
        {
            self.chats.cancel_history_jump(pending);
        }
        self.reveal_message(target, None, cx);
        cx.notify();
    }

    fn can_change_message_pins(&self, chat: i64) -> bool {
        match self
            .chats
            .row(chat)
            .and_then(|dialog| dialog.message_pin_peer.as_ref())
        {
            Some(MessagePinPeer::Private(_)) => {
                self.private_pin_permissions.get(&chat) == Some(&true)
            }
            Some(_) => true,
            None => false,
        }
    }

    fn pin_action_pending(&self) -> bool {
        self.pending_message_pin.is_some() || self.pending_unpin_chat.is_some()
    }

    fn can_unpin_all(&self, chat: i64) -> bool {
        self.can_change_message_pins(chat)
            && self
                .chats
                .row(chat)
                .is_some_and(|dialog| dialog.can_unpin_all_messages)
            && self.pinned_messages.total() > 0
    }

    fn unpin_all_messages(&mut self, chat: i64, cx: &mut Context<Self>) {
        if self.authorization == Authorization::Ready
            && self.chats.selected() == Some(chat)
            && !self.pin_action_pending()
            && self.can_unpin_all(chat)
        {
            self.pending_unpin_chat = Some(chat);
            self.send(Request::UnpinAllMessages(chat));
            cx.notify();
        }
    }

    fn message_pin_state(&self, target: MessageKey) -> Option<(&MessagePinPeer, bool)> {
        if self.chats.selected() != Some(target.chat)
            || self.pin_action_pending()
            || !self.can_change_message_pins(target.chat)
        {
            return None;
        }
        let peer = self.chats.row(target.chat)?.message_pin_peer.as_ref()?;
        if let Some(message) = self.chats.message_at(target) {
            return (message.regular && !message.ephemeral_media).then_some((
                peer,
                message.pinned || self.pinned_messages.by_key(target).is_some(),
            ));
        }
        self.pinned_messages.by_key(target).map(|_| (peer, true))
    }

    fn change_message_pin(
        &mut self,
        target: MessageKey,
        change: MessagePinChange,
        cx: &mut Context<Self>,
    ) {
        if self.authorization != Authorization::Ready
            || self
                .message_pin_state(target)
                .is_none_or(|(_, pinned)| pinned != matches!(change, MessagePinChange::Unpin))
        {
            return;
        }
        self.pending_message_pin = Some(target);
        self.send(Request::ChangeMessagePin(target, change));
        cx.notify();
    }

    fn load_chat_list(&mut self, cx: &mut Context<Self>) {
        let previous_footer = self.dialog_footer();
        if let Some(request) = self.chats.start_list_page() {
            self.send(request);
            self.sync_dialog_list(false, previous_footer);
            cx.notify();
        }
    }

    /// Telegram Desktop shows the archive as a chat list row at the top of All chats.
    fn archive_row_visible(&self) -> bool {
        !self.archive_in_main_menu
            && !self.chat_search.active()
            && self.chats.list() == ChatList::Main
            && !self.chats.archived_titles().is_empty()
    }

    /// `fillArchiveActions`: Collapse / Expand.
    pub(crate) fn toggle_archive_collapsed(&mut self, cx: &mut Context<Self>) {
        self.archive_collapsed = !self.archive_collapsed;
        self.persist_ui_preferences();
        self.chat_list_scroll.remeasure();
        cx.notify();
    }

    /// `fillArchiveActions`: Move to main menu / Move to chat list.
    pub(crate) fn toggle_archive_in_main_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.archive_in_main_menu = !self.archive_in_main_menu;
        if self.archive_in_main_menu {
            window.push_notification(
                gpui_kit::component::notification::Notification::info(
                    "Archive moved to the main menu!
Right click the archive button to return the Archive to your chat list.",
                ),
                cx,
            );
        }
        self.persist_ui_preferences();
        self.chat_list_scroll.remeasure();
        cx.notify();
    }

    fn dialog_ids(&self) -> &[i64] {
        if self.chat_search.active() {
            &self.search_dialog_ids
        } else {
            self.chats.row_ids()
        }
    }

    fn sync_dialog_list(&mut self, reset: bool, previous_footer: Option<view::DialogFooter>) {
        let previous_peer_count = self.search_dialog_ids.len();
        self.search_dialog_ids.clear();
        if self.chat_search.active() {
            self.search_dialog_ids.extend(
                self.chat_search
                    .ids(&self.chats)
                    .filter(|&id| self.chats.row(id).is_some()),
            );
        }
        let searching = self.chat_search.active();
        let peers = self.dialog_ids().len();
        let count = peers
            + 1
            + if searching {
                2 + self.global_search.results.len()
            } else {
                0
            };
        let old_count = self.chat_list_scroll.item_count();
        if reset {
            self.chat_list_scroll.reset(count);
        } else if searching && peers != previous_peer_count {
            let start = peers.min(previous_peer_count);
            self.chat_list_scroll
                .splice(start..old_count, count - start);
        } else if count != old_count {
            // Replace the former footer along with the rows added or removed at the end.
            let start = count.min(old_count) - 1;
            self.chat_list_scroll
                .splice(start..old_count, count - start);
        } else if self.dialog_footer() != previous_footer {
            self.chat_list_scroll.remeasure_items(peers..peers + 1);
        }
    }

    fn load_history_page(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.chats.start_history_page() else {
            return;
        };
        self.history_page_failed = false;
        self.send(request);
        cx.notify();
    }

    fn load_newer_history_page(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.chats.start_newer_history_page() {
            self.newer_history_failed = false;
            self.send(request);
            cx.notify();
        }
    }

    fn can_read_visible_history(&self) -> bool {
        self.authorization == Authorization::Ready
            && self.settings_page.is_none()
            && !self.first_history_page
            && !self.pinned_list_open
            && !self.message_search_list
            && !self.file_picker_open
            && self.chats.selected().is_some_and(|chat| {
                !self.pending_history_reads.contains_key(&chat)
                    && !self.pending_dialog_actions.contains(&chat)
                    && self
                        .chats
                        .row(chat)
                        .is_some_and(|row| row.can_change_unread && !row.is_self && row.unread > 0)
            })
    }

    fn read_visible_history(
        &mut self,
        target: MessageKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_read_visible_history()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || self.chats.selected() != Some(target.chat)
            || self.failed_history_read == Some(target)
            || !self
                .chats
                .message_at(target)
                .is_some_and(|message| message.regular && !message.outgoing)
            || !self
                .chats
                .row(target.chat)
                .is_some_and(|dialog| target.id > i64::from(dialog.read_inbox_through))
        {
            return;
        }
        self.pending_history_reads.insert(target.chat, target.id);
        self.send(Request::ReadHistory(target));
    }

    fn jump_to_history_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = self.chats.selected() {
            if self.chats.historical_view() {
                self.restore_draft(window, cx);
                self.open_history(chat, false, cx);
            } else {
                self.chats.clear_reply_returns();
                self.history_scroll.set_follow_mode(FollowMode::Tail);
                cx.notify();
            }
            self.focus_composer(window, cx);
        }
    }

    fn sync_history_rows(&mut self, edited_message: Option<i64>) {
        let next: Vec<_> = self.chats.message_ids().collect();
        let old = &self.history_ids;
        let unchanged_start = old.iter().zip(&next).take_while(|(a, b)| a == b).count();
        let unchanged_end = old[unchanged_start..]
            .iter()
            .rev()
            .zip(next[unchanged_start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        if unchanged_start != old.len() || unchanged_start != next.len() {
            self.history_scroll.splice(
                unchanged_start + 1..old.len() - unchanged_end + 1,
                next.len() - unchanged_start - unchanged_end,
            );
            if unchanged_end > 0 {
                let following = next.len() - unchanged_end + 1;
                self.history_scroll
                    .remeasure_items(following..following + 1);
            }
        }
        if let Some(id) = edited_message
            && let Ok(index) = next.binary_search(&id)
        {
            let anchor = self.history_scroll.logical_scroll_top();
            self.history_scroll.splice(index + 1..index + 2, 1);
            if index + 1 < next.len() {
                self.history_scroll.remeasure_items(index + 2..index + 3);
            }
            if anchor.item_ix == index + 1 && !self.history_scroll.is_following_tail() {
                self.history_scroll.scroll_to(anchor);
            }
        }
        self.history_ids = next;
        self.selected_messages
            .retain(|id| self.history_ids.binary_search(id).is_ok());
    }

    fn toggle_message_selection(
        &mut self,
        target: MessageKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.send_pending
            || !self
                .chats
                .message_at(target)
                .is_some_and(|message| message.regular)
        {
            return;
        }
        if self.selected_messages.remove(&target.id) {
            if self.selected_messages.is_empty() {
                self.focus_composer(window, cx);
            }
        } else if self.selected_messages.len() < session::MAX_SELECTED_MESSAGES {
            let first = self.selected_messages.is_empty();
            self.selected_messages.insert(target.id);
            if first {
                self.clear_message_search();
                self.pinned_list_open = false;
                self.message_selection_focus.focus(window, cx);
            }
        }
        cx.notify();
    }

    fn clear_message_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_messages.clear();
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn attach_file(&mut self, cx: &mut Context<Self>) {
        let Some(chat_id) = self.chats.selected() else {
            return;
        };
        if self.file_picker_open || self.send_pending || self.editing.is_some() {
            return;
        }

        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Attach a file".into()),
        });
        self.file_picker_open = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |entity, cx| {
            let paths = picker.await;
            let attachment = if let Ok(Ok(Some(paths))) = &paths
                && let Some(path) = paths.last().filter(|path| path.to_str().is_some())
            {
                let path = path.clone();
                Some(
                    cx.background_spawn(async move {
                        let as_photo = photo_upload::is_supported(&path).then_some(true);
                        OutgoingAttachment { path, as_photo }
                    })
                    .await,
                )
            } else {
                None
            };
            let _ = entity.update(cx, |app, cx| {
                app.file_picker_open = false;
                match paths {
                    Ok(Ok(Some(_))) => {
                        if let Some(attachment) = attachment {
                            app.attachments.insert(chat_id, attachment);
                        } else {
                            app.error = Some("The selected file path could not be used.".into());
                        }
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(_)) | Err(_) => {
                        app.error = Some("Could not open the file picker.".into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_attachment(&mut self, cx: &mut Context<Self>) {
        if let Some(chat_id) = self.chats.selected() {
            self.attachments.remove(&chat_id);
            cx.notify();
        }
    }

    fn set_attachment_as_photo(&mut self, as_photo: bool, cx: &mut Context<Self>) {
        if !self.send_pending
            && let Some(chat) = self.chats.selected()
            && let Some(attachment) = self.attachments.get_mut(&chat)
            && attachment.as_photo.is_some()
        {
            attachment.as_photo = Some(as_photo);
            cx.notify();
        }
    }

    fn start_reply(&mut self, target: MessageKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.send_pending
            || !self
                .chats
                .message_at(target)
                .is_some_and(|message| message.regular)
        {
            return;
        }
        self.restore_draft(window, cx);
        self.replies.insert(target.chat, target);
        self.focus_composer(window, cx);
        self.error = None;
        cx.notify();
    }

    fn start_edit(&mut self, target: MessageKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.send_pending || self.file_picker_open {
            return;
        }
        let Some(message) = self
            .chats
            .message_at(target)
            .filter(|message| message.editable)
        else {
            return;
        };
        let text = message.text.clone();
        let draft = self
            .editing
            .take()
            .map_or_else(|| self.composer.read(cx).value(), |editing| editing.draft);
        self.editing = Some(MessageEdit { target, draft });
        self.composer
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.focus_composer(window, cx);
        self.error = None;
        cx.notify();
    }

    fn edit_last_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some()
            || !self.composer.read(cx).value().is_empty()
            || self
                .chats
                .selected()
                .is_some_and(|chat| self.replies.contains_key(&chat))
        {
            return;
        }
        let target = self
            .history_ids
            .iter()
            .rev()
            .filter_map(|&id| self.chats.message(id))
            .find(|message| message.editable)
            .map(session::Message::key);
        if let Some(target) = target {
            self.start_edit(target, window, cx);
        }
    }

    fn move_reply(&mut self, previous: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.send_pending || self.editing.is_some() {
            return;
        }
        let Some(chat) = self.chats.selected() else {
            return;
        };
        let current = self.replies.get(&chat).map(|target| target.id);
        let target = if previous {
            self.history_ids.iter().rev().copied().find(|&id| {
                current.is_none_or(|current| id < current)
                    && self
                        .chats
                        .message(id)
                        .is_some_and(|message| message.regular)
            })
        } else {
            let Some(current) = current else {
                return;
            };
            self.history_ids.iter().copied().find(|&id| {
                id > current
                    && self
                        .chats
                        .message(id)
                        .is_some_and(|message| message.regular)
            })
        };
        if let Some(id) = target {
            let target = MessageKey { chat, id };
            self.start_reply(target, window, cx);
            if let Ok(index) = self.history_ids.binary_search(&target.id) {
                self.history_scroll.pause_following_tail();
                self.history_scroll.scroll_to_reveal_item(index + 1);
                cx.notify();
            }
        } else if !previous {
            self.cancel_composer_action(window, cx);
        }
    }

    fn restore_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.take() {
            self.composer
                .update(cx, |input, cx| input.set_value(editing.draft, window, cx));
        }
    }

    fn cancel_composer_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.send_pending {
            return;
        }
        if self.editing.is_some() {
            self.restore_draft(window, cx);
        } else if let Some(chat) = self.chats.selected()
            && self.forwards.remove(&chat).is_none()
        {
            self.replies.remove(&chat);
        }
        self.focus_composer(window, cx);
        self.error = None;
        cx.notify();
    }

    fn focus_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_page.is_none() {
            if self.selected_messages.is_empty() {
                self.composer.focus_handle(cx).focus(window, cx);
            } else {
                self.message_selection_focus.focus(window, cx);
            }
        }
    }

    fn reveal_message(
        &mut self,
        target: MessageKey,
        origin: Option<MessageKey>,
        cx: &mut Context<Self>,
    ) {
        if self.chats.selected() != Some(target.chat)
            || self.chats.history_target().is_some()
            || origin
                .is_some_and(|origin| origin == target || self.chats.message_at(origin).is_none())
        {
            return;
        }
        if let Ok(index) = self.history_ids.binary_search(&target.id) {
            self.chats.record_message_jump(target, origin);
            self.error = None;
            self.history_scroll.pause_following_tail();
            self.history_scroll.scroll_to_reveal_item(index + 1);
            self.highlight_history_message(target, cx);
        } else if let Some(request) = self.chats.start_history_jump(target, origin) {
            self.error = None;
            self.send(request);
            cx.notify();
        }
    }

    fn highlight_history_message(&mut self, target: MessageKey, cx: &mut Context<Self>) {
        self.history_highlight = Some(target);
        self.history_highlight_sequence += 1;
        let sequence = self.history_highlight_sequence;
        let delay = cx.background_executor().timer(MESSAGE_HIGHLIGHT_DURATION);
        cx.spawn(async move |entity, cx| {
            delay.await;
            let _ = entity.update(cx, |app, cx| {
                if app.history_highlight_sequence == sequence {
                    app.history_highlight = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn downloadable_media(&self, target: MessageKey) -> Option<(DownloadMedia, String, u64)> {
        if let Some(document) = self.chats.downloadable_document(target) {
            return Some((
                DownloadMedia::Document(document.id),
                document.name.clone(),
                document.size,
            ));
        }
        let photo = self.chats.message_at(target)?.photo.as_ref()?;
        let key = session::PhotoKey {
            message: target,
            id: photo.id,
        };
        (self.chats.shareable_photo(key).is_some() && self.photos.is_revealed(key, photo)).then(
            || {
                (
                    DownloadMedia::Photo(photo.id),
                    format!("photo_{}.jpg", target.id),
                    photo.size,
                )
            },
        )
    }

    fn save_media_as(&mut self, target: MessageKey, cx: &mut Context<Self>) {
        if self.file_picker_open || self.active_download.is_some() {
            return;
        }
        let Some((media, name, size)) = self.downloadable_media(target) else {
            return;
        };
        let suggested_name = suggested_download_name(&name);
        let user_dirs = directories::UserDirs::new();
        let directory = user_dirs
            .as_ref()
            .and_then(|dirs| dirs.download_dir())
            .unwrap_or(Path::new(""));
        let picker = cx.prompt_for_new_path(directory, Some(&suggested_name));
        self.file_picker_open = true;
        cx.notify();
        cx.spawn(async move |entity, cx| {
            let result = picker.await;
            let _ = entity.update(cx, |app, cx| {
                app.file_picker_open = false;
                match result {
                    Ok(Ok(Some(destination)))
                        if app.authorization == Authorization::Ready
                            && app
                                .downloadable_media(target)
                                .is_some_and(|(current, _, _)| current == media) =>
                    {
                        app.send(Request::DownloadMedia {
                            target,
                            media,
                            destination,
                        });
                        app.active_download = Some(ActiveDownload {
                            target,
                            media,
                            name,
                            size,
                            received: 0,
                            cancelling: false,
                            open_when_done: false,
                        });
                        app.error = None;
                    }
                    Ok(Ok(Some(_))) => {
                        app.error = Some("The original file is no longer available.".into())
                    }
                    Ok(Ok(None)) => {}
                    Ok(Err(_)) | Err(_) => {
                        app.error = Some("Could not open the save dialog.".into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a video or GIF in the media viewer and a document or voice message with
    /// the system player, downloading it into the media cache first when needed.
    fn open_media(&mut self, target: MessageKey, window: &mut Window, cx: &mut Context<Self>) {
        let in_viewer = self.plays_in_viewer(target);
        if in_viewer {
            self.show_video_viewer(target, window, cx);
        }
        if let Some(path) = self
            .saved_document_path(target)
            .filter(|path| path.is_file())
            .map(Path::to_path_buf)
        {
            self.open_downloaded(target, &path, in_viewer, cx);
            return;
        }
        if self.active_download.is_some() || self.authorization != Authorization::Ready {
            return;
        }
        let Some((media, name, size)) = self.downloadable_media(target) else {
            return;
        };
        let Some(dir) = media_cache_dir() else {
            self.error = Some("Could not create the media cache folder.".into());
            cx.notify();
            return;
        };
        let destination = dir.join(format!(
            "{}_{}_{}",
            target.chat,
            target.id,
            suggested_download_name(&name)
        ));
        if std::fs::metadata(&destination).is_ok_and(|meta| meta.len() == size && size > 0) {
            self.saved_documents
                .insert(target, (media, destination.clone()));
            self.open_downloaded(target, &destination, in_viewer, cx);
            cx.notify();
            return;
        }
        self.send(Request::DownloadMedia {
            target,
            media,
            destination,
        });
        self.active_download = Some(ActiveDownload {
            target,
            media,
            name,
            size,
            received: 0,
            cancelling: false,
            open_when_done: true,
        });
        self.error = None;
        cx.notify();
    }

    fn open_downloaded(
        &mut self,
        target: MessageKey,
        path: &std::path::Path,
        in_viewer: bool,
        cx: &mut Context<Self>,
    ) {
        if in_viewer {
            self.play_video_file(target, path, cx);
        } else {
            cx.open_with_system(path);
        }
    }

    fn cancel_download(&mut self, target: MessageKey, cx: &mut Context<Self>) {
        if let Some(download) = self
            .active_download
            .as_mut()
            .filter(|download| download.target == target && !download.cancelling)
        {
            download.cancelling = true;
            self.send(Request::CancelDownload(target));
            cx.notify();
        }
    }

    fn saved_document_path(&self, target: MessageKey) -> Option<&Path> {
        let (media, path) = self.saved_documents.get(&target)?;
        self.downloadable_media(target)
            .is_some_and(|(current, _, _)| current == *media)
            .then_some(path.as_path())
    }

    fn show_saved_document(&mut self, target: MessageKey, cx: &mut Context<Self>) {
        if let Some(path) = self.saved_document_path(target) {
            if path.is_file() {
                cx.reveal_path(path);
            } else {
                self.saved_documents.remove(&target);
                self.error = Some("The saved file is no longer at that location.".into());
                cx.notify();
            }
        }
    }

    fn copy_message_text(&mut self, target: MessageKey, cx: &mut Context<Self>) {
        let Some(text) = self.chats.copy_text(target) else {
            return;
        };
        self.photos.cancel_copy();
        if target.chat > 0 {
            self.pending_private_copy = Some(target);
            self.send(Request::CheckPrivateCopy(target));
        } else {
            self.pending_private_copy = None;
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    pub(crate) fn set_theme(&mut self, mode: theme::AppTheme, cx: &mut Context<Self>) {
        theme::apply_theme(mode, cx);
        self.persist_ui_preferences();
        cx.notify();
    }

    /// Sends the custom emoji IDs painted since the last batch
    /// (`CustomEmojiManager::request`).
    fn request_custom_emoji(&mut self) {
        if self.authorization != Authorization::Ready {
            return;
        }
        loop {
            let batch = custom_emoji::take_wanted();
            if batch.is_empty() {
                break;
            }
            self.send(Request::LoadCustomEmoji(batch));
        }
    }

    /// Uses the cached custom emoji file or downloads it.
    fn request_custom_emoji_file(&mut self, thumb: session::MediaThumb) {
        let Some(kind) = media_player::kind(&thumb) else {
            return;
        };
        if let Some(path) = self.media_files.path(&thumb, kind) {
            custom_emoji::file_ready(thumb.doc_id, path);
        } else if self.media_files.should_request(&thumb, kind) {
            self.send(Request::LoadMediaFile(thumb));
        }
    }

    pub(crate) fn persist_ui_preferences(&self) {
        theme::save_ui_preferences(&theme::UiPreferences {
            theme: theme::current_theme(),
            sidebar_width: self.sidebar_width,
            recent_emoji: self.emoji_panel.recent.clone(),
            emoji_variants: self.emoji_panel.variants.clone(),
            archive_collapsed: self.archive_collapsed,
            archive_in_main_menu: self.archive_in_main_menu,
            interface_animations: self.interface_animations,
            autoplay_stickers: self.autoplay_stickers,
            autoplay_gifs: self.autoplay_gifs,
            autoplay_emoji_chat: self.autoplay_emoji_chat,
            autoplay_emoji_status: self.autoplay_emoji_status,
            video_volume: self.video_volume,
            video_speed: self.video_speed,
            desktop_notifications: self.desktop_notifications_enabled,
            notify_sound: self.notify_sound,
            notify_flash: self.notify_flash,
            notify_view: self.notify_view,
        });
        custom_emoji::set_autoplay(self.autoplay_emoji_chat, self.autoplay_emoji_status);
    }

    pub(crate) fn apply_composer_format(
        &mut self,
        marker: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.composer.read(cx).value().to_string();
        let formatted = if current.is_empty() {
            format!("{marker}{marker}")
        } else if current.starts_with(marker)
            && current.ends_with(marker)
            && current.len() > marker.len() * 2
        {
            current[marker.len()..current.len() - marker.len()].to_owned()
        } else {
            format!("{marker}{current}{marker}")
        };
        self.composer
            .update(cx, |input, cx| input.set_value(formatted, window, cx));
        cx.notify();
    }

    pub(crate) fn insert_emoji(
        &mut self,
        emoji: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = emoji.to_owned();
        self.composer
            .update(cx, |input, cx| input.replace(text, window, cx));
        self.emoji_panel.increment_recent(emoji);
        self.persist_ui_preferences();
        self.maybe_send_typing(cx);
        cx.notify();
    }

    /// Telegram Desktop's `ThanosEffect` for deleted messages: the model drops the
    /// message at once and a snapshot keeps dissolving over its last bounds for
    /// `kBaseDuration + width * kPerPixelDuration`, capped at `kMaxDuration`.
    fn start_vanishing(
        &mut self,
        chat: Option<i64>,
        ids: &[i64],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selected) = self.chats.selected() else {
            return;
        };
        if cx.reduce_motion()
            || !chat.map_or(!session::is_channel_chat(selected), |chat| chat == selected)
        {
            return;
        }
        let viewport = self.history_scroll.viewport_bounds();
        let mut longest = Duration::ZERO;
        for (position, id) in self.history_ids.iter().enumerate() {
            if !ids.contains(id) {
                continue;
            }
            let (Some(message), Some(bounds)) = (
                self.chats.message(*id),
                self.history_scroll.bounds_for_item(position + 1),
            ) else {
                continue;
            };
            if !bounds.intersects(&viewport) {
                continue;
            }
            let width = f32::from(bounds.size.width);
            let duration = Duration::from_millis((400. + width * 0.15).clamp(400., 600.) as u64);
            longest = longest.max(duration);
            self.vanish_seq = self.vanish_seq.wrapping_add(1);
            self.vanishing.push(VanishingMessage {
                message: message.clone(),
                bounds,
                duration,
                seq: self.vanish_seq,
            });
        }
        if longest.is_zero() {
            return;
        }
        let last = self.vanish_seq;
        cx.spawn_in(window, async move |entity, cx| {
            cx.background_executor().timer(longest).await;
            let _ = entity.update(cx, |app, cx| {
                app.vanishing.retain(|ghost| ghost.seq > last);
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the chat of a clicked notification (`Window::Notifications::Manager::openNotificationMessage`).
    pub(crate) fn open_notification_target(
        &mut self,
        target: MessageKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chats.selected() != Some(target.chat) {
            self.select_chat(target.chat, window, cx);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Developer aid: `PG_FAKE_NOTIFY=1` feeds fake incoming messages from the top
    /// dialogs into the notification path every 1.5 s. Nothing reaches Telegram.
    fn start_fake_notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::env::var_os("PG_FAKE_NOTIFY").is_none() {
            return;
        }
        cx.spawn_in(window, async move |app, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            for step in 0..6i64 {
                let _ = app.update_in(cx, |app, window, cx| {
                    let ids = app.chats.row_ids().to_vec();
                    let Some(&chat) = ids.get(step as usize % ids.len().max(1)) else {
                        return;
                    };
                    let mut message = session::Message::plain(
                        900_000 + step,
                        chat,
                        "Test notification: this preview is long enough to wrap onto a second line of text",
                    );
                    if chat < 0 {
                        message.sender_name = Some("Tester".into());
                    }
                    app.desktop_notifications_enabled = true;
                    app.notify_incoming(&message, window, cx);
                });
                cx.background_executor().timer(Duration::from_millis(1500)).await;
            }
        })
        .detach();
    }

    fn refresh_emoji_keywords(&mut self) {
        if self.authorization != Authorization::Ready {
            return;
        }
        for (lang, from_version) in self.emoji_keywords.take_refresh_requests() {
            self.send(Request::LoadEmojiKeywords { lang, from_version });
        }
    }

    /// `SuggestionsController::getEmojiQuery` and `EmojiKeywords::queryMine`: the
    /// query under the caret and its results, recent emoji first, with remembered
    /// skin tones.
    pub(crate) fn emoji_suggestions(
        &self,
        cx: &App,
    ) -> Option<(emoji_keywords::Query, Vec<emoji::EmojiIndex>)> {
        let input = self.composer.read(cx);
        let text = input.value().to_string();
        if self.emoji_suggest_dismissed.as_deref() == Some(text.as_str()) {
            return None;
        }
        let selection = input.selected_range();
        if !selection.is_empty() {
            return None;
        }
        let query = emoji_keywords::find_query(&self.emoji_keywords, &text, input.cursor())?;
        let mut results = self.emoji_keywords.query(&query.text, query.exact);
        if results.is_empty() {
            return None;
        }
        let mut front = 0;
        for index in self.emoji_panel.recent_indices() {
            if let Some(position) = results.iter().position(|&found| found == index)
                && position >= front
            {
                results[front..=position].rotate_right(1);
                front += 1;
            }
        }
        results.truncate(emoji_keywords::SUGGESTION_LIMIT);
        for result in &mut results {
            if emoji::has_skin_tones(*result)
                && let Some(variant) = self
                    .emoji_panel
                    .variants
                    .get(emoji::text(*result))
                    .and_then(|variant| emoji::find_index(variant))
            {
                *result = variant;
            }
        }
        Some((query, results))
    }

    fn composer_changed_for_suggestions(&mut self, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().to_string();
        if self
            .emoji_suggest_dismissed
            .as_deref()
            .is_some_and(|dismissed| dismissed != text)
        {
            self.emoji_suggest_dismissed = None;
        }
        self.emoji_suggest_selected = self
            .emoji_suggestions(cx)
            .and_then(|(query, _)| (!query.exact).then_some(0));
        self.refresh_emoji_keywords();
    }

    /// Hides the suggestions until the text changes. Returns whether they were shown.
    pub(crate) fn dismiss_emoji_suggestions(&mut self, cx: &mut Context<Self>) -> bool {
        if self.emoji_suggestions(cx).is_none() {
            return false;
        }
        self.emoji_suggest_dismissed = Some(self.composer.read(cx).value().to_string());
        self.emoji_suggest_selected = None;
        cx.notify();
        true
    }

    /// Replaces the query with the chosen suggestion (`replaceCurrent`); `None` picks
    /// the highlighted one. Returns whether a suggestion was inserted.
    pub(crate) fn choose_emoji_suggestion(
        &mut self,
        choice: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(choice) = choice.or(self.emoji_suggest_selected) else {
            return false;
        };
        let Some((query, results)) = self.emoji_suggestions(cx) else {
            return false;
        };
        let Some(&chosen) = results.get(choice) else {
            return false;
        };
        let text = emoji::text(chosen).to_owned();
        self.composer.update(cx, |input, cx| {
            input.set_selected_range(query.range.clone(), cx);
            input.replace(text.clone(), window, cx);
        });
        self.emoji_panel.increment_recent(&text);
        self.persist_ui_preferences();
        self.emoji_suggest_selected = None;
        self.maybe_send_typing(cx);
        cx.notify();
        true
    }

    fn maybe_send_typing(&mut self, cx: &Context<Self>) {
        if self.authorization != Authorization::Ready || self.editing.is_some() || self.send_pending
        {
            return;
        }
        let Some(chat) = self.chats.selected() else {
            return;
        };
        if self
            .chats
            .row(chat)
            .is_some_and(|r| r.is_self || r.broadcast)
        {
            return;
        }
        if self.composer.read(cx).value().trim().is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        if self.last_typing_sent.is_some_and(|(last_chat, at)| {
            last_chat == chat && now.duration_since(at) < Duration::from_millis(4500)
        }) {
            return;
        }
        self.last_typing_sent = Some((chat, now));
        self.send(Request::SendTyping(chat));
    }

    fn schedule_typing_cleanup(&mut self, cx: &mut Context<Self>) {
        self.typing_cleanup_task = Some(cx.spawn(async move |entity, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = entity.update(cx, |app, cx| {
                if app.chats.prune_expired_typing(unix_time()) {
                    cx.notify();
                }
            });
        }));
    }

    pub(crate) fn attach_dropped_files(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready || self.send_pending || self.editing.is_some()
        {
            return;
        }
        let Some(chat) = self.chats.selected() else {
            return;
        };
        let Some(path) = paths.paths().iter().find(|p| p.is_file()).cloned() else {
            return;
        };
        let as_photo = photo_upload::is_supported(&path).then_some(true);
        self.attachments
            .insert(chat, OutgoingAttachment { path, as_photo });
        self.error = None;
        cx.notify();
    }

    pub(crate) fn step_chat(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready {
            return;
        }
        let ids = self.dialog_ids();
        if ids.is_empty() {
            return;
        }
        let next_idx = match self
            .chats
            .selected()
            .and_then(|sel| ids.iter().position(|&id| id == sel))
        {
            Some(idx) => {
                let target = idx as isize + delta;
                target.clamp(0, ids.len().saturating_sub(1) as isize) as usize
            }
            None => 0,
        };
        if let Some(&id) = ids.get(next_idx)
            && self.chats.selected() != Some(id)
        {
            self.select_chat(id, window, cx);
            self.chat_list_scroll.scroll_to_reveal_item(next_idx);
        }
    }

    pub(crate) fn step_folder(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready {
            return;
        }
        let choices: Vec<_> = self.chats.rail_choices().map(|(l, _)| l).collect();
        if choices.len() <= 1 {
            return;
        }
        let current = choices
            .iter()
            .position(|&l| l == self.chats.list())
            .unwrap_or(0);
        let len = choices.len() as isize;
        let next = ((current as isize + delta).rem_euclid(len)) as usize;
        self.select_list(choices[next], cx);
    }

    pub(crate) fn enter_create_chat(
        &mut self,
        is_group: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.create_error = None;
        self.create_pending = false;
        self.create_members.clear();
        self.create_title_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.create_about_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if is_group && self.contacts.is_empty() && !self.contacts_loading {
            self.contacts_loading = true;
            self.send(Request::LoadContacts);
        }
        self.create_title_input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    pub(crate) fn submit_create_group(&mut self, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready || self.create_pending {
            return;
        }
        let title = self.create_title_input.read(cx).value().trim().to_owned();
        if title.is_empty() {
            self.create_error = Some("Enter a group name.".into());
            cx.notify();
            return;
        }
        let members: Vec<i64> = self.create_members.iter().copied().collect();
        self.create_pending = true;
        self.create_error = None;
        self.send(Request::CreateGroup { title, members });
        cx.notify();
    }

    pub(crate) fn submit_create_channel(&mut self, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready || self.create_pending {
            return;
        }
        let title = self.create_title_input.read(cx).value().trim().to_owned();
        if title.is_empty() {
            self.create_error = Some("Enter a channel name.".into());
            cx.notify();
            return;
        }
        let about = self.create_about_input.read(cx).value().trim().to_owned();
        self.create_pending = true;
        self.create_error = None;
        self.send(Request::CreateChannel { title, about });
        cx.notify();
    }

    pub(crate) fn request_logout(&mut self, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready || self.logout_pending {
            return;
        }
        self.logout_pending = true;
        self.send(Request::LogOut);
        cx.notify();
    }

    pub(crate) fn retract_vote(
        &mut self,
        target: MessageKey,
        poll_id: i64,
        cx: &mut Context<Self>,
    ) {
        if self.authorization != Authorization::Ready
            || self.chats.selected() != Some(target.chat)
            || !self.selected_messages.is_empty()
            || !self
                .chats
                .message_at(target)
                .and_then(|m| m.poll.as_deref())
                .is_some_and(|poll| poll.id == poll_id && poll.can_retract())
            || !self.pending_votes.insert(poll_id)
        {
            return;
        }
        self.send(Request::VotePoll {
            poll_id,
            chat: target.chat,
            message_id: target.id,
            options: vec![],
        });
        cx.notify();
    }

    pub(crate) fn vote_poll(
        &mut self,
        target: MessageKey,
        option: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        let Some(poll) = self
            .chats
            .message_at(target)
            .and_then(|m| m.poll.as_deref())
        else {
            return;
        };
        if self.authorization != Authorization::Ready
            || poll.closed
            || poll.has_voted()
            || self.pending_votes.contains(&poll.id)
            || !self.selected_messages.is_empty()
        {
            return;
        }
        let options = if let Some(bytes) = option {
            if !poll.options.iter().any(|o| o.bytes == bytes) {
                return;
            }
            if poll.multiple {
                let set = self.poll_choices.entry(poll.id).or_default();
                if !set.remove(&bytes) {
                    set.insert(bytes);
                }
                cx.notify();
                return;
            }
            vec![bytes]
        } else if poll.multiple {
            let Some(chosen) = self.poll_choices.get(&poll.id) else {
                return;
            };
            poll.options
                .iter()
                .filter(|o| chosen.contains(&o.bytes))
                .map(|o| o.bytes.clone())
                .collect()
        } else {
            return;
        };
        if options.is_empty() {
            return;
        }
        self.pending_votes.insert(poll.id);
        self.send(Request::VotePoll {
            poll_id: poll.id,
            chat: target.chat,
            message_id: target.id,
            options,
        });
        cx.notify();
    }

    pub(crate) fn enter_contacts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.contacts_error = None;
        self.contacts_search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        if !self.contacts_loading {
            self.contacts_loading = true;
            self.send(Request::LoadContacts);
        }
    }

    pub(crate) fn toggle_spoiler(&mut self, target: MessageKey, cx: &mut Context<Self>) {
        if !self.revealed_spoilers.insert(target) {
            self.revealed_spoilers.remove(&target);
        }
        cx.notify();
    }

    pub(crate) fn send_reaction(
        &mut self,
        target: MessageKey,
        reaction: Option<crate::session::ReactionId>,
        cx: &mut Context<Self>,
    ) {
        // Paid reactions go through Telegram's Stars box, which Phoenixgram does not send.
        if reaction == Some(crate::session::ReactionId::Paid) {
            return;
        }
        if let Some(current) = self.chats.message(target.id) {
            let mut next = current.reactions.clone();
            if let Some(ref clicked) = reaction {
                let already_chosen = next.iter().any(|r| r.id == *clicked && r.chosen);
                for other in &mut next {
                    if other.chosen {
                        other.chosen = false;
                        other.count = other.count.saturating_sub(1);
                    }
                }
                if !already_chosen {
                    if let Some(item) = next.iter_mut().find(|r| r.id == *clicked) {
                        item.chosen = true;
                        item.count = item.count.saturating_add(1);
                    } else {
                        next.push(crate::session::MessageReaction {
                            id: clicked.clone(),
                            count: 1,
                            chosen: true,
                        });
                    }
                }
                next.retain(|r| r.count > 0);
            } else {
                for other in &mut next {
                    if other.chosen {
                        other.chosen = false;
                        other.count = other.count.saturating_sub(1);
                    }
                }
                next.retain(|r| r.count > 0);
            }
            let send_reaction = next
                .iter()
                .find(|r| r.chosen && r.id != crate::session::ReactionId::Paid)
                .map(|r| r.id.clone());
            self.chats.apply(Event::MessageReactionsUpdated {
                chat: target.chat,
                message_id: target.id,
                reactions: next,
            });
            self.send(Request::SendReaction {
                chat: target.chat,
                message_id: target.id,
                reaction: send_reaction,
            });
            cx.notify();
        }
    }

    fn copy_message_link(
        &mut self,
        target: MessageKey,
        private: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fallback) = self.chats.message_link(target, private) else {
            return;
        };
        self.photos.cancel_copy();
        self.pending_private_copy = None;
        let link = if private {
            fallback
        } else {
            self.send(Request::ExportMessageLink(target));
            self.message_links
                .get(&target.id)
                .cloned()
                .unwrap_or(fallback)
        };
        cx.write_to_clipboard(ClipboardItem::new_string(link));
        window.push_notification(Notification::info("Link copied to clipboard."), cx);
    }

    fn save_message(&mut self, target: MessageKey, cx: &mut Context<Self>) {
        self.save_messages(vec![target], cx);
    }

    fn save_messages(&mut self, mut targets: Vec<MessageKey>, cx: &mut Context<Self>) -> bool {
        if self.pending_save_message.is_some()
            || !targets
                .iter()
                .all(|&target| self.chats.can_save_message(target))
        {
            return false;
        }
        targets.sort_unstable_by_key(|target| target.id);
        let prior =
            self.saved_forward_retry.take().filter(|batch| {
                batch.ids.len() == targets.len()
                    && batch.ids.iter().zip(&targets).all(|(&id, target)| {
                        target.chat == batch.chat && target.id == i64::from(id)
                    })
            });
        let Some(batch) = prior.or_else(|| self.prepare_forward_batch(targets, cx)) else {
            return false;
        };
        self.pending_save_message = Some(batch.first());
        self.saved_forward_retry = Some(batch.clone());
        self.error = None;
        self.send(Request::Forward {
            batch,
            destination: ForwardDestination::Saved,
            options: ForwardOptions::Preserve,
        });
        cx.notify();
        true
    }

    fn delete_message(&mut self, target: MessageKey, scope: DeleteScope, cx: &mut Context<Self>) {
        if self.pending_delete.is_some()
            || self.send_pending
            || !self
                .chats
                .message_at(target)
                .is_some_and(session::Message::can_delete)
        {
            return;
        }
        if scope == DeleteScope::Everyone
            && !session::is_channel_chat(target.chat)
            && self.chats.revoke_peer(target, unix_time()).is_none()
        {
            self.error = Some("This message can only be deleted for you.".into());
            cx.notify();
            return;
        }
        self.pending_delete = Some(target);
        self.error = None;
        self.send(Request::MessageAction(target, MessageAction::Delete(scope)));
        cx.notify();
    }

    fn send_message(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.chats.selected() else {
            return;
        };
        let message = self.composer.read(cx).value();
        let attachment = self.attachments.get(&id);
        if self.send_pending || self.file_picker_open {
            return;
        }
        let request = if let Some(editing) = &self.editing {
            if message.trim().is_empty() {
                return;
            }
            Request::MessageAction(editing.target, MessageAction::Edit(message.to_string()))
        } else {
            if attachment.is_none() && message.trim().is_empty() {
                if self.send_forward(id) {
                    self.error = None;
                    cx.notify();
                }
                return;
            }
            self.forward_after_comment = self.forwards.contains_key(&id);
            Request::Send {
                origin: session::SendOrigin::Composer,
                chat: id,
                text: message.to_string(),
                attachment: attachment.cloned(),
                reply_to: self.replies.get(&id).map(|target| target.id),
            }
        };
        self.send(request);
        self.send_pending = true;
        self.error = None;
        cx.notify();
    }

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let event = match event {
            Event::Auth(stage, link) => {
                let previous = self.authorization;
                self.authorization = stage;
                self.auth_pending = false;
                self.error = None;
                self.qr = link.and_then(|link| QrCode::new(link).ok()).map(Rc::new);
                if previous != stage {
                    self.update_auth_field(window, cx);
                }
                if stage == Authorization::Ready && previous != stage {
                    self.load_chat_list(cx);
                    self.refresh_emoji_keywords();
                    self.request_custom_emoji();
                    self.start_fake_notifications(window, cx);
                }
                return true;
            }
            Event::AuthError(error) => {
                self.auth_pending = false;
                self.qr = None;
                self.error = Some(error);
                return true;
            }
            Event::Disconnected(error) => {
                self.authorization = Authorization::Closed;
                self.auth_pending = false;
                self.send_pending = false;
                self.pending_delete = None;
                self.pending_private_copy = None;
                self.pending_save_message = None;
                self.saved_forward_retry = None;
                self.forward_picker.reset();
                self.forwards.clear();
                self.pending_forward = None;
                self.forward_after_comment = false;
                self.active_download = None;
                self.pending_dialog_actions.clear();
                self.notification_settings.disconnect();
                self.folder_settings.disconnect();
                self.device_settings = Default::default();
                self.profile.reset();
                self.info_panel = InfoPanelState::default();
                self.bots = Default::default();
                self.pending_votes.clear();
                self.poll_choices.clear();
                self.pending_tasks.clear();
                self.revealed_spoilers.clear();
                self.avatars = Default::default();
                self.media_thumbs = Default::default();
                self.contacts.clear();
                self.contacts_loading = false;
                self.contacts_error = None;
                self.create_members.clear();
                self.create_pending = false;
                self.create_error = None;
                self.logout_pending = false;
                self.settings_page = None;
                self.settings_state = OverlayVisibility::Hidden;
                self.main_menu_state = OverlayVisibility::Hidden;
                self.saved_messages = None;
                self.navigation_generation = self.navigation_generation.wrapping_add(1);
                self.recent_mute_periods.clear();
                self.clear_message_search();
                self.pending_message_pin = None;
                self.pending_unpin_chat = None;
                self.private_pin_permissions.clear();
                self.error = Some(error);
                return true;
            }
            Event::Notice(error) => {
                self.error = Some(error);
                return true;
            }
            Event::Search(PeerSearchScope::Sidebar, generation, result) => {
                return self.chat_search.apply(generation, result);
            }
            Event::Search(PeerSearchScope::Forward, generation, result) => {
                let accepted = self.forward_picker.apply(generation, result);
                if accepted {
                    window.refresh();
                }
                return accepted;
            }
            Event::SearchMessages(generation, before, result) => {
                return self.apply_message_matches(generation, before, result, cx);
            }
            Event::FolderDefinitions(definitions) => {
                self.folder_settings.update_definitions(definitions);
                return true;
            }
            Event::Devices(result) => {
                self.devices_loaded(result, window, cx);
                return true;
            }
            Event::DeviceChanged(change, result) => {
                self.finish_device_change(change, result, window, cx);
                return true;
            }
            Event::DevicesInvalidated => return self.devices_changed(),
            Event::SavedMessages(generation, result) => {
                if self.authorization != Authorization::Ready {
                    return false;
                }
                if let Ok(chat) = result.as_ref() {
                    self.saved_messages = Some(*chat);
                }
                if generation != self.navigation_generation {
                    return false;
                }
                match result {
                    Ok(chat) => self.select_chat(chat, window, cx),
                    Err(error) => {
                        window.push_notification(
                            Notification::error(format!("Could not open Saved Messages. {error}")),
                            cx,
                        );
                    }
                }
                return true;
            }
            Event::FolderSuggestions(suggestions) => {
                self.folder_settings.update_suggestions(suggestions);
                return true;
            }
            Event::FolderEdited(result) => {
                if result.is_ok()
                    && self.settings_page == Some(SettingsPage::Folders)
                    && self.settings_focus.contains_focused(window, cx)
                {
                    self.settings_focus.focus(window, cx);
                }
                self.folder_settings.finish(result);
                return true;
            }
            Event::NotificationDefaults(category, result) => {
                self.notification_settings.apply_defaults(category, result);
                return true;
            }
            Event::NotificationDefaultChanged(category, result) => {
                self.notification_settings.finish_edit(category, result);
                return true;
            }
            Event::NotificationExceptions(category, loaded) => {
                self.notification_settings
                    .finish_exceptions(category, loaded);
                return true;
            }
            Event::SearchGlobalMessages(generation, cursor, result) => {
                let previous = self.global_search.results.len();
                if !self.global_search.apply(generation, cursor, result) {
                    return false;
                }
                self.sync_dialog_list(false, self.dialog_footer());
                self.remeasure_global_search_rows();
                if previous == self.global_search.results.len()
                    && self.global_search.state == PageState::Available
                {
                    self.load_global_matches(cx);
                }
                return true;
            }
            Event::SearchMembers(generation, offset, result) => {
                let accepted = self.member_search.apply(generation, offset, result);
                if accepted {
                    window.refresh();
                }
                return accepted;
            }
            Event::HistoryDate(generation, result) => {
                return self.apply_history_date(generation, result, cx);
            }
            Event::PinnedMessages(generation, before, result) => {
                let previous = self.pinned_messages.items().len();
                if !self.pinned_messages.apply(generation, before, result) {
                    return false;
                }
                let count = self.pinned_messages.items().len();
                if before == 0 || count < previous {
                    self.pinned_scroll.reset(count + 1);
                } else {
                    self.pinned_scroll
                        .splice(previous..previous + 1, count - previous + 1);
                }
                if count == 0 && self.pinned_messages.state() == PageState::Available {
                    self.load_pinned_messages(cx);
                }
                return true;
            }
            Event::PrivateMessagePinPermission(chat, allowed) => {
                self.private_pin_permissions.insert(chat, allowed);
                return self.chats.selected() == Some(chat);
            }
            Event::MessagePinsChanged { chat, ids, pinned } => {
                if self.chats.selected() != Some(chat) {
                    return false;
                }
                self.chats.update_message_pins(chat, &ids, pinned);
                for id in &ids {
                    if let Ok(index) = self.history_ids.binary_search(id) {
                        self.history_scroll.remeasure_items(index + 1..index + 2);
                    }
                }
                if pinned {
                    self.pinned_messages.restore(&ids);
                } else if self.pinned_messages.remove(&ids) {
                    self.pinned_scroll
                        .reset(self.pinned_messages.items().len() + 1);
                }
                self.refresh_pinned_messages(cx);
                return true;
            }
            Event::MessagePinCompleted(target, result) => {
                if self.pending_message_pin != Some(target) {
                    return false;
                }
                self.pending_message_pin = None;
                if let Err(error) = result {
                    window.push_notification(
                        Notification::error(format!("Could not change the pin. {error}")),
                        cx,
                    );
                }
                return true;
            }
            Event::UnpinAllCompleted(chat, result) => {
                if self.pending_unpin_chat != Some(chat) {
                    return false;
                }
                self.pending_unpin_chat = None;
                if result.is_ok() {
                    self.chats.clear_message_pins(chat);
                }
                if self.chats.selected() == Some(chat) {
                    if result.is_ok() {
                        self.pinned_messages.clear();
                        self.pinned_scroll.reset(1);
                        self.history_scroll
                            .remeasure_items(1..self.history_ids.len() + 1);
                    }
                    self.refresh_pinned_messages(cx);
                }
                if let Err(error) = result {
                    window.push_notification(
                        Notification::error(format!("Could not unpin all messages. {error}")),
                        cx,
                    );
                }
                return true;
            }
            Event::DialogActionCompleted(chat, action, result) => {
                if !self.pending_dialog_actions.remove(&chat) {
                    return false;
                }
                if self.finish_clearing_notification_exception(chat, action, result.is_err(), cx) {
                    return true;
                }
                if let Err(error) = result {
                    window.push_notification(
                        Notification::error(format!("{} failed. {error}", action.label())),
                        cx,
                    );
                } else {
                    if let DialogAction::Mute(session::MuteDuration::For(seconds)) = action
                        && self.recent_mute_periods.last() != Some(&seconds)
                    {
                        self.recent_mute_periods.retain(|&period| period != seconds);
                        if self.recent_mute_periods.len() == 2 {
                            self.recent_mute_periods.remove(0);
                        }
                        self.recent_mute_periods.push(seconds);
                    }
                    let notice = match action {
                        DialogAction::Archive(true) => Some("The chat has been archived."),
                        DialogAction::Archive(false) => Some("Chat restored from your archive."),
                        _ => None,
                    };
                    if let Some(notice) = notice {
                        window.push_notification(Notification::info(notice), cx);
                    }
                }
                return true;
            }
            Event::DownloadProgress(target, received) => {
                if let Some(download) = self
                    .active_download
                    .as_mut()
                    .filter(|download| download.target == target)
                {
                    download.received = received;
                    return true;
                }
                return false;
            }
            Event::DownloadFinished(target, result) => {
                if self
                    .active_download
                    .as_ref()
                    .is_none_or(|download| download.target != target)
                {
                    return false;
                }
                let download = self
                    .active_download
                    .take()
                    .expect("active download matched");
                match result {
                    DownloadResult::Saved(path) => {
                        if download.open_when_done {
                            let in_viewer = self
                                .video_view
                                .as_ref()
                                .is_some_and(|view| view.target == target);
                            if in_viewer || !self.plays_in_viewer(target) {
                                self.open_downloaded(target, &path, in_viewer, cx);
                            }
                        }
                        self.saved_documents.insert(target, (download.media, path));
                        if !download.open_when_done
                            && matches!(download.media, DownloadMedia::Document(_))
                        {
                            window.push_notification(Notification::info("File saved."), cx);
                        }
                    }
                    DownloadResult::Cancelled => {}
                    DownloadResult::Failed(error) => {
                        window.push_notification(
                            Notification::error(format!("Could not save file. {error}")),
                            cx,
                        );
                    }
                }
                return true;
            }
            Event::PhotoLoaded(request, result) => {
                self.photo_loaded(request, result, window, cx);
                return false;
            }
            Event::AvatarLoaded(key, result) => {
                self.avatar_loaded(key, result, window, cx);
                return false;
            }
            Event::MediaThumbLoaded(doc_id, result) => {
                self.media_thumb_loaded(doc_id, result, window, cx);
                return false;
            }
            Event::MediaFileLoaded(thumb, result) => {
                if let Some(kind) = media_player::kind(&thumb)
                    && let Some(path) = self.media_files.store(thumb.doc_id, kind, result.ok())
                    && thumb.is_custom_emoji
                {
                    custom_emoji::file_ready(thumb.doc_id, path);
                }
                return true;
            }
            Event::CustomEmojiLoaded(ids, result) => {
                for thumb in custom_emoji::resolve(&ids, result) {
                    self.request_custom_emoji_file(thumb);
                }
                self.request_custom_emoji();
                return true;
            }
            Event::RecentStickersLoaded(stickers) => {
                self.media_thumbs.recent_stickers = stickers;
                return true;
            }
            Event::SavedGifsLoaded(gifs) => {
                self.media_thumbs.saved_gifs = gifs;
                return true;
            }
            Event::EmojiKeywordsLoaded { lang, result } => {
                return match result {
                    Ok(difference) => self.emoji_keywords.apply(
                        lang,
                        difference.from_version,
                        difference.version,
                        difference.keywords,
                    ),
                    Err(()) => {
                        self.emoji_keywords.request_failed(&lang);
                        false
                    }
                };
            }
            Event::ContactsLoaded(result) => {
                self.contacts_loading = false;
                match result {
                    Ok(contacts) => {
                        for contact in &contacts {
                            self.chats.record_peer_avatar(contact.id, contact.photo_id);
                        }
                        self.contacts = contacts;
                        self.contacts_error = None;
                    }
                    Err(error) => {
                        self.contacts_error = Some(error);
                    }
                }
                return true;
            }
            Event::ChatCreated(result) => {
                self.create_pending = false;
                match result {
                    Ok(chat_id) => {
                        self.create_error = None;
                        self.close_settings(window, cx);
                        self.select_chat(chat_id, window, cx);
                        window.push_notification(Notification::info("Chat created."), cx);
                    }
                    Err(error) => {
                        self.create_error = Some(error);
                    }
                }
                return true;
            }
            Event::LoggedOut(result) => {
                self.logout_pending = false;
                match result {
                    Ok(()) => {
                        self.authorization = Authorization::Closed;
                        custom_emoji::clear();
                        self.error = Some(
                            "Signed out. Restart Phoenixgram to sign in with another account."
                                .into(),
                        );
                    }
                    Err(error) => {
                        window.push_notification(
                            Notification::error(format!("Could not log out. {error}")),
                            cx,
                        );
                    }
                }
                return true;
            }
            Event::ProfileLoaded(result) => {
                let changed = self.on_profile_loaded(result, window, cx);
                self.prefetch_visible_avatars(cx);
                return changed;
            }
            Event::ProfileSaved(result) => {
                let changed = self.on_profile_saved(result, window, cx);
                self.prefetch_visible_avatars(cx);
                return changed;
            }
            Event::UsernameChecked {
                username,
                available,
            } => {
                return self.on_username_checked(username, available);
            }
            Event::PeerInfoLoaded(chat, result) => {
                self.info_panel.loading.remove(&chat);
                if self.info_panel.peer == Some(chat) {
                    match &result {
                        Ok(_) => {
                            self.info_panel.state = PageState::Available;
                            self.info_panel.error = None;
                        }
                        Err(error) => {
                            if self.chats.peer_info(chat).is_none() {
                                self.info_panel.state = PageState::Failed;
                            }
                            self.info_panel.error = Some(error.clone());
                        }
                    }
                }
                if result.is_ok() {
                    self.chats.apply(Event::PeerInfoLoaded(chat, result));
                }
                return true;
            }
            Event::PeerTyping { .. } => {
                self.chats.apply(event);
                self.schedule_typing_cleanup(cx);
                return true;
            }
            Event::UserBlocked(user, result) => {
                if self.info_panel.pending_block == Some(user) {
                    self.info_panel.pending_block = None;
                }
                match result {
                    Ok(blocked) => {
                        self.chats.apply(Event::UserBlocked(user, Ok(blocked)));
                        let text = if blocked {
                            "User blocked."
                        } else {
                            "User unblocked."
                        };
                        window.push_notification(Notification::info(text), cx);
                    }
                    Err(error) => {
                        window.push_notification(
                            Notification::error(format!("Could not update block status. {error}")),
                            cx,
                        );
                    }
                }
                return true;
            }
            Event::HistoryRead(target, success) => {
                if self.pending_history_reads.get(&target.chat) == Some(&target.id) {
                    self.pending_history_reads.remove(&target.chat);
                    if !success && self.chats.selected() == Some(target.chat) {
                        self.failed_history_read = Some(target);
                    }
                    return true;
                }
                return false;
            }
            Event::PhotoIndex(target, position) => {
                return self.photo_index_loaded(target, position);
            }
            Event::PrivateCopyChecked(target, result) => {
                if self.pending_private_copy != Some(target) {
                    return false;
                }
                self.pending_private_copy = None;
                match result {
                    Ok(()) => {
                        if let Some(text) = self.chats.copy_text(target) {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                        }
                    }
                    Err(error) => {
                        self.error = Some(format!("Could not copy text. {error}"));
                        return true;
                    }
                }
                return false;
            }
            Event::MessageLink(target, link) => {
                if self.chats.link_label(target).is_some() {
                    self.message_links.insert(target.id, link);
                }
                return false;
            }
            Event::Forwarded(target, ForwardDestination::Saved, result) => {
                if self.pending_save_message != Some(target) {
                    return false;
                }
                self.pending_save_message = None;
                match result {
                    Ok(_) => {
                        let count = self
                            .saved_forward_retry
                            .take()
                            .map_or(1, |batch| batch.ids.len());
                        let text = if count == 1 {
                            "Message forwarded to Saved Messages.".into()
                        } else {
                            format!("{count} messages forwarded to Saved Messages.")
                        };
                        window.push_notification(Notification::info(text), cx);
                    }
                    Err(error) => self.error = Some(format!("Could not forward message. {error}")),
                }
                return true;
            }
            Event::Forwarded(target, ForwardDestination::Chat(chat), result) => {
                if self.pending_forward != Some((chat, target)) {
                    return false;
                }
                self.pending_forward = None;
                self.send_pending = false;
                match result {
                    Ok(has_message) => {
                        self.forwards.remove(&chat);
                        if !has_message
                            || self.chats.historical_view()
                            || self.chats.history_target().is_some()
                        {
                            self.open_history(chat, false, cx);
                        } else {
                            self.history_scroll.set_follow_mode(FollowMode::Tail);
                        }
                    }
                    Err(error) => self.error = Some(format!("Could not forward message. {error}")),
                }
                return true;
            }
            Event::EditCompleted(target, result) => {
                if self
                    .editing
                    .as_ref()
                    .is_none_or(|editing| editing.target != target)
                {
                    return false;
                }
                self.send_pending = false;
                match result {
                    Ok(()) => self.restore_draft(window, cx),
                    Err(error) => self.error = Some(format!("Could not edit message. {error}")),
                }
                return true;
            }
            Event::DeleteCompleted(target, result) => {
                if self.pending_delete != Some(target) {
                    return false;
                }
                self.pending_delete = None;
                if self.chats.selected() == Some(target.chat)
                    && let Err(error) = result
                {
                    self.error = Some(format!("Could not delete message. {error}"));
                }
                return true;
            }
            Event::VoteFinished(id, ok) => {
                if self.pending_votes.remove(&id) {
                    if ok {
                        self.poll_choices.remove(&id);
                    } else {
                        window.push_notification(
                            Notification::error("Could not submit your vote. Try again."),
                            cx,
                        );
                    }
                }
                return true;
            }
            Event::PollUpdated(update) => {
                let id = update.id;
                let changed = self.chats.apply(Event::PollUpdated(update));
                for (i, key) in self.history_ids.iter().enumerate() {
                    if let Some(poll) = self
                        .chats
                        .message(*key)
                        .and_then(|m| m.poll.as_deref())
                        .filter(|p| p.id == id)
                    {
                        if poll.closed || poll.has_voted() {
                            self.poll_choices.remove(&id);
                        }
                        self.history_scroll.remeasure_items(i + 1..i + 2);
                    }
                }
                return changed;
            }
            Event::MentionResolved(generation, result) => {
                if generation != self.navigation_generation
                    || self.authorization != Authorization::Ready
                {
                    return false;
                }
                match result {
                    Ok(peer) => self.open_mention(peer, window, cx),
                    Err(error) => {
                        window.push_notification(Notification::error(error), cx);
                    }
                }
                return true;
            }
            Event::TaskResult(target, task, done) => {
                if self.pending_tasks.remove(&(target, task))
                    && self.chats.message_at(target).is_some()
                {
                    if let Some(done) = done {
                        self.chats.apply_task(target, task, done);
                    } else {
                        window.push_notification(
                            Notification::info("Could not update the checklist."),
                            cx,
                        );
                    }
                }
                return true;
            }
            Event::BotCallback(key, answer) => {
                self.finish_callback(key, answer, window, cx);
                return true;
            }
            Event::Sent {
                chat,
                result,
                origin,
            } => {
                if origin != session::SendOrigin::Composer {
                    if origin == session::SendOrigin::Bot {
                        self.finish_bot_send(chat, result.is_ok(), cx);
                    }
                    if let Err(error) = result {
                        self.error = Some(error);
                    }
                    return true;
                }
                self.send_pending = false;
                let forward = std::mem::take(&mut self.forward_after_comment);
                match result {
                    Ok(()) => {
                        self.attachments.remove(&chat);
                        self.replies.remove(&chat);
                        self.composer
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        if self.chats.historical_view() || self.chats.history_target().is_some() {
                            self.open_history(chat, false, cx);
                        } else {
                            self.history_scroll.set_follow_mode(FollowMode::Tail);
                        }
                        if forward && !self.send_forward(chat) {
                            self.error = Some("The original message is unavailable.".into());
                        }
                    }
                    Err(error) => self.error = Some(error),
                }
                return true;
            }
            event => event,
        };

        let loading_position = self.chats.loading_position();
        let was_loading = loading_position.is_some();
        let was_historical = self.chats.historical_view();
        let viewing_history_end = matches!(loading_position, Some(HistoryPosition::After(_)))
            && matches!(event, Event::History(..))
            && self
                .history_scroll
                .bounds_for_item(self.history_ids.len() + 1)
                .is_some_and(|footer| {
                    footer.bottom() <= self.history_scroll.viewport_bounds().bottom()
                });
        let history_target = self.chats.history_target();
        let previous_divider = self.chats.unread_divider();
        let was_complete = self.chats.history_complete();
        let previous_list = self.chats.list();
        let edited = match &event {
            Event::Edit(message) => Some(message.id),
            _ => None,
        };
        if let Event::Edit(message) = &event {
            self.pending_tasks
                .retain(|(target, _)| *target != message.key());
        }
        let history_changed =
            matches!(event, Event::New(_) | Event::Edit(_) | Event::Delete { .. });
        if let Event::New(message) = &event
            && self.chats.selected() == Some(message.chat)
        {
            self.fresh_messages.mark(message.key());
        }
        if let Event::New(message) = &event {
            self.notify_incoming(message, window, cx);
        }
        let page_failed = matches!(&event, Event::History(_, Err(())));
        if let Event::Delete { chat, ids } = &event {
            self.start_vanishing(*chat, ids, window, cx);
            let previous_global_count = self.global_search.results.len();
            self.global_search.remove_deleted(*chat, ids);
            if previous_global_count != self.global_search.results.len() {
                let start = self.dialog_ids().len() + 2;
                self.chat_list_scroll.splice(
                    start..self.chat_list_scroll.item_count(),
                    self.global_search.results.len() + 1,
                );
            }
            self.forwards.retain(|_, draft| {
                let source = draft.batch.chat;
                !(chat.map_or(!session::is_channel_chat(source), |chat| chat == source)
                    && draft
                        .batch
                        .ids
                        .iter()
                        .any(|&id| ids.contains(&i64::from(id))))
            });
            if self.chats.selected().is_some_and(|selected| {
                chat.map_or(!session::is_channel_chat(selected), |chat| chat == selected)
            }) && self.pinned_messages.delete(ids)
            {
                self.pinned_scroll
                    .reset(self.pinned_messages.items().len() + 1);
                self.refresh_pinned_messages(cx);
            }
            let previous_count = self.message_search.results().len();
            self.message_search.remove_deleted(*chat, ids);
            if previous_count != self.message_search.results().len() {
                self.message_search_scroll
                    .reset(self.message_search.results().len() + 1);
            }
            self.replies.retain(|pane, target| {
                !(chat.map_or_else(|| !session::is_channel_chat(*pane), |chat| chat == *pane)
                    && ids.contains(&target.id))
            });
        }
        let is_dialog_update = matches!(
            &event,
            Event::Dialog { .. } | Event::Folders(..) | Event::List(..)
        );
        let archive_before = is_dialog_update.then(|| self.archive_row_visible());
        let keyboard_update = match &event {
            Event::New(m) => {
                !m.outgoing && m.keyboard.is_some() && self.chats.selected() == Some(m.chat)
            }
            Event::Edit(m) => {
                self.chats.selected() == Some(m.chat)
                    && (m.keyboard.is_some()
                        || self
                            .chats
                            .message(m.id)
                            .is_some_and(|old| old.keyboard.is_some()))
            }
            Event::History(..) | Event::Delete { .. } => true,
            _ => false,
        };
        let changed = self.chats.apply(event);
        if keyboard_update && changed {
            self.refresh_bot_controls(cx);
        }
        if is_dialog_update {
            self.prefetch_visible_avatars(cx);
            // The archive row is drawn above the first dialog row.
            if (archive_before != Some(self.archive_row_visible())
                || (self.archive_row_visible() && changed))
                && self.chat_list_scroll.item_count() > 0
            {
                self.chat_list_scroll.remeasure_items(0..1);
            }
            if matches!(
                self.chats.list_state_for(ChatList::Main),
                PageState::Complete | PageState::Available
            ) && let Some(request) = self.chats.start_list_page_for(ChatList::Archive)
            {
                self.send(request);
            }
        }
        if !self.send_pending
            && self
                .editing
                .as_ref()
                .is_some_and(|editing| self.chats.message_at(editing.target).is_none())
        {
            self.restore_draft(window, cx);
        }
        let history_received = was_loading && !self.chats.is_loading();
        if previous_list != self.chats.list() {
            self.chat_list_slide = None;
            if !self.chats.list_started() {
                self.load_chat_list(cx);
            }
        }
        if changed && (history_received || history_changed) {
            self.sync_history_rows(edited);
        }
        if previous_divider != self.chats.unread_divider() {
            for (id, _) in previous_divider
                .into_iter()
                .chain(self.chats.unread_divider())
            {
                if let Ok(index) = self.history_ids.binary_search(&id) {
                    self.history_scroll.remeasure_items(index + 1..index + 2);
                }
            }
        }
        if was_complete != self.chats.history_complete() {
            let anchor = self.history_scroll.logical_scroll_top();
            self.history_scroll.splice(0..1, 1);
            if anchor.item_ix == 0 && !self.history_scroll.is_following_tail() {
                self.history_scroll.scroll_to(anchor);
            }
        }
        if was_historical != self.chats.historical_view() {
            let footer = self.history_ids.len() + 1;
            self.history_scroll.remeasure_items(footer..footer + 1);
        }
        if history_received {
            if let Some(target) = history_target {
                self.message_search_jump = None;
                if page_failed {
                    self.error = Some("Could not load the message.".into());
                } else if self.chats.message_at(target).is_some() {
                    self.first_history_page = false;
                    self.history_page_failed = false;
                    self.newer_history_failed = false;
                    self.history_scroll.set_follow_mode(FollowMode::Normal);
                    if let Ok(index) = self.history_ids.binary_search(&target.id) {
                        self.history_scroll.scroll_to(ListOffset {
                            item_ix: index + 1,
                            offset_in_item: px(0.),
                        });
                        self.highlight_history_message(target, cx);
                    }
                } else {
                    self.error = Some("Message doesn't exist.".into());
                }
                return changed;
            }
            if matches!(loading_position, Some(HistoryPosition::After(_))) {
                self.newer_history_failed = page_failed;
                if !self.chats.historical_view() {
                    let anchor = self.history_scroll.logical_scroll_top();
                    self.history_scroll.set_follow_mode(FollowMode::Tail);
                    if !viewing_history_end {
                        self.history_scroll.pause_following_tail();
                        self.history_scroll.scroll_to(anchor);
                    }
                }
                return changed;
            }
            self.history_page_failed = page_failed;
            if self.first_history_page && !page_failed {
                self.first_history_page = false;
                if let Some(HistoryPosition::Unread(cursor)) = loading_position {
                    let index = self
                        .chats
                        .unread_divider()
                        .and_then(|(id, _)| self.history_ids.binary_search(&id).ok())
                        .unwrap_or_else(|| self.history_ids.partition_point(|&id| id <= cursor));
                    if self.chats.historical_view() {
                        self.history_scroll.set_follow_mode(FollowMode::Normal);
                    } else {
                        self.history_scroll.set_follow_mode(FollowMode::Tail);
                        self.history_scroll.pause_following_tail();
                    }
                    self.history_scroll.scroll_to(ListOffset {
                        item_ix: (index + 1).min(self.history_ids.len().max(1)),
                        offset_in_item: px(0.),
                    });
                } else {
                    self.history_scroll.set_follow_mode(FollowMode::Tail);
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::suggested_download_name;

    #[test]
    fn filename_suggestions_cannot_set_a_directory_or_name_a_windows_device() {
        assert_eq!(
            suggested_download_name(r"..\..\report.pdf"),
            "_.._report.pdf"
        );
        assert_eq!(suggested_download_name("COM1.txt"), "_COM1.txt");
        assert_eq!(suggested_download_name("nul .log"), "_nul .log");
        assert_eq!(suggested_download_name(" .. "), "File");
        assert_eq!(
            suggested_download_name("Report 2026.pdf"),
            "Report 2026.pdf"
        );
    }
}

fn main() -> anyhow::Result<()> {
    gpui_kit::application()
        .with_assets(view::DesktopAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            theme::register_fonts(cx);
            let prefs = theme::load_ui_preferences();
            theme::apply_theme(prefs.theme, cx);
            theme::apply_interface_animations(prefs.interface_animations, cx);
            cx.bind_keys([
                KeyBinding::new(
                    "escape",
                    ClearMessageSelection,
                    Some("PhoenixgramMessageSelection"),
                ),
                KeyBinding::new("escape", BackFromSettings, Some("PhoenixgramSettings")),
                KeyBinding::new("escape", CloseMainMenu, Some("PhoenixgramMainMenu")),
                KeyBinding::new("escape", CloseInfoLayer, Some("PhoenixgramInfoLayer")),
                KeyBinding::new("escape", ClosePhotoViewer, Some("PhoenixgramPhotoViewer")),
                KeyBinding::new("escape", CloseVideoViewer, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("ctrl-=", ViewerZoomIn, Some("PhoenixgramPhotoViewer")),
                KeyBinding::new("ctrl-+", ViewerZoomIn, Some("PhoenixgramPhotoViewer")),
                KeyBinding::new("ctrl-]", ViewerZoomIn, Some("PhoenixgramPhotoViewer")),
                KeyBinding::new("ctrl--", ViewerZoomOut, Some("PhoenixgramPhotoViewer")),
                KeyBinding::new("ctrl-0", ViewerZoomReset, Some("PhoenixgramPhotoViewer")),
                KeyBinding::new("ctrl-=", ViewerZoomIn, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("ctrl-+", ViewerZoomIn, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("ctrl-]", ViewerZoomIn, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("ctrl--", ViewerZoomOut, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("ctrl-0", ViewerZoomReset, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("space", VideoTogglePlay, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("k", VideoTogglePlay, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("left", VideoSeekBackward, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("right", VideoSeekForward, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("j", VideoSeekBackwardLong, Some("PhoenixgramVideoViewer")),
                KeyBinding::new("l", VideoSeekForwardLong, Some("PhoenixgramVideoViewer")),
                KeyBinding::new(
                    "ctrl-enter",
                    VideoToggleFullscreen,
                    Some("PhoenixgramVideoViewer"),
                ),
                KeyBinding::new(
                    "alt-enter",
                    VideoToggleFullscreen,
                    Some("PhoenixgramVideoViewer"),
                ),
                KeyBinding::new(
                    "escape",
                    CloseProfileAvatarViewer,
                    Some("PhoenixgramProfileAvatarViewer"),
                ),
                KeyBinding::new("escape", CloseEmojiPicker, Some("PhoenixgramEmojiPicker")),
                KeyBinding::new("left", PreviousPhotoViewer, Some("PhoenixgramPhotoViewer")),
                KeyBinding::new("right", NextPhotoViewer, Some("PhoenixgramPhotoViewer")),
                KeyBinding::new(
                    "escape",
                    ClosePinnedMessages,
                    Some("PhoenixgramPinnedMessages"),
                ),
                KeyBinding::new("ctrl-f", OpenMessageSearch, Some("PhoenixgramChats")),
                KeyBinding::new("alt-up", PreviousChat, Some("PhoenixgramChats")),
                KeyBinding::new("alt-down", NextChat, Some("PhoenixgramChats")),
                KeyBinding::new("ctrl-tab", NextFolder, Some("PhoenixgramChats")),
                KeyBinding::new("ctrl-shift-tab", PreviousFolder, Some("PhoenixgramChats")),
                KeyBinding::new("ctrl-0", JumpSavedMessages, Some("PhoenixgramChats")),
                KeyBinding::new("ctrl-k", FocusSidebarSearch, Some("PhoenixgramChats")),
                KeyBinding::new("ctrl-,", OpenSettingsShortcut, Some("PhoenixgramChats")),
                KeyBinding::new(
                    "escape",
                    CloseMessageSearch,
                    Some("PhoenixgramMessageSearch"),
                ),
                KeyBinding::new("f3", NextMessageMatch, Some("PhoenixgramMessageSearch")),
                KeyBinding::new(
                    "shift-f3",
                    PreviousMessageMatch,
                    Some("PhoenixgramMessageSearch"),
                ),
                KeyBinding::new("up", EditLastMessage, Some("PhoenixgramComposer")),
                KeyBinding::new("ctrl-b", FormatBold, Some("PhoenixgramComposer")),
                KeyBinding::new("ctrl-i", FormatItalic, Some("PhoenixgramComposer")),
                KeyBinding::new("ctrl-shift-x", FormatStrike, Some("PhoenixgramComposer")),
                KeyBinding::new("ctrl-shift-m", FormatMono, Some("PhoenixgramComposer")),
                KeyBinding::new("ctrl-shift-p", FormatSpoiler, Some("PhoenixgramComposer")),
                KeyBinding::new(
                    "ctrl-up",
                    ReplyToPreviousMessage,
                    Some("PhoenixgramComposer"),
                ),
                KeyBinding::new("ctrl-down", ReplyToNextMessage, Some("PhoenixgramComposer")),
                KeyBinding::new("escape", CancelComposerAction, Some("PhoenixgramComposer")),
            ]);
            gpui_kit::open_window(
                WindowOptions {
                    window_min_size: Some(size(px(620.), px(480.))),
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(1000.), px(720.)),
                        cx,
                    ))),
                    ..TitleBar::window_options()
                },
                cx,
                |window, cx| cx.new(|cx| Phoenixgram::new(window, cx)),
            )
            .expect("Cannot open the Phoenixgram window");
            cx.activate(true);
        });
    Ok(())
}
