//! Telegram Desktop history keyboards, command actions and callback feedback.
use crate::{
    Phoenixgram,
    icons::{self, TgIcon},
    session::{
        BotAction, BotAnswer, BotButton, BotColor, BotKeyboard, BotProfile, CallbackKey, ChatKind,
        MessageKey, Request, SendOrigin,
    },
};
use gpui_kit::{
    component::{
        Disableable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        notification::Notification,
        spinner::Spinner,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::collections::HashMap;

struct CommandRow<'a> {
    id: i64,
    name: &'a str,
    command: &'a str,
    description: &'a str,
}

fn command_query(text: &str, cursor: usize) -> bool {
    cursor == text.len()
        && text.len() <= 66
        && text.starts_with('/')
        && text[1..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'@'))
}

fn matching_commands<'a>(
    chat: i64,
    title: &'a str,
    info: &'a crate::session::PeerFullInfo,
    query: &str,
) -> Vec<CommandRow<'a>> {
    let mut result = Vec::new();
    let mut append = |id, name, commands: &'a [(String, String)]| {
        for (command, description) in commands {
            if command
                .get(..query.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(query))
            {
                result.push(CommandRow {
                    id,
                    name,
                    command,
                    description,
                });
            }
        }
    };
    if let Some(profile) = info.bot.as_ref() {
        append(chat, title, &profile.commands);
    }
    for bot in &info.group_bots {
        append(bot.id, &bot.name, &bot.commands);
    }
    result
}

fn next_command(selected: Option<usize>, len: usize, down: bool) -> Option<usize> {
    match selected.filter(|i| *i < len) {
        None if down && len > 0 => Some(0),
        None => len.checked_sub(1),
        Some(i) if down => (i + 1 < len).then_some(i + 1),
        Some(i) => i.checked_sub(1),
    }
}

impl Phoenixgram {
    fn reset_bot_query(&mut self) {
        self.bots.selection = Some(0);
        self.bots.hidden_query = None;
        self.bots.command_scroll.set_offset(Default::default());
    }

    pub(crate) fn update_bot_query(&mut self, cx: &Context<Self>) {
        self.reset_bot_query();
        let Some(chat) = self.chats.selected() else {
            return;
        };
        let input = self.composer.read(cx);
        if self.editing.is_none()
            && self.chats.peer_info(chat).is_none()
            && self
                .chats
                .row(chat)
                .is_some_and(|row| matches!(row.kind, ChatKind::Group | ChatKind::Bot))
            && command_query(&input.value(), input.cursor())
            && self.info_panel.loading.insert(chat)
        {
            self.send(Request::LoadPeerInfo(chat));
        }
    }

    fn bot_suggestions(&self, cx: &App) -> Option<Vec<CommandRow<'_>>> {
        let chat = self.chats.selected()?;
        if self.send_pending
            || self.emoji_picker_open
            || self.editing.is_some()
            || self.attachments.contains_key(&chat)
            || self.forwards.contains_key(&chat)
        {
            return None;
        }
        let info = self.chats.peer_info(chat)?;
        if info.blocked || (info.bot.is_none() && info.group_bots.is_empty()) {
            return None;
        }
        let input = self.composer.read(cx);
        let text = input.value();
        if !input.selected_range().is_empty()
            || !command_query(&text, input.cursor())
            || self.bots.hidden_query.as_deref() == Some(text.as_ref())
        {
            return None;
        }
        let matches = matching_commands(chat, &self.chats.row(chat)?.title, info, &text);
        (!matches.is_empty()).then_some(matches)
    }

    pub(crate) fn move_bot_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(rows) = self.bot_suggestions(cx) else {
            return;
        };
        let selected = next_command(self.bots.selection, rows.len(), down);
        self.bots.selection = selected;
        if let Some(i) = selected {
            self.bots.command_scroll.scroll_to_item(i);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn hide_bot_suggestions(&mut self, cx: &mut Context<Self>) {
        if self.bot_suggestions(cx).is_some() {
            self.bots.hidden_query = Some(self.composer.read(cx).value().to_string());
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub(crate) fn select_bot_command(
        &mut self,
        choice: Option<usize>,
        insert: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = choice.or(self.bots.selection) else {
            return;
        };
        let Some(rows) = self.bot_suggestions(cx) else {
            return;
        };
        let Some(row) = rows.get(index) else { return };
        let text = if insert {
            format!("{} ", row.command)
        } else {
            row.command.to_owned()
        };
        self.composer.update(cx, |input, cx| {
            input.set_selected_range(0..input.cursor(), cx);
            input.replace(text, window, cx);
        });
        if !insert {
            self.send_message(cx);
        }
        self.focus_composer(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn bot_command_list(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let chat = self.chats.selected()?;
        let rows = self.bot_suggestions(cx)?;
        let list = div()
            .id(("bot-commands-list", chat as u64))
            .w_full()
            .max_h(px(180.))
            .flex_shrink_0()
            .bg(crate::theme::window_bg())
            .overflow_y_scroll()
            .track_scroll(&self.bots.command_scroll)
            .children(rows.into_iter().enumerate().map(|(index, row)| {
                let cmd = row.command.to_owned();
                div()
                    .id(("bot-command", index))
                    .h(px(40.))
                    .w_full()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .overflow_hidden()
                    .when(self.bots.selection == Some(index), |row| {
                        row.bg(crate::theme::window_hover())
                    })
                    .hover(|style| style.bg(crate::theme::window_hover()))
                    .child(self.render_peer_avatar_cached(
                        row.id,
                        row.name,
                        false,
                        33.,
                        cx.weak_entity(),
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(crate::theme::window_fg())
                            .child(cmd.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_color(crate::theme::window_subtext())
                            .child(crate::emoji::text_element(row.description.to_owned(), 13.)),
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        if app.chats.selected() == Some(chat)
                            && app
                                .bot_suggestions(cx)
                                .and_then(|rows| rows.get(index).map(|r| r.command))
                                == Some(cmd.as_str())
                        {
                            app.select_bot_command(Some(index), false, window, cx);
                        }
                    }))
            }));
        Some(crate::anim::enter(
            list,
            ("bot-menu", chat as u64),
            0.,
            6.,
            crate::theme::ANIM_FAST_MS,
            cx.reduce_motion(),
        ))
    }
}

#[derive(Default)]
pub(crate) struct BotUi {
    pending: HashMap<CallbackKey, Vec<u8>>,
    answers: HashMap<CallbackKey, CachedAnswer>,
    keyboard: Option<MessageKey>,
    dismissed: HashMap<i64, i64>,
    sending: Option<MessageKey>,
    selection: Option<usize>,
    hidden_query: Option<String>,
    command_scroll: ScrollHandle,
    forced: HashMap<i64, i64>,
}

struct CachedAnswer {
    data: Vec<u8>,
    answer: BotAnswer,
    expires: std::time::Instant,
}

/// ReplyKeyboard::naturalWidth uses the widest label in each row.
pub(crate) fn keyboard_width(rows: &[Vec<BotButton>], cx: &App) -> f32 {
    let mut face = font(crate::theme::UI_FONT_FAMILY);
    face.weight = FontWeight::SEMIBOLD;
    let system = cx.text_system();
    let font_id = system.resolve_font(&face);
    rows.iter()
        .map(|row| {
            let inset = if row.iter().any(|b| {
                matches!(
                    b.action,
                    BotAction::Url(_) | BotAction::Copy(_) | BotAction::Callback(_)
                )
            }) {
                36.
            } else {
                20.
            };
            let widest = row
                .iter()
                .map(|b| {
                    *b.label_width.get_or_init(|| {
                        let display = crate::emoji::Prepared::new(&b.label, 13.).display;
                        let mut width = if b.icon.is_some() { 22. } else { 0. };
                        for c in display.chars() {
                            width += f32::from(system.layout_width(font_id, px(13.), c));
                            if width >= 430. {
                                break;
                            }
                        }
                        width.ceil()
                    })
                })
                .fold(1., f32::max);
            row.len() as f32 * (widest + inset) + row.len().saturating_sub(1) as f32 * 2.
        })
        .fold(0., f32::max)
}

pub(crate) fn confirm_link(url: &str, window: &mut Window, cx: &mut App) {
    if !["https://", "http://"]
        .iter()
        .any(|prefix| url.starts_with(prefix))
        || url.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        window.push_notification(Notification::info("This link is not supported."), cx);
        return;
    }
    let url = url.to_owned();
    window.open_alert_dialog(cx, move |alert, _, _| {
        let url = url.clone();
        alert
            .confirm()
            .centered()
            .title("Open Link")
            .child(url.clone())
            .ok_text("Open")
            .cancel_text("Cancel")
            .on_ok(move |_, _, cx| {
                cx.open_url(&url);
                true
            })
    });
}

fn background(color: BotColor, inline: bool) -> Hsla {
    match (color, inline) {
        (BotColor::Normal, true) => crate::theme::msg_service_bg(),
        (BotColor::Normal, false) => crate::theme::window_hover(),
        (BotColor::Primary, true) => rgba(0x378eaeb3).into(),
        (BotColor::Danger, true) => rgba(0xc9543eb3).into(),
        (BotColor::Success, true) => rgba(0x489d38b3).into(),
        (BotColor::Primary, false) => rgba(0x298acfcc).into(),
        (BotColor::Danger, false) => rgba(0xe05356cc).into(),
        (BotColor::Success, false) => rgba(0x61c752cc).into(),
    }
}

impl Phoenixgram {
    pub(crate) fn reset_bot_controls(&mut self) {
        self.reset_bot_query();
        self.bots.keyboard = None;
        self.bots.answers.clear();
    }

    pub(crate) fn refresh_bot_controls(&mut self, cx: &Context<Self>) {
        let active = self.chats.latest_keyboard();
        let previous = self.bots.keyboard.take();
        if self.chats.historical_view() {
            return;
        }
        let Some(key) = active else {
            return;
        };
        let markup = self
            .chats
            .message_at(key)
            .and_then(|message| message.keyboard.as_deref());
        let drafting = self.send_pending
            || self.editing.is_some()
            || self.forwards.contains_key(&key.chat)
            || self.attachments.contains_key(&key.chat)
            || !self.composer.read(cx).value().trim().is_empty();
        match markup {
            Some(BotKeyboard::ForceReply) => {
                if !drafting
                    && self.bots.forced.get(&key.chat) != Some(&key.id)
                    && !self.replies.contains_key(&key.chat)
                    && !self.chats.answered_since(key)
                {
                    self.bots.forced.insert(key.chat, key.id);
                    self.replies.insert(key.chat, key);
                }
            }
            Some(BotKeyboard::Reply { single_use, .. }) => {
                self.bots.keyboard = Some(key);
                if previous != Some(key)
                    && (drafting || (*single_use && self.chats.answered_since(key)))
                {
                    self.bots.dismissed.insert(key.chat, key.id);
                }
            }
            _ => {}
        }
    }

    fn bot_profile(&self, chat: i64) -> Option<&BotProfile> {
        self.chats.peer_info(chat)?.bot.as_deref()
    }

    pub(crate) fn bot_start_chat(&self) -> Option<i64> {
        let chat = self.chats.selected()?;
        (self.chats.row(chat)?.kind == ChatKind::Bot
            && self.chats.history_complete()
            && !self.first_history_page
            && !self.chats.historical_view()
            && self.history_ids.is_empty()
            && !self.history_page_failed
            && !self.forwards.contains_key(&chat)
            && !self.attachments.contains_key(&chat)
            && !self.chats.peer_info(chat).is_some_and(|p| p.blocked))
        .then_some(chat)
    }

    pub(crate) fn send_bot_text(
        &mut self,
        chat: i64,
        text: String,
        keyboard: Option<MessageKey>,
        cx: &mut Context<Self>,
    ) {
        if self.send_pending
            || self.chats.selected() != Some(chat)
            || text.trim().is_empty()
            || self
                .chats
                .row(chat)
                .is_none_or(|r| r.compose_block().is_some() || r.broadcast)
            || self.chats.peer_info(chat).is_some_and(|p| p.blocked)
        {
            return;
        }
        self.bots.sending = keyboard;
        self.send_pending = true;
        self.error = None;
        self.send(Request::Send {
            origin: SendOrigin::Bot,
            chat,
            text,
            attachment: None,
            reply_to: keyboard.filter(|_| chat < 0).map(|key| key.id),
        });
        cx.notify();
    }

    pub(crate) fn finish_bot_send(&mut self, chat: i64, success: bool, cx: &mut Context<Self>) {
        self.send_pending = false;
        let sending = self.bots.sending.take();
        if success && self.chats.selected() == Some(chat) {
            if let Some(key) = sending
                && let Some(BotKeyboard::Reply {
                    single_use: true, ..
                }) = self
                    .chats
                    .message_at(key)
                    .and_then(|m| m.keyboard.as_deref())
            {
                self.bots.dismissed.insert(chat, key.id);
            }
            if self.chats.historical_view() {
                self.open_history(chat, false, cx);
            } else {
                self.history_scroll.set_follow_mode(FollowMode::Tail);
            }
        }
    }

    fn button_at(&self, key: CallbackKey) -> Option<&BotButton> {
        let rows = match self.chats.message_at(key.target)?.keyboard.as_deref()? {
            BotKeyboard::Inline(rows) => rows,
            BotKeyboard::Reply { rows, .. } if self.bots.keyboard == Some(key.target) => rows,
            _ => return None,
        };
        rows.get(key.row)?.get(key.col)
    }

    fn activate_button(&mut self, key: CallbackKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(button) = self.button_at(key) else {
            return;
        };
        match &button.action {
            BotAction::Callback(data) if !self.bots.pending.contains_key(&key) => {
                if let Some(cached) = self.bots.answers.get(&key)
                    && cached.expires > std::time::Instant::now()
                    && cached.data == *data
                {
                    Self::present_answer(cached.answer.clone(), window, cx);
                    return;
                }
                let data = data.clone();
                self.bots.pending.insert(key, data.clone());
                self.send(Request::BotCallback(key, data));
                cx.notify();
            }
            BotAction::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                window.push_notification(Notification::info("Text copied to clipboard."), cx);
            }
            BotAction::Url(url) => confirm_link(url, window, cx),
            BotAction::Profile(id) => self.show_peer_profile(*id, button.label.clone(), cx),
            BotAction::Text => {
                self.send_bot_text(key.target.chat, button.label.clone(), Some(key.target), cx)
            }
            _ => {}
        }
    }

    pub(crate) fn finish_callback(
        &mut self,
        key: CallbackKey,
        result: Result<BotAnswer, ()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.bots.pending.remove(&key) else {
            return;
        };
        if !matches!(self.button_at(key).map(|b| &b.action), Some(BotAction::Callback(current)) if current == &data)
        {
            return;
        }
        let Ok(answer) = result else {
            window.push_notification(Notification::info("The bot didn’t respond. Try again."), cx);
            return;
        };
        if answer.cache_seconds > 0 {
            let now = std::time::Instant::now();
            self.bots.answers.retain(|_, entry| entry.expires > now);
            if self.bots.answers.len() < 64 {
                self.bots.answers.insert(
                    key,
                    CachedAnswer {
                        data,
                        answer: answer.clone(),
                        expires: now + std::time::Duration::from_secs(answer.cache_seconds as u64),
                    },
                );
            }
        }
        Self::present_answer(answer, window, cx);
    }

    fn present_answer(answer: BotAnswer, window: &mut Window, cx: &mut App) {
        if let Some(text) = answer.text {
            if answer.alert {
                window.open_alert_dialog(cx, move |alert, _, _| {
                    alert.centered().child(text.clone()).ok_text("OK")
                });
            } else {
                window.push_notification(Notification::info(text), cx);
            }
        } else if let Some(url) = answer.url {
            confirm_link(&url, window, cx);
        }
    }

    pub(crate) fn bot_buttons(
        &self,
        target: MessageKey,
        rows: &[Vec<BotButton>],
        inline: bool,
        owner: WeakEntity<Self>,
        cx: &App,
    ) -> AnyElement {
        let gap = if inline { 2. } else { 10. };
        let height = if inline { 36. } else { 38. };
        let size = if inline { 13. } else { 15. };
        let grid = div()
            .flex()
            .flex_col()
            .gap(px(gap))
            .w_full()
            .when(inline, |grid| grid.pt(px(gap)))
            .when(!inline, |grid| {
                grid.p(px(gap)).bg(crate::theme::window_bg())
            })
            .children(rows.iter().enumerate().map(|(row, buttons)| {
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap(px(gap))
                    .h(px(height))
                    .children(buttons.iter().enumerate().map(|(col, b)| {
                        let key = CallbackKey { target, row, col };
                        let busy = self.bots.pending.contains_key(&key);
                        let disabled = matches!(b.action, BotAction::Unavailable)
                            || (!inline && self.send_pending)
                            || !self.selected_messages.is_empty();
                        let fg = if inline || !matches!(b.color, BotColor::Normal) {
                            white()
                        } else {
                            crate::theme::window_bold_foreground()
                        };
                        let icon = match b.action {
                            BotAction::Copy(_) => Some(TgIcon::InlineCopy),
                            BotAction::Url(_) => Some(TgIcon::InlineUrl),
                            _ => None,
                        };
                        let owner = owner.clone();
                        Button::new(SharedString::from(format!(
                            "bot-{}-{}-{row}-{col}",
                            target.chat, target.id
                        )))
                        .ghost()
                        .flex_1()
                        .min_w_0()
                        .h(px(height))
                        .p_0()
                        .disabled(disabled || busy)
                        .accessibility_label(b.label.clone())
                        .child(
                            div()
                                .relative()
                                .size_full()
                                .rounded(px(8.))
                                .overflow_hidden()
                                .bg(background(b.color, inline))
                                .flex()
                                .items_center()
                                .justify_center()
                                .px(px(10.))
                                .gap(px(4.))
                                .text_size(px(size))
                                .text_color(fg)
                                .font_weight(FontWeight::SEMIBOLD)
                                .when_some(b.icon, |el, id| {
                                    el.child(crate::custom_emoji::element(
                                        id,
                                        18.,
                                        fg,
                                        crate::custom_emoji::chat_playback(),
                                    ))
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .child(crate::emoji::text_element(b.label.clone(), size)),
                                )
                                .when_some(icon, |el, icon| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .top(px(4.))
                                            .right(px(4.))
                                            .child(icons::render(icon, fg)),
                                    )
                                })
                                .when(busy, |el| el.child(Spinner::new())),
                        )
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let _ =
                                owner.update(cx, |app, cx| app.activate_button(key, window, cx));
                        })
                    }))
            }));
        crate::anim::enter(
            grid,
            ("bot-keys", target.id as u64),
            0.,
            4.,
            crate::theme::ANIM_FAST_MS,
            cx.reduce_motion(),
        )
    }

    pub(crate) fn bot_description(&self, chat: i64, cx: &App) -> Option<AnyElement> {
        let description = self.bot_profile(chat)?.description.trim();
        if description.is_empty() {
            return None;
        }
        let card = div()
            .mx(px(16.))
            .flex_shrink_0()
            .max_w(px(430.))
            .rounded(px(12.))
            .bg(crate::theme::incoming_message_background())
            .text_color(crate::theme::window_fg())
            .px(px(11.))
            .py(px(8.))
            .text_size(px(13.))
            .line_height(px(18.))
            .child(
                div()
                    .mb(px(8.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("What can this bot do?"),
            )
            .child(crate::emoji::text_element(description.to_owned(), 13.));
        let centered = div().w_full().flex().justify_center().child(card);
        Some(crate::anim::enter(
            centered,
            ("bot-description", chat as u64),
            0.,
            4.,
            crate::theme::ANIM_FAST_MS,
            cx.reduce_motion(),
        ))
    }

    pub(crate) fn bot_controls(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let chat = self.chats.selected()?;
        let key = self.bots.keyboard.filter(|_| !self.chats.historical_view());
        let has_menu = self.composer.read(cx).value().is_empty()
            && self.chats.peer_info(chat).is_some_and(|p| {
                !p.group_bots.is_empty()
                    || p.bot.as_ref().is_some_and(|bot| !bot.commands.is_empty())
            });
        if !has_menu && key.is_none() {
            return None;
        }
        let shown = key.is_some_and(|k| self.bots.dismissed.get(&chat) != Some(&k.id));
        Some(
            div()
                .flex()
                .when(has_menu, |row| {
                    row.child(
                        Button::new("bot-commands")
                            .ghost()
                            .p_0()
                            .size(px(40.))
                            .disabled(self.send_pending)
                            .accessibility_label("Bot commands start")
                            .child(icons::render(
                                TgIcon::BotCommand,
                                crate::theme::menu_icon_fg(),
                            ))
                            .on_click(cx.listener(move |app, _, window, cx| {
                                if app.chats.selected() != Some(chat)
                                    || !app.composer.read(cx).value().is_empty()
                                {
                                    return;
                                }
                                app.composer
                                    .update(cx, |input, cx| input.replace("/", window, cx));
                                app.focus_composer(window, cx);
                                app.emoji_picker_open = false;
                                cx.notify();
                            })),
                    )
                })
                .when_some(key, |row, key| {
                    row.child(
                        Button::new("bot-keyboard")
                            .ghost()
                            .p_0()
                            .size(px(40.))
                            .accessibility_label(if shown {
                                "Hide keyboard"
                            } else {
                                "Show keyboard"
                            })
                            .child(icons::render(
                                if shown {
                                    TgIcon::BotKeyboardHide
                                } else {
                                    TgIcon::BotKeyboard
                                },
                                crate::theme::menu_icon_fg(),
                            ))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if shown {
                                    app.bots.dismissed.insert(chat, key.id);
                                } else {
                                    app.bots.dismissed.remove(&chat);
                                }
                                cx.notify();
                            })),
                    )
                })
                .into_any_element(),
        )
    }

    pub(crate) fn bot_panel(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let chat = self.chats.selected()?;
        let scroll = div()
            .id(("bot-panel", chat as u64))
            .w_full()
            .flex_shrink_0()
            .max_h(px(210.))
            .overflow_y_scroll()
            .bg(crate::theme::window_bg());
        let key = self.bots.keyboard?;
        if self.chats.historical_view() || self.bots.dismissed.get(&chat) == Some(&key.id) {
            return None;
        }
        let BotKeyboard::Reply { rows, .. } = self.chats.message_at(key)?.keyboard.as_deref()?
        else {
            return None;
        };
        Some(
            scroll
                .child(self.bot_buttons(key, rows, false, cx.weak_entity(), cx))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{command_query, matching_commands, next_command};
    use crate::session::{GroupBot, PeerFullInfo};

    #[test]
    fn only_a_command_at_the_caret_can_be_replaced() {
        assert!(command_query("/", 1));
        assert!(command_query("/FoO_1@my", 9));
        for text in ["/help more", "x/help", "/ер", "/hi\n"] {
            assert!(!command_query(text, text.len()));
        }
        assert!(!command_query("/help", 3));
    }

    #[test]
    fn commands_with_identical_names_keep_their_group_recipient() {
        let group = PeerFullInfo {
            group_bots: ["AlphaBot", "BetaBot"]
                .iter()
                .enumerate()
                .map(|(index, name)| GroupBot {
                    id: index as i64 + 1,
                    name: name.to_string(),
                    photo_id: None,
                    commands: vec![(format!("/help@{name}"), "Help".into())],
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(matching_commands(-1, "Group", &group, "/HE").len(), 2);
        let rows = matching_commands(-1, "Group", &group, "/HELP@b");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, 2);
        assert_eq!(rows[0].command, "/help@BetaBot");
    }

    #[test]
    fn arrow_navigation_passes_through_no_selection() {
        assert_eq!(next_command(Some(0), 3, false), None);
        assert_eq!(next_command(None, 3, false), Some(2));
        assert_eq!(next_command(Some(2), 3, true), None);
        assert_eq!(next_command(None, 3, true), Some(0));
    }
}
