# Phoenixgram

A Windows Telegram Desktop port written in Rust with GPUI. Phoenixgram connects directly to Telegram over MTProto using Grammers 0.12.0 and its generated layer 233 API.

**Desktop reference** — official Telegram Desktop **v7.5.1**, commit ba156448df18114601c1ede75cfc7a654a553ed1. See the [porting map](docs/PORTING.md) and [agent guide](AGENTS.md).

## Development setup

Install Rust 1.100 or newer on the Windows x64 MSVC toolchain, PowerShell 7, and Visual Studio with Desktop development with C++. Phoenixgram pins GPUI Kit 0.12.0 and uses its locked GPUI backend, gpui-pre 0.3.15. From the Phoenixgram directory, run:

~~~powershell
cargo fmt --all -- --check
cargo check --locked
cargo clippy --locked -- -D warnings
cargo test --locked
cargo build --locked
~~~

For source comparison, recreate the sibling reference checkout from the parent directory:

~~~powershell
git -c core.longpaths=true clone --branch v7.5.1 --depth 1 --recurse-submodules https://github.com/telegramdesktop/tdesktop.git tdesktop-original
git -C tdesktop-original/Telegram/ThirdParty/nova-safe -c core.longpaths=true submodule update --init --checkout --depth 1 -- tests/test262
git -C tdesktop-original/Telegram/ThirdParty/widget-sandbox/packages/ios/Sources/CQuickJS/quickjs -c core.longpaths=true submodule update --init --checkout --depth 1 -- test262
~~~

## Sign-in and local profiles

Phoenixgram runs directly from the executable or via `cargo run --locked`. It defaults to the public development credentials from the pinned Telegram Desktop `TDESKTOP_API_TEST` configuration. Telegram rate limits this shared pair.

Set both `PHOENIXGRAM_API_ID` and `PHOENIXGRAM_API_HASH` to use your own [Telegram application credentials](https://core.telegram.org/api/obtaining_api_id). Set `PHOENIXGRAM_TEST_API=1` to connect to the test data centers with a test account.

The MTProto profiles live in `%LOCALAPPDATA%\Phoenixgram\data\mtproto\production` and `%LOCALAPPDATA%\Phoenixgram\data\mtproto\test`. Windows DPAPI encrypts each session for the current Windows user. `PHOENIXGRAM_DATABASE_KEY` can supply additional entropy as base64. Use the same Windows account, API ID, and database key when reopening the profile. A profile is open in one Phoenixgram instance at a time.

Users of the former TDLib build need to sign in once to create an MTProto session. The old TDLib databases remain on disk in their existing directories.

## Current implementation

Phoenixgram renders all interface text with Telegram Desktop's bundled Open Sans (`assets/fonts`, SIL OFL 1.1) at the upstream 13 px base size and font-height line metrics, and formats dates and times with the Windows short date and time patterns like `QLocale::ShortFormat`. It mirrors Telegram Desktop v7.5.1's integrated 24 px Windows title (official 36 x 24 minimize, maximize or restore, and close buttons), Day and Night palettes, layout geometry, official icon masks (resampled with Lanczos3 at the window's physical DPI scale), official folder rail SVGs (matched to folder icons/rules with unread badges and a bottom **Edit** shortcut), and patterned wallpapers. Drag the divider between the chat list and conversation to resize the sidebar (`260–540 px`). Peer avatars and sticker/GIF previews persist in profile-isolated bounded disk caches (`%LOCALAPPDATA%\Phoenixgram\data\mtproto\{production|test}\cache`, manageable under **Settings → Data and Storage**), prefetch eagerly when dialogs load, refresh automatically when a peer's `photo_id` changes, and render with 1:1 physical-pixel Lanczos3 resampling. Dialog rows show live online status dots, official verified badges, group/channel/bot icons, red persistent `Draft:` previews, and real-time typing activity. Drag and drop any file onto the conversation pane to attach it directly. Archived chats appear as Telegram Desktop's folder row at the top of All chats and in the main menu, not in the folder rail. The media viewer follows `OverlayWidget`: "Photo N of M" from the chat's photo and video overview, sender and date footer, caption, rotate, save, and more controls that fade out after 1.1 s without pointer movement. Documents and voice messages use the system handler after download. Videos open in the built-in viewer.

Emoji use Telegram Desktop's own Apple-style sprites (`assets/emoji/emoji_1…8.webp`, tile order generated from `lib_ui/emoji.txt` by `scripts/emoji_codegen.py`, a port of `codegen/emoji`) in message text, dialog rows, names, replies, reactions, notifications, and the emoji panel. Messages of one to three emoji render as frameless large emoji (`LargeEmoji`). The emoji tab of the composer panel follows `EmojiListWidget`: recent emoji with Telegram's rating order, seven category sections, the category footer, and a right-click skin tone picker whose choice is remembered. Typing `:query` or a single keyword suggests emoji (`SuggestionsController`) from the server keyword packs (`messages.getEmojiKeywords`, cached per profile under `emoji_keywords/`) for English, the Windows language, and the keyboard layout languages, plus the legacy `:shortcode:` list; Enter picks a highlighted suggestion and Escape hides the strip.

Custom (premium) emoji follow `Data::CustomEmojiManager`: painting one registers its document, Phoenixgram resolves new IDs in batches of up to 100 through `messages.getCustomEmojiDocuments`, caches the TGS, WebM, or WebP file under the profile's `cache/animations`, and plays it in message text (20 px, `AdjustCustomEmojiSize`), large emoji-only messages, and reaction pills. While a file loads, the document's `photoPathSize` outline is painted in the text color at one eighth of its alpha, and `text_color` emoji are tinted with the surrounding text color. Names show Telegram's `PeerBadge`: SCAM and FAKE labels, the emoji status (played twice, `kPlayStatusLimit`), the verified check, or the Premium star in chat list rows, the chat top bar, and the profile panel, plus the sender's emoji status or star after group author names. Settings → Battery and Animations adds **Autoplay in messages** and **Autoplay in premium status**; when off, the first frame stays. Phoenixgram shows no sponsored messages or other advertising.

Videos and GIFs open in the media viewer instead of the system player (`OverlayWidget` with `PlaybackControls`). The file is downloaded into the profile media cache, then Windows Media Foundation (`IMFMediaEngine`) plays it with sound. The 480 x 72 controller has play and pause, the played and remaining time with a seek slider, volume with mute, the speed menu (0.5x to 2x, remembered like the volume), and full screen. Space or K toggles playback, Left and Right seek 5 s, J and L seek 10 s, Ctrl+Enter toggles full screen, and a double click on the video toggles full screen. In the photo and video viewer, Ctrl+wheel zooms around the pointer, while Ctrl+= and Ctrl+- zoom around the center (up to 8x). Ctrl+0 or the middle button toggles actual and fitted size. Drag to pan zoomed media. Use Rotate to turn a photo by a quarter turn in the viewer. A plain wheel or the side arrows move through the chat's photos and videos. A click outside the video, or anywhere on a photo that is not a drag, closes the viewer. Right-click opens Telegram's menu: Go To Message, Copy (Copy Frame for videos), Forward, Delete, and Save As.

Animated stickers and emoji (TGS, rendered by `src/lottie.rs` on `tiny-skia`), GIFs (MP4), and video stickers (WebM, both decoded with Windows Media Foundation) play inline while visible and are cached in `cache/animations`. **Settings → Battery and Animations** holds Telegram's power-saving switches: sticker autoplay, GIF autoplay, and interface animations. Telegram ignores the Windows "Animation effects" switch, and so does Phoenixgram.

Incoming messages from unmuted chats, and mentions or replies to you in muted groups unless their sender is muted too (`computeSkipState`), show custom popups modeled on Telegram Desktop (`Window::Notifications::Default`), not native Windows toasts: 320 × 80 above the taskbar, newest at the bottom, a "Hide all" bar above two or more, the chat photo, type icon, name, and two-line preview, an always visible close button, and on hover a REPLY button that opens an inline reply field. Popups wait 3 s, fade out over 4 s, and stop fading while hovered. Turn them off under **Settings → Notifications and Sounds → Desktop notifications**. Use **Name** and **Text** below the switches to control what appears in the sample and in open popups. Hiding text disables inline replies. Hiding names also replaces the chat photo with the Phoenixgram logo. Each alert also plays Telegram's `msg_incoming.mp3` for chats with sound (not for messages sent silently) and flashes the taskbar button while Phoenixgram is in the background, at most once per 500 ms (`kMinimalAlertDelay`); **Allow sound** and **Flash the taskbar icon** switch them off. Like Telegram on Windows, sounds stay quiet when nobody is present or a presentation is running, and popups and taskbar flashes are suppressed during presentations and full-screen Direct3D sessions (`SHQueryUserNotificationState`). Right-click the archive row to collapse it into a 37 px bar or move it to the main menu (right-click the menu entry to bring it back).

Right-click a chat row or open the conversation header menu to archive or unarchive the chat, pin or unpin it, or mark it read or unread. Pinning from a custom folder changes that folder's order. Sent messages show one check, and read messages show two.

Opening a chat with unread messages loads history around the first unread message and shows an unread divider. The down arrow shows the remaining unread count when it is visible. Incoming messages that are visible in the active conversation are marked read.

The same menus let you mute notifications for a preset or custom duration, mute forever, unmute, and toggle Telegram notification sound. Muted chats use the gray unread badge. Folders that exclude muted chats update as preferences change and timed mutes expire.

Use the sidebar search to find chats and messages across the account. Open a message result to jump to its conversation.

Click the conversation title or the top-bar info button to open the right-hand **User Info** / **Group Info** / **Channel Info** column with live online/last-seen status or member counts, a clickable avatar lightbox, copyable phone, bio/description, usernames, and invite links, a notifications toggle, a Shared Media photo grid from the loaded conversation, clickable group members, and user blocking/unblocking.

Click a group sender's name or avatar, a member in Group Info, or a user mention to inspect their profile alongside the current conversation. Use the back arrow to return to the chat's info panel. When the three columns no longer fit, the profile opens above the chat. Press Escape or click the dimmed area to close it. Bot profiles expose Help and Settings when the bot advertises those commands, plus a privacy policy action.

In an empty bot chat, use **Start**. Type `/` in a bot chat or group to filter available commands. Use Up and Down to select a command, Tab to insert it for editing, Enter or a click to send it, and Escape to dismiss suggestions. Group commands include the bot username. Text reply keyboards can be hidden and reopened. Inline buttons support callback answers, confirmed web links, profile links and copying text. Buttons that require unsupported permissions or flows stay disabled.

For multiple-choice polls, select answers and press **Vote**. Right-click a vote in an eligible poll to choose **Retract vote**. Checklists support checking and unchecking permitted items. Voice messages show waveforms, music shows track information, and video messages have round previews. Contact cards offer phone copying and linked profiles. Location and venue cards open a map link after confirmation. Call records, service events, games, dice and invoices have history presentations. See [the porting map](docs/PORTING.md) for the limits of each interaction.

Group history displays incoming author names with Telegram's per-peer name colors and grouped avatars. Messages render rich text entities (bold, italic, underline, strikethrough, inline/block monospace code, clickable links/mentions, and toggleable spoilers), 2-line peer-colored reply blocks, interactive polls (vote via `messages.sendVote` with live percentage bars and `updateMessagePoll`), File/Voice/Video attachment cards (`44 px` action circle, filename, formatted size), frameless WebP/PNG/thumbnail stickers, GIF previews, multi-photo albums as unified mosaic grids, and emoji reaction pills with a quick-reaction menu. Double-click any message bubble to reply immediately. Use the composer's **Emoji / Stickers / GIFs** panel to insert emoji or send a recent sticker or saved GIF. When there are fewer than 12 recent stickers, the panel also draws from up to three installed packs. It does not browse the full collection. In a message's context menu, choose **Select** to pick multiple messages and forward them together. For a loaded album, **Forward Album** opens the same recipient picker. Opening an album photo shows the loaded photos as a strip in the viewer.

The top-left menu button opens Telegram Desktop's slide-out main menu drawer with your profile summary, **My Profile**, **New Group** (`messages.createChat`), **New Channel** (`channels.createChannel`), **Contacts** (searchable online-first contact list via `contacts.getContacts`), **Saved Messages**, **Archived Chats**, **Settings**, and a **Night Mode** switch. Settings opens as a centered modal layer over the chat shell with **Chat Settings**, **Data and Storage**, **Notifications and Sounds**, **Privacy and Security**, **Folders**, and **Log Out** (`auth.logOut`). Keyboard shortcuts include `Alt+Up`/`Alt+Down` (previous/next chat), `Ctrl+Tab`/`Ctrl+Shift+Tab` (cycle folders), `Ctrl+0` (Saved Messages), `Ctrl+K` (sidebar search), `Ctrl+,` (Settings), `Ctrl+F` (in-chat search), and `Ctrl+B`/`I`/`Shift+X`/`M`/`P` (composer formatting). Use the back arrow or Escape to move up a page or close the layer.

Open **Settings → My Profile** to edit your first and last name, bio (with 70-character counter), and username (with live availability checks), inspect collectible usernames, or upload, view, and remove your profile photo.

Open **Settings → Folders** to create, edit, reorder, or delete ordinary chat folders. Choose chat types and explicit inclusions or exclusions, or start with a recommended folder from Telegram.

Open **Settings → Notifications and Sounds** to toggle notification defaults for private chats, groups, and channels. Select a category name for mute durations, sound, and its exceptions. Add exceptions from the chat lists, or restore defaults for a chat or a category.

Open **Settings → Privacy and Security → Active sessions** to see signed-in devices and incomplete logins. Select a device for session details, terminate one or all other sessions, or change when inactive sessions expire.

Press Ctrl+F or click the magnifying glass in a conversation to search that chat's messages. The first match opens automatically. Use F3 and Shift+F3 to step through matches, or click the match counter to browse previews. In groups, choose **Show messages from** to filter by a sender, with or without a text query. Use **Jump to date** to select a day on the calendar or enter a date.

Use a message's right-click menu to pin or unpin it when Telegram grants permission. Private pinning can include the other person. Eligible group pins can notify members. Click the pinned banner to jump to the latest pinned message, or open its list to browse older pins and unpin individual messages or all pins in eligible chats.

The sign-in flow handles QR, phone number, login code, two-step verification, and login email challenges. The chat shell loads the main list, archive, and account folders with pagination, searches known and public chats, and loads older messages as you scroll. It sends formatted text (`**bold**`, `__italic__`, `~~strike~~`, `` `code` ``, ```` ```pre``` ````, `||spoiler||` and shortcuts `Ctrl+B`, `Ctrl+I`, `Ctrl+Shift+X`, `Ctrl+Shift+M`, `Ctrl+Shift+P`), emoji via the composer emoji picker, and individual files, broadcasts typing indicators, handles live incoming typing/recording statuses and new/edited/deleted messages, and keeps per-chat drafts in memory. Right-click a message to reply, edit an eligible outgoing message, or delete it with confirmation. In the composer, Up edits the last eligible message when the field is empty, Ctrl+Up and Ctrl+Down move the reply target, and Escape cancels the active reply or edit.

Click a reply preview to jump to and highlight the original message in the same chat. Phoenixgram loads surrounding history when needed. Scroll down to load newer pages and return to the live conversation. The down arrow takes you back through the replies you jumped from, or to the latest messages when there are no return points. Ctrl-click it to go directly to the latest messages.

For eligible messages in private chats and basic groups, the deletion dialog offers a checked option to delete for both sides or for everyone. Clear the checkbox to delete only your copy.

The message menu copies text or captions and direct links for channel and supergroup messages. Hold Ctrl when copying a message link to use the members-only link.

Choose **Forward** to browse chat folders or search Telegram by chat name or username. Selecting a chat opens a forwarding preview in its composer. Click the preview to change the sender or caption options where available. Add a comment if you want, then press **Send**. Selecting **Saved Messages** forwards immediately.

Click a photo to open it in the fullscreen media viewer overlay and use the viewer arrows or Left/Right keys to browse photos in the loaded conversation. Click a covered photo to reveal it first. Eligible photos support **Copy Image** and **Save As…**. When you attach a supported JPEG or PNG, it sends as a photo by default. Select **Send as a document** to upload the original file.

For eligible photos and documents, choose **Save As…** to download them. The progress control stays available if you switch chats and has a cancel button. After saving, the message menu offers **Show in Folder** for the current session. Choose a new filename if the destination already exists.

The offline tests exercise request correlation, reply navigation, folder pins, chat-scoped read receipts, deletion scope, sharing restrictions, message links, rich text entities, reactions, profile username validation, avatar cache deduplication, official icon tinting, wallpaper generation, and Windows session storage. Live account behavior and visual parity remain open for manual review.

## Animations

Motion follows Telegram Desktop's style durations and stays short (at most 200 ms for entrances, Telegram's own timings for longer fades). Shared helpers live in `src/anim.rs`, and every animation follows the **Interface animations** switch in Settings → Battery and Animations (`PowerSaving::kAnimations`), not the Windows animation setting.

| Surface | Animation |
| --- | --- |
| Bot description, Start, command suggestions and keyboards | Fade and rise over 150 ms (`ANIM_FAST_MS`) |
| Opening a peer from a sender, mention or group member | The side panel slides 24 px and fades over 180 ms. The compact profile layer fades over the same duration (`APPEAR_MS`) |
| Message cards, service events and round video previews | Use the history arrival animation and existing thumbnail fade on load |
| Notification sample and Name/Text checks | 150 ms linear expansion and collapse (`slideWrapDuration`), 200 ms fill and check animation (`backgroundCheck`) |
| Main menu, Settings, profile editors, avatar lightbox | Slide and fade in and out (`boxDuration`, `slideDuration`) |
| Folder switch and archive | Horizontal chat list slide (`window_slide_animation.cpp`) |
| Sidebar search | Chat list cross-fade when search starts or ends |
| Opening a chat | Conversation fades in |
| Live messages | New incoming messages rise 10 px and fade in; sent messages rise 28 px from the field |
| Deleted messages | Dissolve from the leading edge while drifting up and right (`ThanosEffect`, 400 ms + 0.15 ms per pixel, at most 600 ms) |
| Emoji suggestions | The strip fades in (`InnerDropdown`) |
| Animated stickers, emoji, GIFs | Loop at their frame rate while visible |
| Video viewer | Opens with a fade; the controller and footer follow the media viewer controls fade and stay while paused |
| Custom emoji and emoji statuses | Loading outline, then the animation; statuses play twice and rest on the first frame |
| Notification popups | Fade in over 150 ms, shift over 150 ms, fade out over 4 s (`easeInCirc`), restore over 150 ms on hover, close over 150 ms; REPLY fades in and out over 200 ms |
| Photos, stickers, GIFs, avatars | Fade in once when their image finishes loading (`fadeWrapDuration`) |
| Typing and other send actions | Three pulsing dots in the dialog row and the chat top bar |
| Reply, edit, and forward bar | Slides up from the message field |
| Join, Mute, Unmute, and restricted bars | Fade in |
| Peer Info panel | Slides in from the right edge and fades in |
| Pinned banner, jump-to-bottom button, emoji picker | Fade and lift in |
| Media viewer | Opens with a fade; footer, caption, arrows, and buttons fade out after 1.1 s without pointer movement (`mediaviewWaitHide`, 600 ms hide, 200 ms show) |
| Message highlight after a jump | Fades in and out |

When adding a feature, give every new panel, bar, popover, list state change, and loaded image a matching short animation, reuse the helpers in `src/anim.rs` or the upstream duration from the relevant `.style` file, and add a row to this table.

## Brand and Desktop assets

[phoenixgram-avatar.png](assets/phoenixgram-avatar.png) is the 512 × 512 fork avatar. The Windows executable embeds the multi-size [Phoenixgram icon](assets/phoenixgram.ico). Both use the white paper plane at its original position and scale from Telegram Desktop's `Telegram/Resources/art/icon512.png`, composited over the Phoenixgram background. To regenerate both assets, use Python with Pillow installed and run `py scripts/render-brand-icon.py` from the project directory.

Official UI icon masks (`assets/icons/*.png`), folder SVGs (`assets/icons/*.svg`), and the default Day wallpaper pattern mask (`assets/wallpaper/default-pattern-mask.png`) are extracted from the pinned sibling Telegram Desktop v7.5.1 checkout. To refresh them after updating the reference checkout, run `py scripts/sync-tdesktop-assets.py` from the project directory.

## License

Phoenixgram is available under GPL-3.0-or-later. See [LICENSE](LICENSE). Grammers is available under MIT or Apache-2.0.
