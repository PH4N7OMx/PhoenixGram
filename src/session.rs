use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Authorization {
    Connecting,
    Phone,
    Qr,
    Code,
    Password,
    Email,
    EmailCode,
    Ready,
    Unsupported,
    Closed,
}

pub(crate) enum AuthAction {
    Phone(String),
    Qr,
    Back,
    Code(String),
    Password(String),
    Email(String),
    EmailCode(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendOrigin {
    Composer,
    Notification,
    Bot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BotAction {
    Callback(Vec<u8>),
    Profile(i64),
    Copy(String),
    Url(String),
    Text,
    Unavailable,
}

#[derive(Clone, Copy)]
pub(crate) enum BotColor {
    Normal,
    Primary,
    Danger,
    Success,
}

#[derive(Clone)]
pub(crate) struct BotButton {
    pub label_width: std::sync::OnceLock<f32>,
    pub color: BotColor,
    pub icon: Option<i64>,
    pub label: String,
    pub action: BotAction,
}

#[derive(Clone)]
pub(crate) enum BotKeyboard {
    ForceReply,
    Inline(Vec<Vec<BotButton>>),
    Reply {
        rows: Vec<Vec<BotButton>>,
        single_use: bool,
    },
    Hide,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(crate) struct CallbackKey {
    pub target: MessageKey,
    pub row: usize,
    pub col: usize,
}

#[derive(Clone)]
pub(crate) struct BotAnswer {
    pub cache_seconds: i32,
    pub text: Option<String>,
    pub alert: bool,
    pub url: Option<String>,
}

#[derive(Clone, Default)]
pub(crate) struct BotProfile {
    pub description: String,
    pub commands: Vec<(String, String)>,
    pub privacy_url: Option<String>,
}

pub(crate) enum Request {
    ResolveMention(u64, String),
    ToggleTask(MessageKey, i32, bool),
    BotCallback(CallbackKey, Vec<u8>),
    LoadDevices,
    ChangeDevice(crate::devices::DeviceChange),
    EditFolder(Box<crate::folder_model::FolderMutation>),
    LoadFolderSuggestions,
    Auth(AuthAction),
    List(ChatList),
    OpenSavedMessages(u64),
    DialogAction(i64, DialogAction),
    LoadNotificationDefaults(NotificationCategory),
    ChangeNotificationDefault(NotificationCategory, NotificationEdit),
    LoadNotificationExceptions(NotificationCategory),
    Search {
        scope: PeerSearchScope,
        generation: u64,
        query: String,
    },
    SearchMessages {
        generation: u64,
        chat: i64,
        query: String,
        sender: Option<i64>,
        before: i32,
    },
    SearchGlobalMessages {
        generation: u64,
        query: String,
        cursor: Option<GlobalSearchCursor>,
    },
    SearchMembers {
        generation: u64,
        chat: i64,
        query: String,
        offset: i32,
    },
    ResolveHistoryDate {
        generation: u64,
        chat: i64,
        start: i32,
    },
    PinnedMessages {
        generation: u64,
        chat: i64,
        before: i32,
    },
    ChangeMessagePin(MessageKey, MessagePinChange),
    UnpinAllMessages(i64),
    History {
        request: u64,
        chat: i64,
        position: HistoryPosition,
    },
    Send {
        origin: SendOrigin,
        chat: i64,
        text: String,
        attachment: Option<OutgoingAttachment>,
        reply_to: Option<i64>,
    },
    MessageAction(MessageKey, MessageAction),
    CheckPrivateCopy(MessageKey),
    /// Position of a photo among the chat's photos, for the media viewer header.
    PhotoIndex(MessageKey),
    ExportMessageLink(MessageKey),
    Forward {
        batch: ForwardBatch,
        destination: ForwardDestination,
        options: ForwardOptions,
    },
    DownloadMedia {
        target: MessageKey,
        media: DownloadMedia,
        destination: PathBuf,
    },
    CancelDownload(MessageKey),
    LoadPhoto(PhotoRequest),
    LoadAvatar(AvatarKey),
    LoadMediaThumb(MediaThumb),
    /// The full document for inline animation playback.
    LoadMediaFile(MediaThumb),
    /// `messages.getCustomEmojiDocuments` for up to 100 document IDs.
    LoadCustomEmoji(Vec<i64>),
    LoadRecentStickers,
    LoadSavedGifs,
    /// `messages.getEmojiKeywords` (version 0) or `messages.getEmojiKeywordsDifference`.
    LoadEmojiKeywords {
        lang: String,
        from_version: i32,
    },
    SendDocumentMedia {
        chat: i64,
        doc: MediaThumb,
        reply_to: Option<i64>,
    },
    LoadProfile,
    SaveProfileName {
        first_name: String,
        last_name: String,
    },
    SaveProfileBio(String),
    CheckUsername(String),
    SaveUsername(String),
    UploadProfilePhoto(PathBuf),
    DeleteProfilePhoto,
    LoadPeerInfo(i64),
    SendReaction {
        chat: i64,
        message_id: i64,
        reaction: Option<ReactionId>,
    },
    SetUserBlocked {
        user: i64,
        blocked: bool,
    },
    SendTyping(i64),
    VotePoll {
        poll_id: i64,
        chat: i64,
        message_id: i64,
        options: Vec<Vec<u8>>,
    },
    LoadContacts,
    CreateGroup {
        title: String,
        members: Vec<i64>,
    },
    CreateChannel {
        title: String,
        about: String,
    },
    LogOut,
    ReadHistory(MessageKey),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PeerSearchScope {
    Sidebar,
    Forward,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForwardDestination {
    Saved,
    Chat(i64),
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum ForwardOptions {
    #[default]
    Preserve,
    HideSender,
    HideSenderAndCaption,
}

impl ForwardOptions {
    pub(crate) fn show_sender(self) -> bool {
        self == Self::Preserve
    }

    pub(crate) fn show_caption(self) -> bool {
        self != Self::HideSenderAndCaption
    }

    pub(crate) fn with_sender(self, shown: bool) -> Self {
        if shown {
            Self::Preserve
        } else if self.show_caption() {
            Self::HideSender
        } else {
            self
        }
    }

    pub(crate) fn with_caption(self, shown: bool) -> Self {
        if !shown {
            Self::HideSenderAndCaption
        } else if self.show_sender() {
            self
        } else {
            Self::HideSender
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialogAction {
    Archive(bool),
    Pin {
        list: ChatList,
        pinned: bool,
    },
    Unread(bool),
    Mute(MuteDuration),
    /// `channels.joinChannel` from the compose area.
    Join,
    NotificationSound(bool),
    NotificationException(MuteDuration),
    ResetNotifications,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotificationCategory {
    Users,
    Groups,
    Broadcasts,
}

impl NotificationCategory {
    pub(crate) const ALL: [Self; 3] = [Self::Users, Self::Groups, Self::Broadcasts];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Users => "Private chats",
            Self::Groups => "Groups",
            Self::Broadcasts => "Channels",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum NotificationEdit {
    Mute(MuteDuration),
    Sound(bool),
}

#[derive(Clone, Copy)]
pub(crate) struct NotificationDefaults {
    pub muted_until: Option<i32>,
    pub sound: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MuteDuration {
    Unmute,
    For(i32),
    Forever,
}

impl DialogAction {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Archive(true) => "Archive",
            Self::Archive(false) => "Unarchive",
            Self::Pin { pinned: true, .. } => "Pin",
            Self::Pin { pinned: false, .. } => "Unpin",
            Self::Unread(true) => "Mark as unread",
            Self::Unread(false) => "Mark as read",
            Self::Mute(MuteDuration::Unmute)
            | Self::NotificationException(MuteDuration::Unmute) => "Unmute",
            Self::Mute(MuteDuration::For(_))
            | Self::NotificationException(MuteDuration::For(_)) => "Mute",
            Self::Mute(MuteDuration::Forever)
            | Self::NotificationException(MuteDuration::Forever) => "Mute forever",
            Self::Join => "Join",
            Self::NotificationSound(true) => "Enable sound",
            Self::NotificationSound(false) => "Disable sound",
            Self::ResetNotifications => "Reset notifications",
        }
    }
}

pub(crate) enum MessageAction {
    Edit(String),
    Delete(DeleteScope),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeleteScope {
    OnlyForMe,
    Everyone,
}

pub(crate) struct RevokeLimits {
    pub private_seconds: i32,
    pub group_seconds: i32,
    pub private_inbox: bool,
}

impl Default for RevokeLimits {
    fn default() -> Self {
        Self {
            private_seconds: 172_800,
            group_seconds: 172_800,
            private_inbox: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct MessageKey {
    pub chat: i64,
    pub id: i64,
}

pub(crate) const MAX_SELECTED_MESSAGES: usize = 100;

#[derive(Clone)]
pub(crate) struct ForwardBatch {
    pub chat: i64,
    pub ids: Vec<i32>,
    pub random_ids: Vec<i64>,
}

impl ForwardBatch {
    pub(crate) fn new(mut targets: Vec<MessageKey>) -> anyhow::Result<Self> {
        anyhow::ensure!(!targets.is_empty() && targets.len() <= MAX_SELECTED_MESSAGES);
        let chat = targets[0].chat;
        targets.sort_unstable_by_key(|target| target.id);
        anyhow::ensure!(
            targets
                .iter()
                .all(|target| target.chat == chat && target.id > 0)
        );
        anyhow::ensure!(targets.windows(2).all(|pair| pair[0].id != pair[1].id));
        let ids = targets
            .into_iter()
            .map(|target| i32::try_from(target.id))
            .collect::<Result<Vec<_>, _>>()?;
        let random_ids = ids
            .iter()
            .map(|_| getrandom::u64().map(|id| id as i64))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            chat,
            ids,
            random_ids,
        })
    }

    pub(crate) fn first(&self) -> MessageKey {
        MessageKey {
            chat: self.chat,
            id: i64::from(self.ids[0]),
        }
    }
}

pub(crate) enum Event {
    MentionResolved(u64, Result<i64, String>),
    TaskResult(MessageKey, i32, Option<bool>),
    BotCallback(CallbackKey, Result<BotAnswer, ()>),
    Devices(Result<crate::devices::DeviceSessions, String>),
    DeviceChanged(crate::devices::DeviceChange, Result<(), String>),
    DevicesInvalidated,
    FolderDefinitions(Vec<crate::folder_model::FolderDefinition>),
    FolderSuggestions(Result<Vec<crate::folder_model::FolderSuggestion>, ()>),
    FolderEdited(Result<(), String>),
    Auth(Authorization, Option<String>),
    AuthError(String),
    Disconnected(String),
    Notice(String),
    RevokeLimits(RevokeLimits),
    Folders(Vec<(ChatList, String, FolderIcon)>, usize),
    SavedMessages(u64, Result<i64, String>),
    Dialog {
        id: i64,
        dialog: Dialog,
    },
    DialogActionCompleted(i64, DialogAction, Result<(), String>),
    List(ChatList, PageState),
    Search(PeerSearchScope, u64, Result<Vec<i64>, ()>),
    SearchMessages(u64, i32, Result<MessageSearchPage, ()>),
    NotificationDefaults(NotificationCategory, Option<NotificationDefaults>),
    NotificationDefaultChanged(NotificationCategory, Result<(), String>),
    NotificationExceptions(NotificationCategory, bool),
    SearchGlobalMessages(
        u64,
        Option<GlobalSearchCursor>,
        Result<GlobalSearchPage, ()>,
    ),
    SearchMembers(u64, i32, Result<SearchMemberPage, ()>),
    HistoryDate(u64, Result<Option<MessageKey>, ()>),
    PinnedMessages(u64, i32, Result<MessageSearchPage, ()>),
    PrivateMessagePinPermission(i64, bool),
    MessagePinsChanged {
        chat: i64,
        ids: Vec<i64>,
        pinned: bool,
    },
    MessagePinCompleted(MessageKey, Result<(), String>),
    UnpinAllCompleted(i64, Result<(), String>),
    History(u64, Result<HistoryPage, ()>),
    New(Message),
    EditCompleted(MessageKey, Result<(), String>),
    DeleteCompleted(MessageKey, Result<(), String>),
    PrivateCopyChecked(MessageKey, Result<(), String>),
    /// 1-based photo number counted from the oldest photo, and the chat total.
    PhotoIndex(MessageKey, Option<(i32, i32)>),
    MessageLink(MessageKey, String),
    Forwarded(MessageKey, ForwardDestination, Result<bool, String>),
    DownloadProgress(MessageKey, u64),
    DownloadFinished(MessageKey, DownloadResult),
    PhotoLoaded(PhotoRequest, Result<Vec<u8>, String>),
    AvatarLoaded(AvatarKey, Result<Vec<u8>, ()>),
    MediaThumbLoaded(i64, Result<Vec<u8>, ()>),
    MediaFileLoaded(MediaThumb, Result<Vec<u8>, ()>),
    /// The requested IDs and the documents Telegram returned for them.
    CustomEmojiLoaded(Vec<i64>, Result<Vec<MediaThumb>, ()>),
    RecentStickersLoaded(Vec<MediaThumb>),
    SavedGifsLoaded(Vec<MediaThumb>),
    EmojiKeywordsLoaded {
        lang: String,
        result: Result<EmojiKeywordsDifference, ()>,
    },
    ContactsLoaded(Result<Vec<ContactRow>, String>),
    ChatCreated(Result<i64, String>),
    LoggedOut(Result<(), String>),
    PollUpdated(PollUpdate),
    VoteFinished(i64, bool),
    ProfileLoaded(Result<SelfProfile, String>),
    ProfileSaved(Result<SelfProfile, String>),
    UsernameChecked {
        username: String,
        available: Result<bool, String>,
    },
    PeerInfoLoaded(i64, Result<PeerFullInfo, String>),
    PeerStatusUpdated {
        user_id: i64,
        status: PeerStatus,
    },
    PeerTyping {
        chat: i64,
        sender: Option<i64>,
        action: Option<&'static str>,
        expires_at: i64,
    },
    MessageReactionsUpdated {
        chat: i64,
        message_id: i64,
        reactions: Vec<MessageReaction>,
    },
    UserBlocked(i64, Result<bool, String>),
    HistoryRead(MessageKey, bool),
    Edit(Message),
    Delete {
        chat: Option<i64>,
        ids: Vec<i64>,
    },
    Sent {
        origin: SendOrigin,
        chat: i64,
        result: Result<(), String>,
    },
}

pub(crate) enum DownloadResult {
    Saved(PathBuf),
    Cancelled,
    Failed(String),
}

pub(crate) struct MessageSearchResult {
    pub key: MessageKey,
    pub preview: String,
    pub sender: Option<String>,
    pub date: i32,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SearchMember {
    pub id: i64,
    pub name: String,
}

pub(crate) struct SearchMemberPage {
    pub members: Vec<SearchMember>,
    pub next_offset: Option<i32>,
}

pub(crate) struct MessageSearchPage {
    pub results: Vec<MessageSearchResult>,
    pub total: usize,
    pub next_before: Option<i32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlobalSearchCursor {
    pub rate: i32,
    pub last: MessageKey,
}

pub(crate) struct GlobalSearchPage {
    pub results: Vec<MessageSearchResult>,
    pub next: Option<GlobalSearchCursor>,
}

#[derive(Clone, Copy)]
pub(crate) enum MessagePinChange {
    Pin { silent: bool, one_sided: bool },
    Unpin,
}

#[derive(Clone)]
pub(crate) enum MessagePinPeer {
    Private(String),
    Group,
    Shared,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum ChatList {
    #[default]
    Main,
    Archive,
    Folder(i32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PageState {
    #[default]
    Available,
    Loading,
    Complete,
    Failed,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) enum PeerStatus {
    #[default]
    Unknown,
    Online(i32),
    Offline(i32),
    Recently,
    LastWeek,
    LastMonth,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) enum FolderIcon {
    #[default]
    Custom,
    All,
    Private,
    Group,
    Channels,
    Bots,
    Unread,
    Unmuted,
    Cat,
    Favorite,
    Love,
    Work,
    Study,
    Game,
    Crown,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct MediaThumb {
    pub doc_id: i64,
    pub access_hash: i64,
    pub file_reference: Vec<u8>,
    pub dc_id: i32,
    pub thumb_size: String,
    pub width: i32,
    pub height: i32,
    pub emoji: String,
    pub is_sticker: bool,
    pub is_gif: bool,
    pub is_animated: bool,
    pub is_video: bool,
    pub round_video: bool,
    /// Video duration in seconds.
    pub duration: i32,
    pub mime: String,
    pub size: i64,
    /// `documentAttributeCustomEmoji`: a custom (premium) emoji document.
    pub is_custom_emoji: bool,
    /// `documentAttributeCustomEmoji.text_color`: painted in the text color.
    pub text_color: bool,
    /// `photoPathSize` bytes: the outline Telegram paints while the file loads.
    pub outline: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MessageWebPage {
    pub url: String,
    pub site_name: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ContactRow {
    pub id: i64,
    pub name: String,
    pub username: Option<String>,
    pub photo_id: Option<i64>,
    pub status: PeerStatus,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PollOption {
    pub text: String,
    pub bytes: Vec<u8>,
    pub voters: i32,
    pub chosen: bool,
    pub correct: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PollOptionResult {
    pub bytes: Vec<u8>,
    pub voters: Option<i32>,
    pub chosen: bool,
    pub correct: bool,
}

pub(crate) struct PollUpdate {
    pub id: i64,
    pub retracted: bool,
    pub revoting_disabled: Option<bool>,
    pub total: Option<i32>,
    pub closed: Option<bool>,
    pub minimal: bool,
    pub results: Vec<PollOptionResult>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MessagePoll {
    pub revoting_disabled: bool,
    pub multiple: bool,
    pub public: bool,
    pub hide_results: bool,
    pub id: i64,
    pub question: String,
    pub options: Vec<PollOption>,
    pub total_voters: i32,
    pub closed: bool,
    pub quiz: bool,
}

impl MessagePoll {
    pub(crate) fn can_retract(&self) -> bool {
        !self.closed && !self.quiz && !self.revoting_disabled && self.has_voted()
    }

    pub(crate) fn has_voted(&self) -> bool {
        self.options.iter().any(|opt| opt.chosen)
    }

    pub(crate) fn apply_results(&mut self, update: &PollUpdate) {
        if let Some(total) = update.total {
            self.total_voters = total;
        }
        self.closed |= update.closed == Some(true);
        if let Some(disabled) = update.revoting_disabled {
            self.revoting_disabled = disabled;
        }
        for opt in &mut self.options {
            if update.retracted {
                opt.chosen = false;
            }
            if let Some(res) = update.results.iter().find(|r| r.bytes == opt.bytes) {
                if let Some(voters) = res.voters {
                    opt.voters = voters;
                }
                if !update.minimal && !update.retracted {
                    opt.chosen = res.chosen;
                }
                opt.correct |= res.correct;
            } else if !update.minimal && update.results.is_empty() && update.total == Some(0) {
                opt.chosen = false;
                opt.voters = 0;
            }
        }
    }

    /// CountNicePercent distributes spare points without splitting equal answers.
    pub(crate) fn percentages(&self) -> Vec<i32> {
        let total = i64::from(self.total_voters);
        if total <= 0 {
            return vec![0; self.options.len()];
        }
        let mut groups = BTreeMap::new();
        let mut left = 100;
        let mut values: Vec<_> = self
            .options
            .iter()
            .enumerate()
            .map(|(i, opt)| {
                let votes = i64::from(opt.voters.clamp(0, self.total_voters)) * 100;
                let pct = (votes / total) as i32;
                left -= pct;
                groups
                    .entry((std::cmp::Reverse(votes % total), pct))
                    .or_insert_with(Vec::new)
                    .push(i);
                pct
            })
            .collect();
        if left > 0 && left as usize <= values.len() {
            for ((std::cmp::Reverse(rem), _), indexes) in groups {
                if rem == 0 {
                    break;
                }
                if indexes.len() <= left as usize {
                    left -= indexes.len() as i32;
                    for i in indexes {
                        values[i] += 1;
                    }
                }
            }
        }
        values
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PeerMember {
    pub id: i64,
    pub name: String,
    pub role: Option<String>,
    pub photo_id: Option<i64>,
    pub status: PeerStatus,
}

#[derive(Clone)]
pub(crate) struct GroupBot {
    pub id: i64,
    pub name: String,
    pub photo_id: Option<i64>,
    pub commands: Vec<(String, String)>,
}

#[derive(Clone, Default)]
pub(crate) struct PeerFullInfo {
    pub group_bots: Vec<GroupBot>,
    pub bot: Option<Box<BotProfile>>,
    pub about: String,
    pub phone: Option<String>,
    pub usernames: Vec<String>,
    pub participants_count: Option<i32>,
    pub online_count: Option<i32>,
    pub common_chats_count: Option<i32>,
    pub blocked: bool,
    pub can_block: bool,
    pub invite_link: Option<String>,
    pub members: Vec<PeerMember>,
    pub status: PeerStatus,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum TextEntityKind {
    Bold,
    Italic,
    Code,
    Pre,
    Underline,
    Strike,
    Spoiler,
    Link(String),
    BotCommand(String),
    Mention(String),
    NamedPeer(i64, String),
    /// `messageEntityCustomEmoji` with its document ID.
    CustomEmoji(i64),
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct TextEntity {
    pub start: usize,
    pub end: usize,
    pub kind: TextEntityKind,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MessageReaction {
    pub id: ReactionId,
    pub count: u32,
    pub chosen: bool,
}

/// Telegram's `Data::ReactionId`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) enum ReactionId {
    Emoji(String),
    /// `reactionCustomEmoji` with its document ID.
    CustomEmoji(i64),
    /// The paid star reaction, sent through a separate Stars flow.
    Paid,
}

impl ReactionId {
    /// A stable fragment for element IDs.
    pub(crate) fn key(&self) -> String {
        match self {
            Self::Emoji(emoji) => emoji.clone(),
            Self::CustomEmoji(id) => format!("custom-{id}"),
            Self::Paid => "paid".into(),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ChatKind {
    #[default]
    User,
    Bot,
    Group,
    Channel,
}

#[derive(Clone, Default)]
pub(crate) struct Dialog {
    pub title: String,
    pub positions: HashMap<ChatList, i64>,
    pub unread: u64,
    pub unread_mark: bool,
    pub can_archive: bool,
    pub can_pin: bool,
    pub message_pin_peer: Option<MessagePinPeer>,
    pub can_unpin_all_messages: bool,
    pub can_change_unread: bool,
    pub can_change_notifications: bool,
    pub muted_until: Option<i32>,
    pub notification_sound: bool,
    pub notification_override: Option<i32>,
    pub read_outbox_through: i32,
    pub read_inbox_through: i32,
    pub top_message: i32,
    pub top_message_date: i32,
    pub top_message_outgoing: bool,
    pub top_message_sender: Option<String>,
    pub kind: ChatKind,
    pub outgoing_always_read: bool,
    pub preview: String,
    pub usernames: Vec<String>,
    pub revoke: Option<RevokePeer>,
    pub sharing_restricted: bool,
    pub broadcast: bool,
    pub is_self: bool,
    pub can_receive_forwards: bool,
    pub link_username: Option<String>,
    pub avatar_photo_id: Option<i64>,
    pub verified: bool,
    /// `user.premium`: Telegram Premium subscriber.
    pub premium: bool,
    /// The unexpired emoji status document (`user.emoji_status`, `channel.emoji_status`).
    pub emoji_status: Option<i64>,
    /// `scam` / `fake` flags shown as text badges.
    pub badge: Option<PeerTextBadge>,
    pub color: Option<i32>,
    pub status: PeerStatus,
    pub participants_count: Option<i32>,
    /// The account may post in this chat (channel admin with post rights, or a
    /// group member without a send restriction).
    pub can_send: bool,
    /// The account is not a member of this channel or supergroup.
    pub left: bool,
}

pub(crate) const PINNED_ORDER: i64 = i64::MAX;

/// Telegram Desktop's `TextBadgeType` (`lng_scam_badge`, `lng_fake_badge`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PeerTextBadge {
    Scam,
    Fake,
}

impl PeerTextBadge {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Scam => "SCAM",
            Self::Fake => "FAKE",
        }
    }
}

/// What Telegram Desktop shows instead of the message field
/// (`HistoryWidget::updateControlsVisibility`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ComposeBlock {
    /// `lng_profile_join_channel` / `lng_profile_join_group`.
    Join { broadcast: bool },
    /// `lng_channel_mute` / `lng_channel_unmute` for channel readers.
    MuteToggle { muted: bool },
    /// `lng_restricted_send_message`.
    Restricted,
}

impl Dialog {
    pub(crate) fn compose_block(&self) -> Option<ComposeBlock> {
        if self.can_send || self.is_self || matches!(self.kind, ChatKind::User | ChatKind::Bot) {
            None
        } else if self.left {
            Some(ComposeBlock::Join {
                broadcast: self.broadcast,
            })
        } else if self.broadcast {
            Some(ComposeBlock::MuteToggle {
                muted: self.muted_until.is_some(),
            })
        } else {
            Some(ComposeBlock::Restricted)
        }
    }

    pub(crate) fn has_actions(&self, list: ChatList) -> bool {
        self.can_change_notifications || self.actions(list).next().is_some()
    }

    pub(crate) fn allows_action(&self, list: ChatList, action: DialogAction) -> bool {
        match action {
            DialogAction::Mute(duration) => {
                self.can_change_notifications
                    && (matches!(duration, MuteDuration::Unmute) == self.muted_until.is_some())
            }
            DialogAction::NotificationSound(enabled) => {
                self.can_change_notifications
                    && self.muted_until.is_none()
                    && enabled != self.notification_sound
            }
            DialogAction::NotificationException(duration) => {
                self.can_change_notifications
                    && match duration {
                        MuteDuration::Unmute => self.notification_override != Some(0),
                        MuteDuration::Forever => self.notification_override != Some(i32::MAX),
                        MuteDuration::For(_) => true,
                    }
            }
            DialogAction::ResetNotifications => {
                self.can_change_notifications && self.notification_override.is_some()
            }
            DialogAction::Join => self.left,
            _ => self.actions(list).any(|available| available == action),
        }
    }

    pub(crate) fn pinned(&self, list: ChatList) -> bool {
        self.positions
            .get(&list)
            .is_some_and(|&order| order >= PINNED_ORDER - i64::from(i32::MAX))
    }

    pub(crate) fn actions(&self, list: ChatList) -> impl Iterator<Item = DialogAction> {
        let archived = self.positions.contains_key(&ChatList::Archive);
        let physical = if archived {
            ChatList::Archive
        } else {
            ChatList::Main
        };
        let physical_exists = self.positions.contains_key(&physical);
        let pin_list = if matches!(list, ChatList::Folder(_)) && self.positions.contains_key(&list)
        {
            list
        } else {
            physical
        };
        let unread = self.unread != 0 || self.unread_mark;
        [
            (physical_exists && self.can_archive).then_some(DialogAction::Archive(!archived)),
            (self.can_pin && self.positions.contains_key(&pin_list)).then_some(DialogAction::Pin {
                list: pin_list,
                pinned: !self.pinned(pin_list),
            }),
            (physical_exists && self.can_change_unread).then_some(DialogAction::Unread(!unread)),
        ]
        .into_iter()
        .flatten()
    }
}

#[derive(Clone)]
pub(crate) enum RevokePeer {
    User { first_name: String },
    Group { can_delete_incoming: bool },
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ChecklistItem {
    pub id: i32,
    pub title: String,
    pub done: bool,
}

#[derive(Clone)]
pub(crate) enum MessageCard {
    Contact {
        name: String,
        phone: String,
        user: i64,
    },
    Location {
        title: String,
        address: String,
        coordinates: Option<String>,
    },
    Checklist {
        title: String,
        items: Vec<ChecklistItem>,
        shared: bool,
    },
    Call {
        title: String,
        duration: Option<i32>,
        video: bool,
    },
    Dice {
        emoji: String,
        value: i32,
    },
    Preview {
        title: String,
        description: String,
        label: String,
    },
}

#[derive(Clone)]
pub(crate) struct Message {
    pub id: i64,
    pub chat: i64,
    pub text: String,
    pub outgoing: bool,
    pub reply: Option<MessageReply>,
    pub edited: bool,
    pub editable: bool,
    pub regular: bool,
    pub pinned: bool,
    pub date: i32,
    pub post: bool,
    pub dice: bool,
    pub keyboard: Option<Box<BotKeyboard>>,
    pub card: Option<Box<MessageCard>>,
    pub sharing_restricted: bool,
    pub ephemeral_media: bool,
    pub copy_text: Option<String>,
    pub document: Option<MessageDocument>,
    pub photo: Option<Box<MessagePhoto>>,
    pub media_thumb: Option<Box<MediaThumb>>,
    pub poll: Option<Box<MessagePoll>>,
    pub web_page: Option<Box<MessageWebPage>>,
    pub forwarded: Option<Box<ForwardedFrom>>,
    pub sender: Option<i64>,
    pub sender_name: Option<String>,
    pub sender_photo_id: Option<i64>,
    pub sender_color: Option<i32>,
    /// The sender's Premium flag and emoji status, shown after the group name.
    pub sender_premium: bool,
    pub sender_emoji_status: Option<i64>,
    /// `message.mentioned`: an @mention of the account or a reply to its message.
    pub mentioned: bool,
    /// `message.silent`: sent without sound.
    pub silent: bool,
    pub album: Option<i64>,
    pub signature: Option<String>,
    pub views: Option<i32>,
    pub media_caption: bool,
    pub preserve_forward_sender: bool,
    pub entities: Vec<TextEntity>,
    pub reactions: Vec<MessageReaction>,
}

/// One `emojiKeyword` or `emojiKeywordDeleted` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EmojiKeywordChange {
    pub keyword: String,
    pub emoticons: Vec<String>,
    pub deleted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EmojiKeywordsDifference {
    pub from_version: i32,
    pub version: i32,
    pub keywords: Vec<EmojiKeywordChange>,
}

#[derive(Clone)]
pub(crate) struct ForwardedFrom {
    pub peer: Option<i64>,
    pub name: Option<String>,
}

#[derive(Clone)]
pub(crate) struct AudioInfo {
    pub title: Option<String>,
    pub duration: i32,
    pub waveform: Option<std::sync::Arc<[u8]>>,
}

#[derive(Clone)]
pub(crate) struct MessageDocument {
    pub audio: Option<Box<AudioInfo>>,
    pub id: i64,
    pub name: String,
    pub size: u64,
    pub is_audio: bool,
    pub is_video: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct AvatarKey {
    pub peer: i64,
    pub photo_id: i64,
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub(crate) struct SelfProfile {
    pub premium: bool,
    pub id: i64,
    pub first_name: String,
    pub last_name: String,
    pub phone: String,
    pub username: String,
    pub collectible_usernames: Vec<String>,
    pub bio: String,
    pub photo_id: Option<i64>,
}

impl SelfProfile {
    pub(crate) fn full_name(&self) -> String {
        let first = self.first_name.trim();
        let last = self.last_name.trim();
        match (first.is_empty(), last.is_empty()) {
            (false, false) => format!("{first} {last}"),
            (false, true) => first.to_owned(),
            (true, false) => last.to_owned(),
            (true, true) => self.formatted_phone(),
        }
    }

    pub(crate) fn formatted_phone(&self) -> String {
        let phone = self.phone.trim();
        if phone.is_empty() {
            String::new()
        } else if phone.starts_with('+') {
            phone.to_owned()
        } else {
            format!("+{phone}")
        }
    }

    pub(crate) fn display_username(&self) -> Option<String> {
        let username = self.username.trim();
        (!username.is_empty()).then(|| format!("@{username}"))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PhotoKey {
    pub message: MessageKey,
    pub id: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PhotoPurpose {
    Preview,
    View,
    Copy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct PhotoRequest {
    pub key: PhotoKey,
    pub purpose: PhotoPurpose,
    pub generation: u64,
}

#[derive(Clone)]
pub(crate) struct MessagePhoto {
    pub id: i64,
    pub width: i32,
    pub height: i32,
    pub size: u64,
    pub preview: bool,
    pub spoiler: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DownloadMedia {
    Document(i64),
    Photo(i64),
}

#[derive(Clone)]
pub(crate) struct OutgoingAttachment {
    pub path: PathBuf,
    pub as_photo: Option<bool>,
}

#[derive(Clone)]
pub(crate) struct MessageReply {
    pub target: MessageKey,
    pub quote: Option<String>,
}

impl Message {
    /// A plain incoming text message, used by tests and the notification preview.
    pub(crate) fn plain(id: i64, chat: i64, text: &str) -> Self {
        Self {
            id,
            chat,
            text: text.into(),
            outgoing: false,
            reply: None,
            edited: false,
            editable: false,
            regular: true,
            pinned: false,
            date: 0,
            post: false,
            dice: false,
            keyboard: None,
            card: None,
            sharing_restricted: false,
            ephemeral_media: false,
            copy_text: None,
            document: None,
            photo: None,
            media_thumb: None,
            poll: None,
            web_page: None,
            forwarded: None,
            sender: None,
            sender_name: None,
            sender_photo_id: None,
            sender_color: None,
            sender_premium: false,
            sender_emoji_status: None,
            mentioned: false,
            silent: false,
            album: None,
            signature: None,
            views: None,
            media_caption: false,
            preserve_forward_sender: false,
            entities: Vec::new(),
            reactions: Vec::new(),
        }
    }

    pub(crate) fn continues_author(&self, previous: &Self) -> bool {
        self.chat == previous.chat
            && self.regular
            && previous.regular
            && self.sender.is_some()
            && self.sender == previous.sender
            && self.outgoing == previous.outgoing
            && self.post == previous.post
            && self.signature == previous.signature
            && (previous.sender_name.is_some() || self.sender_name.is_none())
            && self.date.abs_diff(previous.date) < 900
    }

    pub(crate) fn key(&self) -> MessageKey {
        MessageKey {
            chat: self.chat,
            id: self.id,
        }
    }

    pub(crate) fn can_delete(&self) -> bool {
        self.regular && (!is_channel_chat(self.chat) || (self.outgoing && self.id != 1))
    }

    fn can_revoke(&self, peer: &RevokePeer, limits: &RevokeLimits, now: i64) -> bool {
        if !self.can_delete() || self.post || is_channel_chat(self.chat) {
            return false;
        }
        let age = now.saturating_sub(i64::from(self.date));
        match peer {
            RevokePeer::User { .. } => {
                age < i64::from(limits.private_seconds)
                    && (self.outgoing || limits.private_inbox)
                    && (!self.dice || age >= 86_400)
            }
            RevokePeer::Group {
                can_delete_incoming,
            } => age < i64::from(limits.group_seconds) && (self.outgoing || *can_delete_incoming),
        }
    }
}

pub(crate) fn is_channel_chat(chat: i64) -> bool {
    chat < -1_000_000_000_000
}

pub(crate) struct HistoryPage {
    pub messages: Vec<Message>,
    pub next_before: Option<i64>,
    pub next_after: Option<i64>,
}

#[derive(Clone, Copy)]
pub(crate) enum HistoryPosition {
    Before(i64),
    After(i64),
    Around(i64),
    Unread(i64),
}

enum HistoryChange {
    Edited(Box<Message>),
    Deleted,
}

#[derive(Default)]
pub(crate) struct Chats {
    chats: HashMap<i64, Dialog>,
    revoke_limits: RevokeLimits,
    selected: Option<i64>,
    messages: BTreeMap<i64, Message>,
    history_request: u64,
    history_changes: HashMap<i64, HistoryChange>,
    message_pin_changes: HashMap<i64, bool>,
    cleared_pins_in_request: Option<u64>,
    history_loading: Option<HistoryPosition>,
    history_target: Option<MessageKey>,
    reply_origin: Option<MessageKey>,
    reply_returns: Vec<MessageKey>,
    history_after: Option<i64>,
    arrivals_during_newer_page: BTreeMap<i64, Message>,
    history_cursor: i64,
    history_complete: bool,
    unread_boundary: Option<(i64, u64)>,
    opening_at_unread: bool,
    unread_divider: Option<i64>,
    list: ChatList,
    row_ids: OnceCell<Vec<i64>>,
    lists: HashMap<ChatList, PageState>,
    folders: Vec<(ChatList, String, FolderIcon)>,
    main_position: usize,
    peer_avatars: HashMap<i64, Option<i64>>,
    peer_statuses: HashMap<i64, PeerStatus>,
    peer_infos: HashMap<i64, PeerFullInfo>,
    typing: HashMap<i64, TypingState>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct TypingState {
    sender: Option<i64>,
    action: &'static str,
    expires_at: i64,
}

impl Chats {
    pub(crate) fn row_ids(&self) -> &[i64] {
        self.row_ids.get_or_init(|| {
            let mut rows: Vec<_> = self
                .chats
                .iter()
                .filter_map(|(&id, chat)| Some((*chat.positions.get(&self.list)?, id)))
                .collect();
            rows.sort_unstable_by_key(|&row| std::cmp::Reverse(row));
            rows.into_iter().map(|(_, id)| id).collect()
        })
    }

    pub(crate) fn peer_by_username(&self, username: &str) -> Option<i64> {
        self.chats.iter().find_map(|(&id, row)| {
            row.usernames
                .iter()
                .any(|name| name.eq_ignore_ascii_case(username))
                .then_some(id)
        })
    }

    pub(crate) fn row(&self, id: i64) -> Option<&Dialog> {
        self.chats.get(&id)
    }

    pub(crate) fn record_peer_avatar(&mut self, peer: i64, photo_id: Option<i64>) {
        self.peer_avatars.insert(peer, photo_id);
    }

    pub(crate) fn avatar_photo_id(&self, peer: i64) -> Option<i64> {
        self.chats
            .get(&peer)
            .and_then(|dialog| dialog.avatar_photo_id)
            .or_else(|| self.peer_avatars.get(&peer).copied().flatten())
    }

    pub(crate) fn peer_info(&self, peer: i64) -> Option<&PeerFullInfo> {
        self.peer_infos.get(&peer)
    }

    pub(crate) fn peer_status(&self, peer: i64) -> PeerStatus {
        self.peer_statuses
            .get(&peer)
            .copied()
            .or_else(|| self.chats.get(&peer).map(|dialog| dialog.status))
            .unwrap_or(PeerStatus::Unknown)
    }

    pub(crate) fn is_peer_online(&self, peer: i64, now_unix: i64) -> bool {
        let Some(dialog) = self.chats.get(&peer) else {
            return false;
        };
        if dialog.is_self || dialog.kind != ChatKind::User {
            return false;
        }
        matches!(self.peer_status(peer), PeerStatus::Online(expires) if i64::from(expires) > now_unix)
    }

    pub(crate) fn typing_label_for(&self, peer: i64, now_unix: i64) -> Option<String> {
        let state = self.typing.get(&peer)?;
        if state.expires_at <= now_unix {
            return None;
        }
        let dialog = self.chats.get(&peer);
        if dialog.is_some_and(|d| d.kind == ChatKind::Group)
            && let Some(sender) = state.sender
            && let Some(name) = self
                .chats
                .get(&sender)
                .map(|row| row.title.as_str())
                .or_else(|| {
                    self.peer_infos.get(&peer).and_then(|info| {
                        info.members
                            .iter()
                            .find(|m| m.id == sender)
                            .map(|m| m.name.as_str())
                    })
                })
        {
            let first = name.split_whitespace().next().unwrap_or(name);
            return Some(format!("{first} is {}", state.action));
        }
        Some(state.action.to_owned())
    }

    pub(crate) fn prune_expired_typing(&mut self, now_unix: i64) -> bool {
        let before = self.typing.len();
        self.typing.retain(|_, state| state.expires_at > now_unix);
        self.typing.len() != before
    }

    pub(crate) fn subtitle_for(&self, peer: i64, now_unix: i64) -> Option<(String, bool)> {
        let dialog = self.chats.get(&peer)?;
        if dialog.is_self {
            return None;
        }
        if let Some(typing) = self.typing_label_for(peer, now_unix) {
            return Some((typing, true));
        }
        let info = self.peer_infos.get(&peer);
        match dialog.kind {
            ChatKind::Bot => Some(("bot".into(), false)),
            ChatKind::Channel => {
                let count = info
                    .and_then(|item| item.participants_count)
                    .or(dialog.participants_count);
                Some((
                    count.map_or_else(
                        || "channel".into(),
                        |value| crate::theme::format_member_count(value, true),
                    ),
                    false,
                ))
            }
            ChatKind::Group => {
                let count = info
                    .and_then(|item| item.participants_count)
                    .or(dialog.participants_count);
                let text = match count {
                    Some(total) => {
                        let base = crate::theme::format_member_count(total, false);
                        if let Some(online) = info
                            .and_then(|item| item.online_count)
                            .filter(|&online| online > 0)
                        {
                            format!("{base}, {online} online")
                        } else {
                            base
                        }
                    }
                    None => "group".into(),
                };
                Some((text, false))
            }
            ChatKind::User => {
                let status = info
                    .map(|item| item.status)
                    .filter(|status| !matches!(status, PeerStatus::Unknown))
                    .unwrap_or_else(|| self.peer_status(peer));
                match status {
                    PeerStatus::Online(expires) if i64::from(expires) > now_unix => {
                        Some(("online".into(), true))
                    }
                    PeerStatus::Online(expires) => {
                        Some((crate::theme::format_last_seen(expires, now_unix), false))
                    }
                    PeerStatus::Offline(was_online) => {
                        Some((crate::theme::format_last_seen(was_online, now_unix), false))
                    }
                    PeerStatus::Recently => Some(("last seen recently".into(), false)),
                    PeerStatus::LastWeek => Some(("last seen within a week".into(), false)),
                    PeerStatus::LastMonth => Some(("last seen within a month".into(), false)),
                    PeerStatus::Unknown => None,
                }
            }
        }
    }

    pub(crate) fn notification_chats(
        &self,
        category: NotificationCategory,
    ) -> impl Iterator<Item = (i64, &Dialog)> {
        self.chats.iter().filter_map(move |(&id, row)| {
            let kind = if id > 0 {
                NotificationCategory::Users
            } else if row.broadcast {
                NotificationCategory::Broadcasts
            } else {
                NotificationCategory::Groups
            };
            (row.can_change_notifications && kind == category).then_some((id, row))
        })
    }

    pub(crate) fn forward_recipient_ids(&self, list: ChatList) -> Vec<i64> {
        let mut rows: Vec<_> = self
            .chats
            .iter()
            .filter_map(|(&id, row)| {
                if let Some(&rank) = row.positions.get(&list) {
                    Some((true, rank, id))
                } else if list == ChatList::Main {
                    Some((false, *row.positions.get(&ChatList::Archive)?, id))
                } else {
                    None
                }
            })
            .collect();
        rows.sort_unstable_by_key(|&row| std::cmp::Reverse(row));
        rows.into_iter().map(|(_, _, id)| id).collect()
    }

    pub(crate) fn search(&self, query: &str) -> Vec<i64> {
        let query = query.to_lowercase();
        let mut matches: Vec<_> = self
            .chats
            .iter()
            .filter(|(_, chat)| {
                !chat.positions.is_empty()
                    && (chat.title.to_lowercase().contains(&query)
                        || chat
                            .usernames
                            .iter()
                            .any(|name| name.to_lowercase().starts_with(&query)))
            })
            .map(|(&id, chat)| {
                (
                    chat.positions.values().max().copied().unwrap_or_default(),
                    id,
                )
            })
            .collect();
        matches.sort_unstable_by_key(|&row| std::cmp::Reverse(row));
        matches.into_iter().take(50).map(|(_, id)| id).collect()
    }

    pub(crate) fn list(&self) -> ChatList {
        self.list
    }

    pub(crate) fn select_list(&mut self, list: ChatList) {
        self.list = list;
        self.row_ids.take();
    }

    pub(crate) fn unread_chats_in(&self, list: ChatList) -> (u32, u32) {
        let mut unmuted = 0u32;
        let mut total = 0u32;
        for chat in self.chats.values() {
            if chat.positions.contains_key(&list) && (chat.unread > 0 || chat.unread_mark) {
                total = total.saturating_add(1);
                if chat.muted_until.is_none() {
                    unmuted = unmuted.saturating_add(1);
                }
            }
        }
        (unmuted, total)
    }

    pub(crate) fn folder_icon(&self, list: ChatList) -> FolderIcon {
        match list {
            ChatList::Main => FolderIcon::All,
            ChatList::Archive => FolderIcon::Custom,
            ChatList::Folder(_) => self
                .folders
                .iter()
                .find_map(|(item, _, icon)| (*item == list).then_some(*icon))
                .unwrap_or(FolderIcon::Custom),
        }
    }

    pub(crate) fn list_choices(&self) -> impl Iterator<Item = (ChatList, &str)> {
        let split = self.main_position.min(self.folders.len());
        let (first, last) = self.folders.split_at(split);
        first
            .iter()
            .map(|(list, title, _)| (*list, title.as_str()))
            .chain(std::iter::once((ChatList::Main, "All chats")))
            .chain(last.iter().map(|(list, title, _)| (*list, title.as_str())))
            .chain(std::iter::once((ChatList::Archive, "Archived chats")))
    }

    /// Archived chats in archive order as (title, has unread), for the
    /// "Archived chats" row.
    pub(crate) fn archived_titles(&self) -> Vec<(&str, bool)> {
        let mut rows: Vec<_> = self
            .chats
            .values()
            .filter(|row| !row.title.trim().is_empty())
            .filter_map(|row| {
                Some((
                    *row.positions.get(&ChatList::Archive)?,
                    row.title.as_str(),
                    row.unread > 0 || row.unread_mark,
                ))
            })
            .collect();
        rows.sort_unstable_by_key(|&(rank, _, _)| std::cmp::Reverse(rank));
        rows.into_iter()
            .map(|(_, title, unread)| (title, unread))
            .collect()
    }

    /// Lists shown in the folder rail. Telegram Desktop keeps Archived chats out of
    /// the filters bar: it is a chat list row or a main menu entry.
    pub(crate) fn rail_choices(&self) -> impl Iterator<Item = (ChatList, &str)> {
        self.list_choices()
            .filter(|(list, _)| *list != ChatList::Archive)
    }

    pub(crate) fn list_index(&self, list: ChatList) -> usize {
        self.list_choices()
            .position(|(choice, _)| choice == list)
            .unwrap_or_default()
    }

    pub(crate) fn list_state(&self) -> PageState {
        self.list_state_for(self.list)
    }

    pub(crate) fn list_state_for(&self, list: ChatList) -> PageState {
        self.lists.get(&list).copied().unwrap_or_default()
    }

    pub(crate) fn list_started(&self) -> bool {
        self.list_started_for(self.list)
    }

    pub(crate) fn list_started_for(&self, list: ChatList) -> bool {
        self.lists.contains_key(&list)
    }

    pub(crate) fn start_list_page(&mut self) -> Option<Request> {
        self.start_list_page_for(self.list)
    }

    pub(crate) fn start_list_page_for(&mut self, list: ChatList) -> Option<Request> {
        if matches!(
            self.list_state_for(list),
            PageState::Loading | PageState::Complete
        ) {
            return None;
        }
        self.lists.insert(list, PageState::Loading);
        Some(Request::List(list))
    }

    pub(crate) fn selected(&self) -> Option<i64> {
        self.selected
    }

    pub(crate) fn title(&self) -> &str {
        self.selected
            .and_then(|id| self.chats.get(&id))
            .map_or("", |chat| &chat.title)
    }

    pub(crate) fn apply_task(&mut self, target: MessageKey, task: i32, done: bool) {
        if self.selected == Some(target.chat)
            && let Some(message) = self.messages.get_mut(&target.id)
            && let Some(MessageCard::Checklist { items, .. }) = message.card.as_deref_mut()
            && let Some(item) = items.iter_mut().find(|item| item.id == task)
        {
            item.done = done;
        }
    }

    pub(crate) fn answered_since(&self, key: MessageKey) -> bool {
        self.selected == Some(key.chat)
            && self
                .messages
                .range((
                    std::ops::Bound::Excluded(key.id),
                    std::ops::Bound::Unbounded,
                ))
                .any(|(_, m)| m.outgoing && m.regular)
    }

    pub(crate) fn latest_keyboard(&self) -> Option<MessageKey> {
        for message in self.messages.values().rev().filter(|m| !m.outgoing) {
            match message.keyboard.as_deref() {
                Some(BotKeyboard::Hide) => return None,
                Some(BotKeyboard::Reply { .. } | BotKeyboard::ForceReply) => {
                    return Some(message.key());
                }
                _ => {}
            }
        }
        None
    }

    pub(crate) fn message_ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.messages.keys().copied()
    }

    pub(crate) fn message(&self, id: i64) -> Option<&Message> {
        self.messages.get(&id)
    }

    pub(crate) fn outgoing_read(&self, target: MessageKey) -> bool {
        self.chats.get(&target.chat).is_some_and(|chat| {
            chat.outgoing_always_read || target.id <= i64::from(chat.read_outbox_through)
        })
    }

    pub(crate) fn message_at(&self, target: MessageKey) -> Option<&Message> {
        (self.selected == Some(target.chat))
            .then(|| self.message(target.id))
            .flatten()
    }

    pub(crate) fn album_members(&self, target: MessageKey) -> Vec<&Message> {
        let Some(album) = self.message_at(target).and_then(|message| message.album) else {
            return Vec::new();
        };
        self.messages
            .values()
            .filter(|message| message.album == Some(album))
            .take(10)
            .collect()
    }

    pub(crate) fn update_message_pins(&mut self, chat: i64, ids: &[i64], pinned: bool) {
        if self.selected != Some(chat) {
            return;
        }
        for &id in ids {
            self.message_pin_changes.insert(id, pinned);
            if let Some(message) = self.messages.get_mut(&id) {
                message.pinned = pinned;
            }
            if let Some(message) = self.arrivals_during_newer_page.get_mut(&id) {
                message.pinned = pinned;
            }
            if let Some(HistoryChange::Edited(message)) = self.history_changes.get_mut(&id) {
                message.pinned = pinned;
            }
        }
    }

    pub(crate) fn clear_message_pins(&mut self, chat: i64) {
        if self.selected != Some(chat) {
            return;
        }
        for pinned in self.message_pin_changes.values_mut() {
            *pinned = false;
        }
        for message in self
            .messages
            .values_mut()
            .chain(self.arrivals_during_newer_page.values_mut())
        {
            if message.pinned {
                self.message_pin_changes.insert(message.id, false);
                message.pinned = false;
            }
        }
        for change in self.history_changes.values_mut() {
            if let HistoryChange::Edited(message) = change {
                message.pinned = false;
            }
        }
        self.cleared_pins_in_request = self.is_loading().then_some(self.history_request);
    }

    fn apply_message_pin(&self, message: &mut Message) {
        if let Some(&pinned) = self.message_pin_changes.get(&message.id) {
            message.pinned = pinned;
        }
    }

    fn shareable_message(&self, target: MessageKey) -> Option<&Message> {
        let dialog = self.chats.get(&target.chat)?;
        self.message_at(target).filter(|message| {
            message.regular
                && !message.sharing_restricted
                && !dialog.sharing_restricted
                && !message.ephemeral_media
        })
    }

    pub(crate) fn copy_text(&self, target: MessageKey) -> Option<&str> {
        self.shareable_message(target)?.copy_text.as_deref()
    }

    pub(crate) fn can_save_message(&self, target: MessageKey) -> bool {
        self.shareable_message(target).is_some()
    }

    pub(crate) fn downloadable_document(&self, target: MessageKey) -> Option<&MessageDocument> {
        self.shareable_message(target)?.document.as_ref()
    }

    pub(crate) fn shareable_photo(&self, key: PhotoKey) -> Option<&MessagePhoto> {
        self.shareable_message(key.message)?
            .photo
            .as_deref()
            .filter(|photo| photo.id == key.id)
    }

    pub(crate) fn photo_at(&self, key: PhotoKey) -> Option<&MessagePhoto> {
        self.message_at(key.message)?
            .photo
            .as_deref()
            .filter(|photo| photo.id == key.id)
    }

    pub(crate) fn link_label(&self, target: MessageKey) -> Option<&'static str> {
        let dialog = self.chats.get(&target.chat)?;
        (is_channel_chat(target.chat)
            && self
                .message_at(target)
                .is_some_and(|message| message.regular && !message.ephemeral_media))
        .then_some(if dialog.broadcast {
            "Copy Post Link"
        } else {
            "Copy Message Link"
        })
    }

    pub(crate) fn message_link(&self, target: MessageKey, private: bool) -> Option<String> {
        self.link_label(target)?;
        let username = (!private)
            .then(|| self.chats[&target.chat].link_username.as_ref())
            .flatten();
        let path = username
            .cloned()
            .unwrap_or_else(|| format!("c/{}", -1_000_000_000_000 - target.chat));
        Some(format!("https://t.me/{path}/{}", target.id))
    }

    pub(crate) fn revoke_peer(&self, target: MessageKey, now: i64) -> Option<&RevokePeer> {
        let message = self.message_at(target)?;
        let peer = self.chats.get(&target.chat)?.revoke.as_ref()?;
        message
            .can_revoke(peer, &self.revoke_limits, now)
            .then_some(peer)
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.history_loading.is_some()
    }

    pub(crate) fn loading_position(&self) -> Option<HistoryPosition> {
        self.history_loading
    }

    pub(crate) fn history_complete(&self) -> bool {
        self.history_complete
    }

    pub(crate) fn history_target(&self) -> Option<MessageKey> {
        self.history_target
    }

    pub(crate) fn reply_return(&self) -> Option<MessageKey> {
        self.reply_returns.last().copied()
    }

    pub(crate) fn record_message_jump(&mut self, target: MessageKey, origin: Option<MessageKey>) {
        if self.reply_return() == Some(target) {
            self.reply_returns.pop();
        }
        if let Some(origin) = origin
            && origin != target
            && self.reply_return() != Some(origin)
        {
            self.reply_returns.push(origin);
        }
    }

    pub(crate) fn discard_passed_replies(&mut self, first_visible: i64) -> bool {
        let previous_count = self.reply_returns.len();
        while self
            .reply_return()
            .is_some_and(|target| target.id < first_visible)
        {
            self.reply_returns.pop();
        }
        previous_count != self.reply_returns.len()
    }

    pub(crate) fn historical_view(&self) -> bool {
        self.history_after.is_some()
    }

    pub(crate) fn clear_reply_returns(&mut self) {
        self.reply_returns.clear();
    }

    pub(crate) fn select(&mut self, chat: i64) {
        self.selected = Some(chat);
        self.messages.clear();
        self.history_changes.clear();
        self.message_pin_changes.clear();
        self.cleared_pins_in_request = None;
        self.history_cursor = 0;
        self.history_complete = false;
        self.history_loading = None;
        self.history_target = None;
        self.reply_origin = None;
        self.reply_returns.clear();
        self.history_after = None;
        self.arrivals_during_newer_page.clear();
        self.unread_boundary = None;
        self.opening_at_unread = false;
        self.unread_divider = None;
    }

    pub(crate) fn prepare_unread_history(&mut self) {
        self.unread_boundary = self
            .selected
            .and_then(|chat| self.chats.get(&chat))
            .filter(|row| row.can_change_unread && !row.is_self && row.unread > 0)
            .map(|row| (i64::from(row.read_inbox_through), row.unread));
        self.opening_at_unread = self.unread_boundary.is_some();
    }

    pub(crate) fn unread_divider(&self) -> Option<(i64, u64)> {
        Some((self.unread_divider?, self.unread_boundary?.1))
    }

    fn first_unread_after(&self, id: i64) -> Option<i64> {
        self.messages
            .range((std::ops::Bound::Excluded(id), std::ops::Bound::Unbounded))
            .find_map(|(&id, message)| (message.regular && !message.outgoing).then_some(id))
    }

    pub(crate) fn start_history_page(&mut self) -> Option<Request> {
        let chat = self.selected?;
        if self.is_loading() || self.history_complete {
            return None;
        }
        let position = if self.opening_at_unread {
            HistoryPosition::Unread(self.unread_boundary?.0)
        } else {
            HistoryPosition::Before(self.history_cursor)
        };
        Some(self.request_history(chat, position))
    }

    pub(crate) fn start_newer_history_page(&mut self) -> Option<Request> {
        let chat = self.selected?;
        let after = self.history_after?;
        if self.is_loading() {
            return None;
        }
        Some(self.request_history(chat, HistoryPosition::After(after)))
    }

    pub(crate) fn start_history_jump(
        &mut self,
        target: MessageKey,
        origin: Option<MessageKey>,
    ) -> Option<Request> {
        if self.selected != Some(target.chat) || target.id <= 0 || self.history_target.is_some() {
            return None;
        }
        self.history_target = Some(target);
        self.opening_at_unread = false;
        self.reply_origin = origin;
        self.arrivals_during_newer_page.clear();
        Some(self.request_history(target.chat, HistoryPosition::Around(target.id)))
    }

    pub(crate) fn cancel_history_jump(&mut self, target: MessageKey) {
        if self.history_target == Some(target) {
            self.history_target = None;
            self.history_loading = None;
            self.reply_origin = None;
            self.history_changes.clear();
        }
    }

    fn request_history(&mut self, chat: i64, position: HistoryPosition) -> Request {
        self.history_loading = Some(position);
        self.history_request += 1;
        Request::History {
            request: self.history_request,
            chat,
            position,
        }
    }

    pub(crate) fn apply(&mut self, event: Event) -> bool {
        match &event {
            Event::ProfileLoaded(Ok(profile)) | Event::ProfileSaved(Ok(profile)) => {
                if profile.id != 0 {
                    self.peer_avatars.insert(profile.id, profile.photo_id);
                }
            }
            Event::History(_, Ok(page)) => {
                for message in &page.messages {
                    if let Some(sender) = message.sender {
                        self.peer_avatars.insert(sender, message.sender_photo_id);
                    }
                }
            }
            Event::New(message) => {
                if !message.outgoing {
                    self.typing.remove(&message.chat);
                }
                if let Some(sender) = message.sender {
                    self.peer_avatars.insert(sender, message.sender_photo_id);
                }
            }
            Event::Edit(message) => {
                if let Some(sender) = message.sender {
                    self.peer_avatars.insert(sender, message.sender_photo_id);
                }
            }
            _ => {}
        }
        match event {
            Event::RevokeLimits(limits) => self.revoke_limits = limits,
            Event::List(list, state) if self.lists.get(&list) == Some(&PageState::Loading) => {
                self.lists.insert(list, state);
            }
            Event::Folders(folders, main_position) => {
                self.folders = folders;
                self.main_position = main_position;
                if matches!(self.list, ChatList::Folder(_))
                    && !self.folders.iter().any(|(list, _, _)| *list == self.list)
                {
                    self.select_list(ChatList::Main);
                }
                self.lists
                    .retain(|list, _| !matches!(list, ChatList::Folder(_)));
            }
            Event::Dialog { id, dialog } => {
                self.peer_avatars.insert(id, dialog.avatar_photo_id);
                if dialog.status != PeerStatus::Unknown {
                    self.peer_statuses.insert(id, dialog.status);
                }
                let previous = self.chats.insert(id, dialog);
                if previous
                    .as_ref()
                    .and_then(|row| row.positions.get(&self.list))
                    != self.chats[&id].positions.get(&self.list)
                {
                    self.row_ids.take();
                }
            }
            Event::PeerStatusUpdated { user_id, status } => {
                self.peer_statuses.insert(user_id, status);
                if let Some(dialog) = self.chats.get_mut(&user_id) {
                    dialog.status = status;
                }
                if let Some(info) = self.peer_infos.get_mut(&user_id) {
                    info.status = status;
                }
            }
            Event::PeerTyping {
                chat,
                sender,
                action,
                expires_at,
            } => {
                if let Some(action) = action {
                    self.typing.insert(
                        chat,
                        TypingState {
                            sender,
                            action,
                            expires_at,
                        },
                    );
                } else {
                    self.typing.remove(&chat);
                }
            }
            Event::PeerInfoLoaded(id, Ok(info)) => {
                if info.status != PeerStatus::Unknown {
                    self.peer_statuses.insert(id, info.status);
                }
                for member in &info.members {
                    self.peer_avatars.insert(member.id, member.photo_id);
                }
                for bot in &info.group_bots {
                    self.peer_avatars.insert(bot.id, bot.photo_id);
                }
                self.peer_infos.insert(id, info);
            }
            Event::UserBlocked(id, Ok(blocked)) => {
                if let Some(info) = self.peer_infos.get_mut(&id) {
                    info.blocked = blocked;
                }
            }
            Event::MessageReactionsUpdated {
                chat,
                message_id,
                reactions,
            } if Some(chat) == self.selected => {
                if let Some(current) = self.messages.get_mut(&message_id) {
                    current.reactions.clone_from(&reactions);
                }
                if let Some(arrival) = self.arrivals_during_newer_page.get_mut(&message_id) {
                    arrival.reactions = reactions;
                }
            }
            Event::PollUpdated(update) => {
                for message in self
                    .messages
                    .values_mut()
                    .chain(self.arrivals_during_newer_page.values_mut())
                {
                    if let Some(poll) = message.poll.as_deref_mut()
                        && poll.id == update.id
                    {
                        poll.apply_results(&update);
                    }
                }
            }
            Event::History(request, result)
                if self.is_loading() && request == self.history_request =>
            {
                let position = self.history_loading.take();
                let target = self.history_target.take();
                let origin = self.reply_origin.take();
                let mut arrivals = std::mem::take(&mut self.arrivals_during_newer_page);
                if let Ok(page) = result {
                    if let Some(HistoryPosition::Unread(boundary)) = position {
                        self.opening_at_unread = false;
                        let newest = page.next_after.unwrap_or(boundary);
                        self.history_after = self
                            .selected
                            .and_then(|chat| self.chats.get(&chat))
                            .filter(|row| i64::from(row.top_message) > newest)
                            .map(|_| newest);
                    }
                    if let Some(target) = target {
                        if !page.messages.iter().any(|message| message.key() == target)
                            || matches!(
                                self.history_changes.get(&target.id),
                                Some(HistoryChange::Deleted)
                            )
                        {
                            self.record_message_jump(target, None);
                            self.history_changes.clear();
                            return true;
                        }
                        self.record_message_jump(target, origin);
                        self.messages.clear();
                        self.history_cursor = 0;
                        self.history_complete = false;
                        self.history_after = Some(page.next_after.unwrap_or(target.id));
                    }
                    for mut message in page
                        .messages
                        .into_iter()
                        .filter(|message| Some(message.chat) == self.selected)
                    {
                        if self.cleared_pins_in_request == Some(request) {
                            message.pinned = false;
                        }
                        self.apply_message_pin(&mut message);
                        let id = message.id;
                        let arrived = arrivals.remove(&id);
                        match self.history_changes.remove(&id) {
                            Some(HistoryChange::Deleted) => {}
                            Some(HistoryChange::Edited(edit)) => {
                                self.messages.entry(id).or_insert(*edit);
                            }
                            None => {
                                self.messages
                                    .entry(id)
                                    .or_insert_with(|| arrived.unwrap_or(message));
                            }
                        }
                    }
                    if let Some(HistoryPosition::After(cursor)) = position {
                        self.history_after = page.next_after.filter(|&after| after > cursor);
                        if self.history_after.is_none() {
                            for (id, message) in arrivals {
                                self.messages.entry(id).or_insert(message);
                            }
                        }
                    } else {
                        if let Some(cursor) = page.next_before
                            && (self.history_cursor == 0 || cursor < self.history_cursor)
                        {
                            self.history_cursor = cursor;
                        } else {
                            self.history_complete = true;
                        }
                        if let Some(HistoryPosition::Unread(boundary)) = position {
                            if self.history_after.is_none() {
                                for (id, message) in arrivals {
                                    self.messages.entry(id).or_insert(message);
                                }
                            }
                            self.unread_divider = self.first_unread_after(boundary);
                        }
                    }
                } else if matches!(position, Some(HistoryPosition::Unread(_))) {
                    self.arrivals_during_newer_page = arrivals;
                }
                self.history_changes.clear();
            }
            Event::New(mut message) if Some(message.chat) == self.selected => {
                self.apply_message_pin(&mut message);
                if self.history_after.is_some() || self.opening_at_unread {
                    if matches!(
                        self.history_loading,
                        Some(HistoryPosition::After(_) | HistoryPosition::Unread(_))
                    ) && self.history_after.is_none_or(|after| message.id > after)
                        && !matches!(
                            self.history_changes.get(&message.id),
                            Some(HistoryChange::Deleted)
                        )
                    {
                        let message = match self.history_changes.get(&message.id) {
                            Some(HistoryChange::Edited(edit)) => (**edit).clone(),
                            _ => message,
                        };
                        self.arrivals_during_newer_page
                            .entry(message.id)
                            .or_insert(message);
                    }
                    return false;
                }
                match self.history_changes.get(&message.id) {
                    Some(HistoryChange::Deleted) => {}
                    Some(HistoryChange::Edited(edit)) => {
                        self.messages
                            .entry(message.id)
                            .or_insert_with(|| (**edit).clone());
                    }
                    None => {
                        self.messages.entry(message.id).or_insert(message);
                    }
                }
            }
            Event::Edit(mut message) if Some(message.chat) == self.selected => {
                self.apply_message_pin(&mut message);
                if message.sender_name.is_none()
                    && let Some(previous) = self.messages.get(&message.id)
                    && previous.sender == message.sender
                {
                    message.sender_name.clone_from(&previous.sender_name);
                }
                let remember_edit = self.is_loading()
                    && (self.history_target.is_some() || !self.messages.contains_key(&message.id))
                    && !matches!(
                        self.history_changes.get(&message.id),
                        Some(HistoryChange::Deleted)
                    );
                if remember_edit {
                    self.history_changes
                        .insert(message.id, HistoryChange::Edited(Box::new(message.clone())));
                }
                if let Some(arrival) = self.arrivals_during_newer_page.get_mut(&message.id) {
                    *arrival = message.clone();
                }
                if let Some(current) = self.messages.get_mut(&message.id) {
                    *current = message;
                }
            }
            Event::Delete { chat, ids }
                if chat == self.selected
                    || (chat.is_none() && self.selected.is_some_and(|id| !is_channel_chat(id))) =>
            {
                for id in ids {
                    self.messages.remove(&id);
                    self.reply_returns.retain(|target| target.id != id);
                    if self.reply_origin.is_some_and(|target| target.id == id) {
                        self.reply_origin = None;
                    }
                    self.arrivals_during_newer_page.remove(&id);
                    if self.is_loading() {
                        self.history_changes.insert(id, HistoryChange::Deleted);
                    }
                    if self.unread_divider == Some(id) {
                        self.unread_divider = self.first_unread_after(id);
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn channel_readers_get_telegram_compose_buttons_instead_of_the_field() {
        let reader = Dialog {
            kind: ChatKind::Channel,
            broadcast: true,
            ..Dialog::default()
        };
        assert_eq!(
            reader.compose_block(),
            Some(ComposeBlock::MuteToggle { muted: false })
        );
        let muted = Dialog {
            muted_until: Some(i32::MAX),
            ..reader.clone()
        };
        assert_eq!(
            muted.compose_block(),
            Some(ComposeBlock::MuteToggle { muted: true })
        );
        let outsider = Dialog {
            left: true,
            ..reader.clone()
        };
        assert_eq!(
            outsider.compose_block(),
            Some(ComposeBlock::Join { broadcast: true })
        );
        assert!(outsider.allows_action(ChatList::Main, DialogAction::Join));
        let admin = Dialog {
            can_send: true,
            ..reader
        };
        assert_eq!(admin.compose_block(), None);
        let restricted = Dialog {
            kind: ChatKind::Group,
            ..Dialog::default()
        };
        assert_eq!(restricted.compose_block(), Some(ComposeBlock::Restricted));
        let user = Dialog {
            kind: ChatKind::User,
            ..Dialog::default()
        };
        assert_eq!(user.compose_block(), None);
    }

    #[test]
    fn folder_rail_keeps_archived_chats_out_of_the_filters() {
        let chats = Chats::default();
        assert!(
            chats
                .list_choices()
                .any(|(list, _)| list == ChatList::Archive)
        );
        assert!(
            chats
                .rail_choices()
                .all(|(list, _)| list != ChatList::Archive)
        );
        assert!(chats.rail_choices().any(|(list, _)| list == ChatList::Main));
    }

    #[test]
    fn explicit_notification_exception_can_differ_from_the_current_inherited_state() {
        let mut row = Dialog {
            can_change_notifications: true,
            ..Default::default()
        };
        let list = ChatList::Main;
        assert!(!row.allows_action(list, DialogAction::Mute(MuteDuration::Unmute)));
        assert!(row.allows_action(
            list,
            DialogAction::NotificationException(MuteDuration::Unmute)
        ));
        assert!(!row.allows_action(list, DialogAction::ResetNotifications));
        row.notification_override = Some(0);
        assert!(!row.allows_action(
            list,
            DialogAction::NotificationException(MuteDuration::Unmute)
        ));
        assert!(row.allows_action(
            list,
            DialogAction::NotificationException(MuteDuration::Forever)
        ));
        assert!(row.allows_action(list, DialogAction::ResetNotifications));
    }

    #[test]
    fn chat_menu_scopes_pins_to_the_active_folder() {
        let folder = ChatList::Folder(2);
        let mut dialog = Dialog {
            positions: HashMap::from([(ChatList::Archive, 123), (folder, PINNED_ORDER - 1)]),
            unread_mark: true,
            can_archive: true,
            can_pin: true,
            can_change_unread: true,
            ..Dialog::default()
        };
        assert!(dialog.actions(folder).eq([
            DialogAction::Archive(false),
            DialogAction::Pin {
                list: folder,
                pinned: false
            },
            DialogAction::Unread(false),
        ]));
        dialog.unread_mark = false;
        assert!(dialog.actions(ChatList::Main).eq([
            DialogAction::Archive(false),
            DialogAction::Pin {
                list: ChatList::Archive,
                pinned: true
            },
            DialogAction::Unread(true),
        ]));
    }

    #[test]
    fn read_receipts_are_scoped_to_the_chat_and_include_the_read_boundary() {
        let mut chats = Chats::default();
        chats.apply(Event::Dialog {
            id: 11,
            dialog: Dialog {
                read_outbox_through: 17,
                ..Dialog::default()
            },
        });
        chats.apply(Event::Dialog {
            id: 12,
            dialog: Dialog {
                read_outbox_through: 16,
                ..Dialog::default()
            },
        });
        assert!(chats.outgoing_read(MessageKey { chat: 11, id: 17 }));
        assert!(!chats.outgoing_read(MessageKey { chat: 12, id: 17 }));
    }

    pub(crate) fn message(id: i64, chat: i64, text: &str) -> Message {
        Message::plain(id, chat, text)
    }

    #[test]
    fn minimal_poll_results_keep_choices_and_close_without_reopening() {
        let mut poll = MessagePoll {
            id: 8,
            revoting_disabled: false,
            question: "Test".into(),
            multiple: true,
            public: false,
            hide_results: true,
            total_voters: 3,
            closed: false,
            quiz: false,
            options: (0..3)
                .map(|i| PollOption {
                    bytes: vec![i],
                    text: i.to_string(),
                    voters: 1,
                    chosen: i == 0,
                    correct: i == 0,
                })
                .collect(),
        };
        assert_eq!(poll.percentages(), [33, 33, 33]);
        assert!(poll.can_retract());
        let mut restricted = poll.clone();
        restricted.quiz = true;
        assert!(!restricted.can_retract());
        restricted.quiz = false;
        restricted.revoting_disabled = true;
        assert!(!restricted.can_retract());
        restricted.apply_results(&PollUpdate {
            id: 8,
            retracted: true,
            revoting_disabled: Some(false),
            total: None,
            closed: None,
            minimal: true,
            results: Vec::new(),
        });
        assert!(!restricted.can_retract() && !restricted.has_voted());
        poll.apply_results(&PollUpdate {
            id: 8,
            retracted: false,
            revoting_disabled: None,
            total: Some(6),
            closed: Some(true),
            minimal: true,
            results: vec![
                PollOptionResult {
                    bytes: vec![0],
                    voters: None,
                    chosen: false,
                    correct: false,
                },
                PollOptionResult {
                    bytes: vec![1],
                    voters: Some(2),
                    chosen: false,
                    correct: false,
                },
                PollOptionResult {
                    bytes: vec![2],
                    voters: Some(3),
                    chosen: false,
                    correct: false,
                },
            ],
        });
        assert!(poll.closed && poll.options[0].chosen && poll.options[0].correct);
        assert!(!poll.can_retract());
        assert_eq!(poll.percentages(), [17, 33, 50]);
        poll.apply_results(&PollUpdate {
            id: 8,
            retracted: false,
            revoting_disabled: None,
            total: None,
            closed: Some(false),
            minimal: true,
            results: Vec::new(),
        });
        assert!(poll.closed && poll.has_voted());
        assert_eq!(poll.total_voters, 6);
    }

    #[test]
    fn username_lookup_includes_non_sidebar_peers_and_aliases() {
        let mut chats = Chats::default();
        chats.apply(Event::Dialog {
            id: 123,
            dialog: Dialog {
                usernames: vec!["Primary".into(), "Other".into()],
                ..Default::default()
            },
        });
        assert_eq!(chats.peer_by_username("OTHER"), Some(123));
        assert_eq!(chats.peer_by_username("Primary"), Some(123));
        assert_eq!(chats.peer_by_username("OtherTwo"), None);
        assert!(chats.row_ids().is_empty());
    }

    #[test]
    fn reply_keyboards_follow_incoming_hide_edit_and_delete_events() {
        let mut chats = Chats::default();
        chats.select(1);
        let mut first = message(3, 1, "Choose");
        first.keyboard = Some(Box::new(BotKeyboard::Reply {
            rows: vec![],
            single_use: true,
        }));
        let key = first.key();
        chats.apply(Event::New(first));
        let mut next = message(4, 1, "Actions");
        next.keyboard = Some(Box::new(BotKeyboard::Inline(Vec::new())));
        chats.apply(Event::New(next.clone()));
        assert!(chats.latest_keyboard() == Some(key));
        next.keyboard = Some(Box::new(BotKeyboard::Hide));
        chats.apply(Event::Edit(next));
        assert!(chats.latest_keyboard().is_none());
        chats.apply(Event::Delete {
            chat: Some(1),
            ids: vec![4],
        });
        assert!(chats.latest_keyboard() == Some(key));
        chats.select(2);
        assert!(chats.latest_keyboard().is_none());
    }

    #[test]
    fn checklist_updates_match_peer_message_and_task() {
        let mut chats = Chats::default();
        chats.select(7);
        let mut row = message(12, 7, "Checklist");
        let target = row.key();
        row.card = Some(Box::new(MessageCard::Checklist {
            title: "Plan".into(),
            shared: true,
            items: vec![
                ChecklistItem {
                    id: 1,
                    title: "First".into(),
                    done: false,
                },
                ChecklistItem {
                    id: 2,
                    title: "Second".into(),
                    done: false,
                },
            ],
        }));
        chats.apply(Event::New(row));
        chats.apply_task(MessageKey { chat: 6, ..target }, 1, true);
        chats.apply_task(target, 2, true);
        let Some(MessageCard::Checklist { items, .. }) = chats.message(12).unwrap().card.as_deref()
        else {
            panic!()
        };
        assert!(!items[0].done && items[1].done);
    }

    #[test]
    fn a_forward_batch_orders_one_chats_messages_and_keeps_retry_ids() {
        let target = |chat, id| MessageKey { chat, id };
        let batch = ForwardBatch::new(vec![target(7, 12), target(7, 2), target(7, 5)]).unwrap();
        let first = batch.first();
        assert_eq!((first.chat, first.id), (7, 2));
        assert_eq!(batch.ids, [2, 5, 12]);
        assert_eq!(batch.random_ids.len(), batch.ids.len());
        assert_eq!(batch.clone().random_ids, batch.random_ids);
        assert!(ForwardBatch::new(vec![target(7, 2), target(8, 2)]).is_err());
        assert!(ForwardBatch::new(vec![target(7, 2), target(7, 2)]).is_err());
    }

    #[test]
    fn album_members_follow_message_order_and_stay_scoped_to_the_chat() {
        let mut chats = Chats::default();
        chats.select(1);
        for id in [6, 3, 5] {
            let mut item = message(id, 1, "Photo");
            item.album = (id != 5).then_some(20);
            chats.apply(Event::New(item));
        }
        let key = MessageKey { chat: 1, id: 6 };
        let ids: Vec<_> = chats
            .album_members(key)
            .into_iter()
            .map(|message| message.id)
            .collect();
        assert_eq!(ids, [3, 6]);
        assert!(
            chats
                .album_members(MessageKey { chat: 2, ..key })
                .is_empty()
        );
        chats.apply(Event::Delete {
            chat: Some(1),
            ids: vec![3],
        });
        assert_eq!(chats.album_members(key).len(), 1);
    }

    #[test]
    fn consecutive_author_headings_respect_time_and_keep_known_names_on_edit() {
        let mut first = message(1, -3, "First");
        first.sender = Some(8);
        first.sender_name = Some("Author".into());
        let mut next = first.clone();
        next.id = 2;
        next.date = 899;
        assert!(next.continues_author(&first));
        next.date = 900;
        assert!(!next.continues_author(&first));
        let mut chats = Chats::default();
        chats.select(-3);
        chats.apply(Event::New(first.clone()));
        first.sender_name = None;
        chats.apply(Event::Edit(first));
        assert_eq!(
            chats.message(1).unwrap().sender_name.as_deref(),
            Some("Author")
        );
    }

    fn page(chats: &mut Chats) -> (u64, i64) {
        let Some(Request::History {
            request,
            position: HistoryPosition::Before(before),
            ..
        }) = chats.start_history_page()
        else {
            panic!("expected a history request");
        };
        (request, before)
    }

    fn response(request: u64, messages: Vec<Message>) -> Event {
        let next_before = messages.iter().map(|message| message.id).min();
        let next_after = messages.iter().map(|message| message.id).max();
        Event::History(
            request,
            Ok(HistoryPage {
                messages,
                next_before,
                next_after,
            }),
        )
    }

    #[test]
    fn unread_open_uses_the_first_incoming_message_after_the_read_cursor() {
        let mut chats = Chats::default();
        chats.apply(Event::Dialog {
            id: -10,
            dialog: Dialog {
                unread: 10,
                can_change_unread: true,
                read_inbox_through: 20,
                top_message: 56,
                ..Dialog::default()
            },
        });
        chats.select(-10);
        chats.prepare_unread_history();
        let Some(Request::History {
            request,
            position: HistoryPosition::Unread(20),
            ..
        }) = chats.start_history_page()
        else {
            panic!("expected an unread history request")
        };
        let mut outgoing = message(21, -10, "outgoing");
        outgoing.outgoing = true;
        let mut service = message(22, -10, "service");
        service.regular = false;
        chats.apply(Event::New(message(57, -10, "live")));
        chats.apply(response(
            request,
            vec![
                message(19, -10, "read"),
                outgoing,
                service,
                message(24, -10, "unread"),
            ],
        ));
        assert_eq!(chats.unread_divider(), Some((24, 10)));
        assert!(chats.message(57).is_none());
        assert!(matches!(
            chats.start_newer_history_page(),
            Some(Request::History {
                position: HistoryPosition::After(24),
                ..
            })
        ));
    }

    #[test]
    fn unread_open_retries_and_merges_new_messages_at_the_live_end() {
        let mut chats = Chats::default();
        chats.apply(Event::Dialog {
            id: -10,
            dialog: Dialog {
                unread: 1,
                can_change_unread: true,
                read_inbox_through: 20,
                top_message: 28,
                ..Dialog::default()
            },
        });
        chats.select(-10);
        chats.prepare_unread_history();
        let Some(Request::History { request, .. }) = chats.start_history_page() else {
            panic!()
        };
        chats.apply(Event::New(message(33, -10, "live")));
        chats.apply(Event::History(request, Err(())));
        let Some(Request::History {
            request,
            position: HistoryPosition::Unread(20),
            ..
        }) = chats.start_history_page()
        else {
            panic!("expected to retry the same unread cursor")
        };
        chats.apply(response(request, vec![message(28, -10, "first unread")]));
        assert!(!chats.historical_view());
        assert_eq!(chats.unread_divider(), Some((28, 1)));
        assert!(chats.message(33).is_some());
        chats.apply(Event::Delete {
            chat: Some(-10),
            ids: vec![28],
        });
        assert_eq!(chats.unread_divider(), Some((33, 1)));
    }

    #[test]
    fn history_response_for_an_old_selection_does_not_change_the_active_chat() {
        let mut chats = Chats::default();
        chats.select(1);
        let (stale, _) = page(&mut chats);
        chats.select(2);
        let (active, _) = page(&mut chats);
        assert!(!chats.apply(response(stale, vec![message(100, 1, "")])));
        assert!(chats.is_loading());
        assert_eq!(chats.message_ids().count(), 0);
        assert!(chats.apply(response(active, vec![message(101, 2, "")])));
        assert!(!chats.is_loading());
        assert_eq!(chats.message_ids().collect::<Vec<_>>(), [101]);
    }

    #[test]
    fn history_preserves_live_messages_edits_and_deletions() {
        let mut chats = Chats::default();
        chats.select(1);
        let (request, _) = page(&mut chats);
        chats.apply(Event::New(message(40, 1, "Live")));
        chats.apply(Event::Edit(message(35, 1, "Edited")));
        chats.apply(Event::Delete {
            chat: Some(1),
            ids: vec![25],
        });
        chats.apply(response(
            request,
            vec![
                message(40, 1, "Old"),
                message(25, 1, "Deleted"),
                message(35, 1, "Old"),
            ],
        ));
        assert_eq!(chats.message_ids().collect::<Vec<_>>(), [35, 40]);
        assert_eq!(chats.message(40).unwrap().text, "Live");
        assert_eq!(chats.message(35).unwrap().text, "Edited");
        let (next, cursor) = page(&mut chats);
        assert_eq!(cursor, 25);
        chats.apply(response(next, vec![]));
        assert!(chats.history_complete());
    }

    #[test]
    fn a_page_of_unavailable_messages_still_advances_history() {
        let mut chats = Chats::default();
        chats.select(1);
        let (request, _) = page(&mut chats);
        chats.apply(Event::History(
            request,
            Ok(HistoryPage {
                messages: Vec::new(),
                next_before: Some(50),
                next_after: None,
            }),
        ));
        assert_eq!(page(&mut chats).1, 50);
    }

    #[test]
    fn bulk_unpin_wins_over_pending_history_but_keeps_new_pin_updates() {
        let mut chats = Chats::default();
        chats.select(1);
        let (history, _) = page(&mut chats);
        let mut existing = message(5, 1, "Pinned");
        existing.pinned = true;
        chats.apply(Event::New(existing.clone()));
        chats.clear_message_pins(1);
        assert!(!chats.message(5).unwrap().pinned);
        chats.update_message_pins(1, &[6], true);
        let mut stale = message(4, 1, "Old pin");
        stale.pinned = true;
        chats.apply(response(
            history,
            vec![stale, existing, message(6, 1, "New pin")],
        ));
        assert!(!chats.message(4).unwrap().pinned);
        assert!(!chats.message(5).unwrap().pinned);
        assert!(chats.message(6).unwrap().pinned);
    }

    #[test]
    fn cancelled_message_jump_cannot_replace_the_open_history() {
        let mut chats = Chats::default();
        chats.select(1);
        chats.apply(Event::New(message(100, 1, "Latest")));
        let old_target = MessageKey { chat: 1, id: 20 };
        let Some(Request::History {
            request: old_request,
            ..
        }) = chats.start_history_jump(old_target, None)
        else {
            panic!("expected history jump");
        };
        chats.cancel_history_jump(old_target);
        let next_target = MessageKey { chat: 1, id: 30 };
        let Some(Request::History {
            request: next_request,
            ..
        }) = chats.start_history_jump(next_target, None)
        else {
            panic!("expected the new search target");
        };
        assert!(!chats.apply(response(old_request, vec![message(20, 1, "Old")])));
        assert_eq!(chats.message_ids().collect::<Vec<_>>(), [100]);
        assert!(chats.apply(response(next_request, vec![message(30, 1, "Match")])));
        assert_eq!(chats.message_ids().collect::<Vec<_>>(), [30]);
    }

    #[test]
    fn history_jump_keeps_the_current_page_when_the_target_disappears() {
        let mut chats = Chats::default();
        chats.select(1);
        chats.apply(Event::New(message(100, 1, "Latest")));
        let (stale, _) = page(&mut chats);
        let target = MessageKey { chat: 1, id: 20 };
        let Some(Request::History {
            request,
            position: HistoryPosition::Around(20),
            ..
        }) = chats.start_history_jump(target, None)
        else {
            panic!("expected history around the reply");
        };
        assert!(!chats.apply(response(stale, vec![message(99, 1, "")])));
        chats.apply(Event::Delete {
            chat: None,
            ids: vec![20],
        });
        assert!(chats.apply(response(request, vec![message(20, 1, "")])));
        assert_eq!(chats.message_ids().collect::<Vec<_>>(), [100]);
        assert!(!chats.historical_view());
        assert!(chats.history_target().is_none());
    }

    #[test]
    fn history_jump_opens_an_older_page_without_mixing_in_the_live_tail() {
        let mut chats = Chats::default();
        chats.select(1);
        chats.apply(Event::New(message(100, 1, "Latest")));
        let target = MessageKey { chat: 1, id: 20 };
        let Some(Request::History { request, .. }) = chats.start_history_jump(target, None) else {
            panic!("expected history around the reply");
        };
        chats.apply(Event::Edit(message(20, 1, "Edited")));
        assert!(chats.apply(response(
            request,
            vec![message(15, 1, ""), message(20, 1, "Old")]
        )));
        assert!(chats.historical_view());
        assert!(!chats.apply(Event::New(message(101, 1, "Live"))));
        assert_eq!(chats.message_ids().collect::<Vec<_>>(), [15, 20]);
        assert_eq!(chats.message(20).unwrap().text, "Edited");
        assert_eq!(page(&mut chats).1, 15);
        chats.select(1);
        assert!(!chats.historical_view());
        assert_eq!(page(&mut chats).1, 0);
    }

    #[test]
    fn newer_history_retries_and_advances_past_unavailable_messages() {
        let mut chats = Chats::default();
        chats.select(1);
        let target = MessageKey { chat: 1, id: 20 };
        let Some(Request::History { request, .. }) = chats.start_history_jump(target, None) else {
            panic!("expected history around the original");
        };
        chats.apply(response(
            request,
            vec![message(10, 1, ""), message(20, 1, "")],
        ));
        let Some(Request::History {
            request,
            position: HistoryPosition::After(20),
            ..
        }) = chats.start_newer_history_page()
        else {
            panic!("expected a page after the newest loaded message");
        };
        assert!(chats.start_history_page().is_none());
        chats.apply(Event::History(request, Err(())));
        let Some(Request::History {
            request,
            position: HistoryPosition::After(20),
            ..
        }) = chats.start_newer_history_page()
        else {
            panic!("expected retry with the same cursor");
        };
        chats.apply(Event::History(
            request,
            Ok(HistoryPage {
                messages: Vec::new(),
                next_before: Some(21),
                next_after: Some(30),
            }),
        ));
        let Some(Request::History {
            request,
            position: HistoryPosition::After(30),
            ..
        }) = chats.start_newer_history_page()
        else {
            panic!("expected the cursor to advance despite an empty visible page");
        };
        chats.apply(response(request, vec![message(35, 1, "")]));
        assert_eq!(chats.message_ids().collect::<Vec<_>>(), [10, 20, 35]);
        assert_eq!(page(&mut chats).1, 10);
    }

    #[test]
    fn finishing_newer_history_reconnects_live_updates_without_resurrecting_deletions() {
        let mut chats = Chats::default();
        chats.select(1);
        let Some(Request::History { request, .. }) =
            chats.start_history_jump(MessageKey { chat: 1, id: 20 }, None)
        else {
            panic!("expected history around the original");
        };
        chats.apply(response(request, vec![message(20, 1, "")]));
        let Some(Request::History { request, .. }) = chats.start_newer_history_page() else {
            panic!("expected a newer page");
        };
        chats.apply(Event::New(message(25, 1, "Deleted")));
        chats.apply(Event::Delete {
            chat: None,
            ids: vec![25],
        });
        chats.apply(Event::Edit(message(30, 1, "Updated")));
        chats.apply(Event::New(message(30, 1, "Old")));
        assert_eq!(chats.message_ids().collect::<Vec<_>>(), [20]);
        chats.apply(response(request, Vec::new()));
        assert!(!chats.historical_view());
        assert!(chats.start_newer_history_page().is_none());
        assert_eq!(chats.message(30).unwrap().text, "Updated");
        chats.apply(Event::New(message(35, 1, "Live")));
        assert_eq!(chats.message_ids().collect::<Vec<_>>(), [20, 30, 35]);
    }

    #[test]
    fn reply_returns_follow_successful_jumps_in_reverse_order() {
        let mut chats = Chats::default();
        chats.select(1);
        let newest = MessageKey { chat: 1, id: 100 };
        let middle = MessageKey { chat: 1, id: 50 };
        let oldest = MessageKey { chat: 1, id: 20 };
        chats.record_message_jump(middle, Some(newest));
        assert_eq!(chats.reply_return().map(|message| message.id), Some(100));

        let Some(Request::History { request, .. }) = chats.start_history_jump(oldest, Some(middle))
        else {
            panic!("expected history around the original");
        };
        chats.apply(Event::History(request, Err(())));
        assert_eq!(chats.reply_return().map(|message| message.id), Some(100));

        let Some(Request::History { request, .. }) = chats.start_history_jump(oldest, Some(middle))
        else {
            panic!("expected the jump to be retryable");
        };
        chats.apply(response(request, vec![message(20, 1, "")]));
        assert_eq!(chats.reply_return().map(|message| message.id), Some(50));
        chats.record_message_jump(middle, None);
        assert_eq!(chats.reply_return().map(|message| message.id), Some(100));

        let Some(Request::History { request, .. }) = chats.start_history_jump(newest, None) else {
            panic!("expected history around the reply");
        };
        chats.apply(response(request, vec![message(100, 1, "")]));
        assert!(chats.reply_return().is_none());
    }

    #[test]
    fn reply_returns_are_discarded_after_deletion_or_scrolling_past_them() {
        let mut chats = Chats::default();
        let channel = -1_000_000_000_001;
        chats.select(channel);
        let newest = MessageKey {
            chat: channel,
            id: 100,
        };
        let middle = MessageKey {
            chat: channel,
            id: 50,
        };
        let oldest = MessageKey {
            chat: channel,
            id: 20,
        };
        chats.record_message_jump(middle, Some(newest));
        chats.record_message_jump(oldest, Some(middle));
        assert!(!chats.apply(Event::Delete {
            chat: None,
            ids: vec![50]
        }));
        assert_eq!(chats.reply_return().map(|message| message.id), Some(50));
        assert!(chats.apply(Event::Delete {
            chat: Some(channel),
            ids: vec![50]
        }));
        assert_eq!(chats.reply_return().map(|message| message.id), Some(100));
        assert!(!chats.discard_passed_replies(100));
        assert!(chats.discard_passed_replies(101));
        assert!(chats.reply_return().is_none());
    }

    #[test]
    fn copying_and_saving_respect_message_and_chat_protection() {
        let mut chats = Chats::default();
        chats.select(-10);
        let mut item = message(3, -10, "report.pdf · Caption");
        item.copy_text = Some("Caption".into());
        item.document = Some(MessageDocument {
            audio: None,
            id: 25,
            name: "report.pdf".into(),
            size: 12,
            is_audio: false,
            is_video: false,
        });
        let target = item.key();
        chats.apply(Event::Dialog {
            id: -10,
            dialog: Dialog::default(),
        });
        chats.apply(Event::New(item.clone()));
        assert_eq!(chats.copy_text(target), Some("Caption"));
        assert!(chats.can_save_message(target));
        assert_eq!(chats.downloadable_document(target).unwrap().id, 25);
        item.sharing_restricted = true;
        chats.apply(Event::Edit(item.clone()));
        assert!(chats.copy_text(target).is_none());
        assert!(!chats.can_save_message(target));
        assert!(chats.downloadable_document(target).is_none());
        item.sharing_restricted = false;
        item.ephemeral_media = true;
        chats.apply(Event::Edit(item.clone()));
        assert!(chats.copy_text(target).is_none());
        assert!(!chats.can_save_message(target));
        assert!(chats.downloadable_document(target).is_none());
        item.ephemeral_media = false;
        chats.apply(Event::Edit(item));
        chats.apply(Event::Dialog {
            id: -10,
            dialog: Dialog {
                sharing_restricted: true,
                ..Dialog::default()
            },
        });
        assert!(chats.copy_text(target).is_none());
        assert!(!chats.can_save_message(target));
        assert!(chats.downloadable_document(target).is_none());
    }

    #[test]
    fn a_replaced_or_protected_photo_cannot_be_exported_from_an_old_viewer() {
        let mut chats = Chats::default();
        chats.select(-10);
        chats.apply(Event::Dialog {
            id: -10,
            dialog: Dialog::default(),
        });
        let mut item = message(3, -10, "Photo");
        let key = PhotoKey {
            message: item.key(),
            id: 25,
        };
        item.photo = Some(Box::new(MessagePhoto {
            id: key.id,
            width: 800,
            height: 600,
            size: 12,
            spoiler: false,
            preview: true,
        }));
        chats.apply(Event::New(item.clone()));
        assert!(chats.shareable_photo(key).is_some());

        item.sharing_restricted = true;
        chats.apply(Event::Edit(item.clone()));
        assert!(chats.photo_at(key).is_some());
        assert!(chats.shareable_photo(key).is_none());

        item.sharing_restricted = false;
        item.photo.as_mut().unwrap().id = 26;
        chats.apply(Event::Edit(item));
        assert!(chats.photo_at(key).is_none());
        assert!(chats.shareable_photo(PhotoKey { id: 26, ..key }).is_some());
    }

    #[test]
    fn channel_links_use_the_public_username_or_the_members_only_path() {
        let mut chats = Chats::default();
        let channel = -1_000_000_000_123;
        chats.select(channel);
        chats.apply(Event::Dialog {
            id: channel,
            dialog: Dialog {
                broadcast: true,
                link_username: Some("example".into()),
                ..Dialog::default()
            },
        });
        let item = message(345, channel, "Post");
        let target = item.key();
        chats.apply(Event::New(item));
        assert_eq!(chats.link_label(target), Some("Copy Post Link"));
        assert_eq!(
            chats.message_link(target, false).as_deref(),
            Some("https://t.me/example/345")
        );
        assert_eq!(
            chats.message_link(target, true).as_deref(),
            Some("https://t.me/c/123/345")
        );
        chats.select(10);
        assert!(chats.message_link(target, false).is_none());
    }

    #[test]
    fn private_revocation_honors_the_inbox_flag_time_limit_and_dice_delay() {
        let peer = RevokePeer::User {
            first_name: "Alice".into(),
        };
        let limits = RevokeLimits::default();
        let mut item = message(3, 10, "Message");
        item.date = 100;
        assert!(!item.can_revoke(&peer, &limits, 101));
        let limits = RevokeLimits {
            private_inbox: true,
            ..limits
        };
        assert!(item.can_revoke(&peer, &limits, 101));
        assert!(!item.can_revoke(&peer, &limits, 100 + 172_800));
        item.dice = true;
        assert!(!item.can_revoke(&peer, &limits, 100 + 86_399));
        assert!(item.can_revoke(&peer, &limits, 100 + 86_400));
    }

    #[test]
    fn basic_group_revocation_checks_incoming_permissions_and_uses_its_own_time_limit() {
        let member = RevokePeer::Group {
            can_delete_incoming: false,
        };
        let admin = RevokePeer::Group {
            can_delete_incoming: true,
        };
        let limits = RevokeLimits {
            group_seconds: 10,
            ..RevokeLimits::default()
        };
        let mut item = message(3, -10, "Message");
        assert!(!item.can_revoke(&member, &limits, 9));
        assert!(item.can_revoke(&admin, &limits, 9));
        item.outgoing = true;
        assert!(item.can_revoke(&member, &limits, 9));
        assert!(!item.can_revoke(&admin, &limits, 10));
        item.post = true;
        assert!(!item.can_revoke(&admin, &limits, 9));
    }

    #[test]
    fn account_wide_deletions_do_not_remove_channel_messages_with_the_same_id() {
        let mut chats = Chats::default();
        let channel = -1_000_000_000_001;
        chats.select(channel);
        chats.apply(Event::New(message(1, channel, "Channel")));
        assert!(!chats.apply(Event::Delete {
            chat: None,
            ids: vec![1]
        }));
        assert!(chats.message(1).is_some());
        assert!(chats.apply(Event::Delete {
            chat: Some(channel),
            ids: vec![1]
        }));
        assert!(chats.message(1).is_none());
    }

    #[test]
    fn reply_and_action_targets_use_the_chat_as_well_as_the_message_id() {
        let first = -1_000_000_000_001;
        let second = -1_000_000_000_002;
        let reply_target = MessageKey { chat: first, id: 2 };
        let mut chats = Chats::default();
        chats.select(first);
        chats.apply(Event::New(message(2, first, "first channel")));
        assert!(chats.message_at(reply_target).is_some());
        chats.select(second);
        chats.apply(Event::New(message(2, second, "second channel")));
        assert!(chats.message_at(reply_target).is_none());
        assert!(!chats.apply(Event::Delete {
            chat: Some(first),
            ids: vec![2]
        }));
        assert_eq!(chats.message(2).unwrap().text, "second channel");
    }

    #[test]
    fn lists_keep_independent_order_and_completion() {
        let mut chats = Chats::default();
        assert!(matches!(
            chats.start_list_page(),
            Some(Request::List(ChatList::Main))
        ));
        assert!(chats.start_list_page().is_none());
        chats.select_list(ChatList::Archive);
        assert!(chats.start_list_page().is_some());
        chats.apply(Event::List(ChatList::Main, PageState::Complete));
        assert_eq!(chats.list_state(), PageState::Loading);
        chats.apply(Event::List(ChatList::Archive, PageState::Available));
        for (id, list, order) in [
            (1, ChatList::Archive, 100),
            (2, ChatList::Archive, 200),
            (3, ChatList::Main, 100),
        ] {
            chats.apply(Event::Dialog {
                id,
                dialog: Dialog {
                    title: id.to_string(),
                    positions: [(list, order)].into(),
                    ..Dialog::default()
                },
            });
        }
        assert_eq!(chats.row_ids(), [2, 1]);
        chats.select_list(ChatList::Main);
        assert_eq!(chats.list_state(), PageState::Complete);
        assert_eq!(chats.row_ids(), [3]);
    }

    #[test]
    fn hiding_a_caption_also_hides_the_sender_and_showing_the_sender_restores_the_caption() {
        let hidden = ForwardOptions::Preserve.with_caption(false);
        assert_eq!(hidden, ForwardOptions::HideSenderAndCaption);
        assert_eq!(hidden.with_caption(true), ForwardOptions::HideSender);
        assert_eq!(hidden.with_sender(true), ForwardOptions::Preserve);
    }

    #[test]
    fn forwarding_shows_archived_chats_after_the_main_list_and_honors_folder_order() {
        let mut chats = Chats::default();
        let folder = ChatList::Folder(4);
        for (id, positions) in [
            (10, [(ChatList::Main, 5), (folder, 7)]),
            (20, [(ChatList::Archive, 90), (folder, 21)]),
            (30, [(ChatList::Main, 15), (folder, 13)]),
        ] {
            chats.apply(Event::Dialog {
                id,
                dialog: Dialog {
                    positions: positions.into(),
                    ..Dialog::default()
                },
            });
        }
        assert_eq!(chats.forward_recipient_ids(ChatList::Main), [30, 10, 20]);
        assert_eq!(chats.forward_recipient_ids(ChatList::Archive), [20]);
        assert_eq!(chats.forward_recipient_ids(folder), [20, 30, 10]);
    }

    #[test]
    fn tracks_dialog_and_sender_avatar_ids_and_invalidates_updates() {
        let mut chats = Chats::default();
        chats.apply(Event::Dialog {
            id: 42,
            dialog: Dialog {
                avatar_photo_id: Some(1001),
                ..Dialog::default()
            },
        });
        assert_eq!(chats.avatar_photo_id(42), Some(1001));

        // Group message sender outside dialog list
        let mut msg = message(5, -100, "hello");
        msg.sender = Some(777);
        msg.sender_photo_id = Some(2002);
        chats.apply(Event::New(msg));
        assert_eq!(chats.avatar_photo_id(777), Some(2002));

        // Peer removes avatar -> None supersedes cached photo_id
        chats.apply(Event::Dialog {
            id: 42,
            dialog: Dialog {
                avatar_photo_id: None,
                ..Dialog::default()
            },
        });
        assert_eq!(chats.avatar_photo_id(42), None);
    }

    #[test]
    fn formats_self_profile_name_phone_and_username() {
        let profile = SelfProfile {
            premium: false,
            id: 1,
            first_name: "Alice".into(),
            last_name: "Smith".into(),
            phone: "15551234567".into(),
            username: "alice".into(),
            collectible_usernames: vec![],
            bio: String::new(),
            photo_id: Some(99),
        };
        assert_eq!(profile.full_name(), "Alice Smith");
        assert_eq!(profile.formatted_phone(), "+15551234567");
        assert_eq!(profile.display_username().as_deref(), Some("@alice"));
    }

    #[test]
    fn resolves_live_subtitles_and_reaction_updates() {
        let mut chats = Chats::default();
        chats.apply(Event::Dialog {
            id: 42,
            dialog: Dialog {
                kind: ChatKind::User,
                status: PeerStatus::Online(2_000),
                ..Dialog::default()
            },
        });
        assert_eq!(chats.subtitle_for(42, 1_500), Some(("online".into(), true)));
        chats.apply(Event::PeerStatusUpdated {
            user_id: 42,
            status: PeerStatus::Recently,
        });
        assert_eq!(
            chats.subtitle_for(42, 1_500),
            Some(("last seen recently".into(), false))
        );

        chats.apply(Event::Dialog {
            id: -100,
            dialog: Dialog {
                kind: ChatKind::Group,
                participants_count: Some(25),
                ..Dialog::default()
            },
        });
        chats.apply(Event::PeerInfoLoaded(
            -100,
            Ok(PeerFullInfo {
                participants_count: Some(25),
                online_count: Some(4),
                ..PeerFullInfo::default()
            }),
        ));
        assert_eq!(
            chats.subtitle_for(-100, 1_500),
            Some(("25 members, 4 online".into(), false))
        );

        chats.select(-100);
        chats.apply(Event::New(message(10, -100, "hello")));
        chats.apply(Event::MessageReactionsUpdated {
            chat: -100,
            message_id: 10,
            reactions: vec![MessageReaction {
                id: ReactionId::Emoji("👍".into()),
                count: 3,
                chosen: true,
            }],
        });
        let updated = chats.message(10).unwrap();
        assert_eq!(updated.reactions.len(), 1);
        assert_eq!(updated.reactions[0].id, ReactionId::Emoji("👍".into()));
        assert_eq!(updated.reactions[0].count, 3);
        assert!(updated.reactions[0].chosen);
    }

    #[test]
    fn tracks_typing_activity_expiry_and_online_status_badge() {
        let mut chats = Chats::default();
        chats.apply(Event::Dialog {
            id: 7,
            dialog: Dialog {
                title: "Alice".into(),
                kind: ChatKind::User,
                status: PeerStatus::Online(2_000),
                ..Dialog::default()
            },
        });
        assert!(chats.is_peer_online(7, 1_500));
        assert!(!chats.is_peer_online(7, 2_500));

        chats.apply(Event::PeerTyping {
            chat: 7,
            sender: Some(7),
            action: Some("typing…"),
            expires_at: 1_506,
        });
        assert_eq!(chats.subtitle_for(7, 1_502), Some(("typing…".into(), true)));
        assert_eq!(chats.typing_label_for(7, 1_502).as_deref(), Some("typing…"));
        assert!(chats.prune_expired_typing(1_506));
        assert_eq!(chats.typing_label_for(7, 1_506), None);
        assert_eq!(chats.subtitle_for(7, 1_506), Some(("online".into(), true)));
    }
}
