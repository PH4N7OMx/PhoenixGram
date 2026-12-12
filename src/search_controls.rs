use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        calendar::{Calendar, CalendarEvent, CalendarState, Matcher},
        input::{Input, InputEvent, InputState},
        spinner::Spinner,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::{
    Timestamp,
    civil::{Date, Weekday, date},
    tz::TimeZone,
};

use crate::{
    Phoenixgram, SEARCH_DEBOUNCE,
    session::{MessageKey, PageState, Request, SearchMember, is_channel_chat},
};

const MEMBER_ROW_HEIGHT: f32 = 44.;

pub(crate) fn search_result_date(seconds: i32) -> String {
    let Ok(timestamp) = Timestamp::from_second(i64::from(seconds)) else {
        return String::new();
    };
    let local = timestamp.to_zoned_datetime(TimeZone::system());
    let today = jiff::ZonedDateTime::now().date();
    let format = if local.date() == today {
        "%H:%M"
    } else if local.year() == today.year() {
        "%b %-d"
    } else {
        "%b %-d, %Y"
    };
    local.strftime(format).to_string()
}

pub(crate) fn message_date(seconds: i32) -> Option<Date> {
    Some(
        Timestamp::from_second(i64::from(seconds))
            .ok()?
            .to_zoned_datetime(TimeZone::system())
            .date(),
    )
}

impl Phoenixgram {
    pub(crate) fn can_choose_search_sender(&self) -> bool {
        self.chats.selected().is_some_and(|chat| {
            chat < 0 && self.chats.row(chat).is_some_and(|dialog| !dialog.broadcast)
        })
    }

    pub(crate) fn open_search_sender(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.message_search.is_open() || !self.can_choose_search_sender() {
            return;
        }
        self.clear_member_search();
        let input = self.member_search_input.clone();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.member_search
            .reset(self.chats.selected(), String::new());
        self.load_search_members(cx);

        let owner = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let Some(entity) = owner.upgrade() else {
                return dialog;
            };
            let app = entity.read(cx);
            let close = owner.clone();
            let cancel = owner.clone();
            dialog
                .title("Show messages from")
                .width(px(420.))
                .child(app.search_sender_dialog(&owner, cx))
                .footer(
                    Button::new("cancel-search-sender")
                        .ghost()
                        .label("Cancel")
                        .on_click(move |_, window, cx| {
                            let _ = cancel.update(cx, |app, _| app.clear_member_search());
                            window.close_dialog(cx);
                        }),
                )
                .on_close(move |_, window, cx| {
                    let owner = close.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |app, _| app.clear_member_search());
                    });
                })
        });
        input.focus_handle(cx).focus(window, cx);
    }

    fn search_sender_dialog(&self, owner: &WeakEntity<Self>, cx: &App) -> impl IntoElement {
        let mut members = self.member_search.members.clone();
        let input = self.member_search_input.read(cx).value();
        if let Some(chat) = self
            .member_search
            .chat
            .filter(|&chat| is_channel_chat(chat))
            && let Some(dialog) = self.chats.row(chat)
            && dialog
                .title
                .to_lowercase()
                .contains(&input.trim().to_lowercase())
            && !members.iter().any(|member| member.id == chat)
        {
            members.insert(
                0,
                SearchMember {
                    id: chat,
                    name: dialog.title.clone(),
                },
            );
        }
        let empty = members.is_empty();
        let rows_owner = owner.clone();
        let rows = uniform_list("search-member-list", members.len(), move |range, _, _| {
            members[range]
                .iter()
                .map(|member| {
                    let owner = rows_owner.clone();
                    let member = member.clone();
                    Button::new(("search-member", member.id as u64))
                        .w_full()
                        .h(px(MEMBER_ROW_HEIGHT))
                        .ghost()
                        .justify_start()
                        .child(
                            div()
                                .truncate()
                                .child(crate::emoji::text_element(member.name.clone(), 13.)),
                        )
                        .on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |app, cx| {
                                if app.member_search.chat.is_some()
                                    && app.member_search.chat == app.chats.selected()
                                {
                                    app.clear_member_search();
                                    window.close_dialog(cx);
                                    app.set_search_sender(Some(member.clone()), window, cx);
                                }
                            });
                        })
                })
                .collect()
        });
        let state = self.member_search.state;
        let busy = state == PageState::Loading || self.member_search_timer.is_some();
        let owner = owner.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Input::new(&self.member_search_input).cleanable(true))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h(px(MEMBER_ROW_HEIGHT * 5.))
                    .when(!empty, |body| body.child(rows.flex_1()))
                    .when(empty && state == PageState::Complete, |body| {
                        body.child(
                            div()
                                .py_2()
                                .text_color(cx.theme().muted_foreground)
                                .child("No members found"),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_h_8()
                    .when(busy, |row| row.child(Spinner::new()))
                    .when(
                        !busy && matches!(state, PageState::Available | PageState::Failed),
                        |row| {
                            row.child(
                                Button::new("page-search-members")
                                    .ghost()
                                    .label(if state == PageState::Failed {
                                        "Retry member search"
                                    } else {
                                        "Load more"
                                    })
                                    .on_click(move |_, window, cx| {
                                        let _ =
                                            owner.update(cx, |app, cx| app.load_search_members(cx));
                                        window.refresh();
                                    }),
                            )
                        },
                    ),
            )
    }

    pub(crate) fn clear_member_search(&mut self) {
        self.member_search_timer = None;
        self.member_search.reset(None, String::new());
    }

    pub(crate) fn update_member_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.member_search_input.read(cx).value();
        if !self.member_search.update_query(&query) {
            return;
        }
        let delay = cx.background_executor().timer(SEARCH_DEBOUNCE);
        self.member_search_timer = Some(cx.spawn_in(window, async move |entity, cx| {
            delay.await;
            let _ = entity.update_in(cx, |app, window, cx| {
                app.member_search_timer.take();
                app.load_search_members(cx);
                window.refresh();
            });
        }));
        window.refresh();
        cx.notify();
    }

    pub(crate) fn load_search_members(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.member_search.begin() {
            self.send(request);
            cx.notify();
        }
    }

    pub(crate) fn set_search_sender(
        &mut self,
        sender: Option<SearchMember>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.message_search.set_sender(sender) {
            self.reset_message_matches();
            self.error = None;
            self.resume_initial_history(cx);
            self.load_message_matches(cx);
            self.message_search_input.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn open_history_calendar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.selected() else {
            return;
        };
        if !self.message_search.is_open() || self.message_search.sender().is_some() {
            return;
        }
        self.message_search_list = false;
        let today = jiff::ZonedDateTime::now().date();
        let date_at = |id| {
            self.chats
                .message_at(MessageKey { chat, id })
                .and_then(|message| message_date(message.date))
        };
        let earliest = if self.chats.history_complete() {
            self.history_ids
                .first()
                .and_then(|&id| date_at(id))
                .unwrap_or(today)
        } else {
            date(2013, 8, 1)
        };
        let latest = self
            .chats
            .row(chat)
            .and_then(|dialog| date_at(i64::from(dialog.top_message)))
            .unwrap_or(today)
            .max(earliest);
        let top = self.history_scroll.logical_scroll_top().item_ix.max(1) - 1;
        let selected = self
            .history_ids
            .get(top)
            .or_else(|| self.history_ids.last())
            .and_then(|&id| date_at(id))
            .unwrap_or(latest)
            .clamp(earliest, latest);
        let state = cx.new(|cx| {
            let mut state =
                CalendarState::new(window, cx).disabled_matcher(Matcher::custom(move |date| {
                    *date < earliest || *date > latest
                }));
            state.set_date(selected, window, cx);
            state.set_year_range(
                (i32::from(earliest.year()), i32::from(latest.year()) + 1),
                cx,
            );
            state
        });
        let listener = cx.subscribe_in(&state, window, move |app, _, event, window, cx| {
            let CalendarEvent::Selected(date) = event;
            if let Some(date) = date.start() {
                app.choose_history_date(chat, date, window, cx);
            }
        });
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
        let input_listener = cx.subscribe_in(
            &input,
            window,
            move |app, input, event, window, cx| match event {
                InputEvent::Change => window.refresh(),
                InputEvent::PressEnter { .. } => {
                    if let Some(date) =
                        parse_calendar_date(&input.read(cx).value(), earliest, latest)
                    {
                        app.choose_history_date(chat, date, window, cx);
                    }
                }
                _ => {}
            },
        );
        let focus = input.focus_handle(cx);
        let owner = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let _listeners = (&listener, &input_listener);
            let value = input.read(cx).value();
            let date = parse_calendar_date(&value, earliest, latest);
            let owner = owner.clone();
            dialog
                .title("Calendar")
                .width(px(350.))
                .child(Calendar::new(&state).first_day_of_week(Weekday::Monday))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(Input::new(&input))
                        .when(!value.trim().is_empty() && date.is_none(), |row| {
                            row.child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().danger)
                                    .child(format!("Enter a date from {earliest} to {latest}.")),
                            )
                        }),
                )
                .footer(
                    gpui_kit::component::dialog::DialogFooter::new()
                        .child(
                            Button::new("cancel-history-calendar")
                                .ghost()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("confirm-history-date")
                                .primary()
                                .label("Jump to date")
                                .disabled(date.is_none())
                                .on_click(move |_, window, cx| {
                                    if let Some(date) = date {
                                        let _ = owner.update(cx, |app, cx| {
                                            app.choose_history_date(chat, date, window, cx)
                                        });
                                    }
                                }),
                        ),
                )
        });
        focus.focus(window, cx);
        cx.notify();
    }

    fn choose_history_date(
        &mut self,
        chat: i64,
        date: Date,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.chats.selected() != Some(chat) || !self.message_search.is_open() {
            return;
        }
        let Some(start) = date
            .to_zoned_datetime(TimeZone::system())
            .ok()
            .and_then(|date| i32::try_from(date.timestamp().as_second()).ok())
            .filter(|&start| start > 0)
        else {
            return;
        };
        window.close_dialog(cx);
        self.message_search_input.focus_handle(cx).focus(window, cx);
        self.jump_to_history_date(chat, start, cx);
    }

    fn jump_to_history_date(&mut self, chat: i64, start: i32, cx: &mut Context<Self>) {
        self.message_search_next = false;
        self.message_search_follow_results = false;
        if let Some(pending) = self.chats.history_target() {
            self.chats.cancel_history_jump(pending);
            self.message_search_jump = None;
        }
        self.error = None;
        self.date_jump_generation += 1;
        let generation = self.date_jump_generation;
        self.date_jump_pending = Some((generation, chat));
        self.send(Request::ResolveHistoryDate {
            generation,
            chat,
            start,
        });
        cx.notify();
    }

    pub(crate) fn apply_history_date(
        &mut self,
        generation: u64,
        result: Result<Option<MessageKey>, ()>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((pending, chat)) = self.date_jump_pending else {
            return false;
        };
        if pending != generation || self.chats.selected() != Some(chat) {
            return false;
        }
        self.date_jump_pending = None;
        match result {
            Ok(Some(target)) => {
                self.reveal_message(target, None, cx);
                self.message_search_jump = self.chats.history_target();
            }
            Ok(None) => self.error = Some("No messages on or after this date.".into()),
            Err(()) => self.error = Some("Could not jump to this date.".into()),
        }
        true
    }
}

fn parse_calendar_date(value: &str, earliest: Date, latest: Date) -> Option<Date> {
    let date = value.trim().parse::<Date>().ok()?;
    (earliest..=latest).contains(&date).then_some(date)
}
