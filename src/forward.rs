use gpui_kit::{
    component::{
        ActiveTheme, Disableable as _, Selectable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    Phoenixgram, SEARCH_DEBOUNCE,
    search::ChatSearch,
    session::{
        Authorization, ChatList, ForwardBatch, ForwardDestination, ForwardOptions, MessageKey,
        PageState, PeerSearchScope, Request,
    },
};

const RECIPIENT_ROW_HEIGHT: f32 = 56.;

pub(crate) struct ForwardDraft {
    pub batch: ForwardBatch,
    pub text: String,
    pub sender: Option<String>,
    pub media_caption: bool,
    pub preserve_sender: bool,
    pub options: ForwardOptions,
}

pub(crate) struct ForwardPicker {
    targets: Vec<MessageKey>,
    input: Entity<InputState>,
    search: ChatSearch,
    timer: Option<Task<()>>,
    list: ChatList,
    scroll_revision: usize,
}

impl ForwardPicker {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Phoenixgram>) -> (Self, Subscription) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subscription =
            cx.subscribe_in(&input, window, |app, _, event, window, cx| match event {
                InputEvent::Change => app.update_forward_search(window, cx),
                InputEvent::PressEnter { .. } if !app.forward_picker.targets.is_empty() => {
                    if let Some(destination) = app.forward_recipients().into_iter().next() {
                        app.choose_forward_recipient(destination, window, cx);
                    }
                }
                _ => {}
            });
        (
            Self {
                targets: Vec::new(),
                input,
                search: ChatSearch::default(),
                timer: None,
                list: ChatList::Main,
                scroll_revision: 0,
            },
            subscription,
        )
    }

    pub(crate) fn reset(&mut self) {
        self.targets.clear();
        self.search.update_query("");
        self.timer = None;
        self.list = ChatList::Main;
        self.scroll_revision = self.scroll_revision.wrapping_add(1);
    }

    pub(crate) fn apply(&mut self, generation: u64, result: Result<Vec<i64>, ()>) -> bool {
        !self.targets.is_empty() && self.search.apply(generation, result)
    }
}

impl Phoenixgram {
    pub(crate) fn open_forward_picker(
        &mut self,
        targets: Vec<MessageKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.send_pending
            || targets.is_empty()
            || !targets
                .iter()
                .all(|&target| self.chats.can_save_message(target))
        {
            return;
        }
        self.forward_picker.reset();
        self.forward_picker.targets = targets;
        let input = self.forward_picker.input.clone();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        let entity = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, cx| {
            let Some(owner) = entity.upgrade() else {
                return dialog;
            };
            let app = owner.read(cx);
            let targets = &app.forward_picker.targets;
            let available = !targets.is_empty()
                && targets
                    .iter()
                    .all(|&target| app.chats.can_save_message(target));
            let destinations = if available {
                app.forward_recipients()
            } else {
                Vec::new()
            };
            let empty_text = if !available {
                "A selected message is unavailable."
            } else if app.forward_picker.search.active() {
                if app.forward_picker.search.failed() {
                    "Could not search for chats."
                } else if app.forward_picker.search.loading() {
                    "Searching…"
                } else {
                    "No chats found"
                }
            } else {
                "Your chats will be here"
            };
            let rows: Vec<_> = destinations
                .into_iter()
                .filter_map(|destination| {
                    let (id, label) = match destination {
                        ForwardDestination::Saved => (0, "Saved Messages".into()),
                        ForwardDestination::Chat(chat) => {
                            (chat, app.chats.row(chat)?.title.clone())
                        }
                    };
                    Some((destination, id, label))
                })
                .collect();
            let empty = rows.is_empty();
            let row_owner = entity.clone();
            let list = uniform_list(
                ("forward-recipient-list", app.forward_picker.scroll_revision),
                rows.len(),
                move |range, _, _| {
                    rows[range]
                        .iter()
                        .map(|(destination, id, label)| {
                            let owner = row_owner.clone();
                            let destination = *destination;
                            Button::new(("forward-recipient", *id as u64))
                                .ghost()
                                .w_full()
                                .h(px(RECIPIENT_ROW_HEIGHT))
                                .justify_start()
                                .child(div().truncate().child(label.clone()))
                                .on_click(move |_, window, cx| {
                                    let _ = owner.update(cx, |app, cx| {
                                        app.choose_forward_recipient(destination, window, cx);
                                    });
                                })
                        })
                        .collect()
                },
            )
            .h(px(RECIPIENT_ROW_HEIGHT * 5.));
            let folders =
                (!app.forward_picker.search.active()).then(|| {
                    div()
                        .id("forward-folder-tabs")
                        .flex()
                        .gap_1()
                        .overflow_x_scroll()
                        .children(app.chats.list_choices().enumerate().map(
                            |(index, (list, title))| {
                                let owner = entity.clone();
                                Button::new(("forward-folder", index))
                                    .ghost()
                                    .flex_shrink_0()
                                    .selected(app.forward_picker.list == list)
                                    .label(title.to_owned())
                                    .on_click(move |_, window, cx| {
                                        let _ = owner.update(cx, |app, cx| {
                                            app.forward_picker.list = list;
                                            app.forward_picker.scroll_revision =
                                                app.forward_picker.scroll_revision.wrapping_add(1);
                                            if !app.chats.list_started_for(list)
                                                && let Some(request) =
                                                    app.chats.start_list_page_for(list)
                                            {
                                                app.send(request);
                                            }
                                            cx.notify();
                                        });
                                        window.refresh();
                                    })
                            },
                        ))
                });
            let cancel = entity.clone();
            let close = entity.clone();
            let page_owner = entity.clone();
            let page_state = app.chats.list_state_for(app.forward_picker.list);
            let browse = available
                && !app.forward_picker.search.active()
                && page_state != PageState::Complete;
            dialog
                .title("Forward to…")
                .width(px(420.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            Input::new(&app.forward_picker.input)
                                .cleanable(true)
                                .disabled(!available),
                        )
                        .when_some(folders, |body, folders| body.child(folders))
                        .child(if empty {
                            div()
                                .h(px(RECIPIENT_ROW_HEIGHT * 5.))
                                .py_3()
                                .text_color(cx.theme().muted_foreground)
                                .child(empty_text)
                                .into_any_element()
                        } else {
                            list.into_any_element()
                        })
                        .when(browse, |body| {
                            body.child(
                                Button::new("forward-recipients-next-page")
                                    .ghost()
                                    .disabled(page_state == PageState::Loading)
                                    .label(match page_state {
                                        PageState::Loading => "Loading…",
                                        PageState::Failed => "Retry",
                                        _ => "Load more",
                                    })
                                    .on_click(move |_, window, cx| {
                                        let _ = page_owner.update(cx, |app, cx| {
                                            if let Some(request) = app
                                                .chats
                                                .start_list_page_for(app.forward_picker.list)
                                            {
                                                app.send(request);
                                                cx.notify();
                                            }
                                        });
                                        window.refresh();
                                    }),
                            )
                        }),
                )
                .footer(
                    Button::new("cancel-forward-picker")
                        .ghost()
                        .label("Cancel")
                        .on_click(move |_, window, cx| {
                            let _ = cancel.update(cx, |app, _| app.forward_picker.reset());
                            window.close_dialog(cx);
                        }),
                )
                .on_close(move |_, window, cx| {
                    let owner = close.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |app, _| app.forward_picker.reset());
                    });
                })
        });
        input.focus_handle(cx).focus(window, cx);
    }

    fn update_forward_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.forward_picker.input.read(cx).value();
        let picker = &mut self.forward_picker;
        if picker.targets.is_empty() || !picker.search.update_query(&query) {
            return;
        }
        picker.timer = None;
        picker.scroll_revision = picker.scroll_revision.wrapping_add(1);
        if picker.search.active() {
            let request = picker.search.request(PeerSearchScope::Forward);
            let delay = cx.background_executor().timer(SEARCH_DEBOUNCE);
            picker.timer = Some(cx.spawn(async move |entity, cx| {
                delay.await;
                let _ = entity.update(cx, |app, _| {
                    if app.authorization == Authorization::Ready
                        && !app.forward_picker.targets.is_empty()
                    {
                        app.send(request);
                    }
                });
            }));
        }
        window.refresh();
        cx.notify();
    }

    fn forward_recipients(&self) -> Vec<ForwardDestination> {
        let picker = &self.forward_picker;
        let saved = (picker.search.matches_title("Saved Messages")
            && (picker.search.active() || picker.list == ChatList::Main))
            .then_some(ForwardDestination::Saved);
        let ids = if picker.search.active() {
            picker.search.ids(&self.chats).collect()
        } else {
            self.chats.forward_recipient_ids(picker.list)
        };
        saved
            .into_iter()
            .chain(
                ids.into_iter()
                    .filter(|&id| {
                        self.chats
                            .row(id)
                            .is_some_and(|row| row.can_receive_forwards && !row.is_self)
                    })
                    .map(ForwardDestination::Chat),
            )
            .collect()
    }

    fn choose_forward_recipient(
        &mut self,
        destination: ForwardDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = &self.forward_picker.targets;
        let Some(&target) = targets.first() else {
            return;
        };
        if self.send_pending
            || !targets
                .iter()
                .all(|&target| self.chats.can_save_message(target))
        {
            return;
        }
        match destination {
            ForwardDestination::Saved => {
                if self.pending_save_message.is_some() {
                    return;
                }
                if !self.save_messages(targets.clone(), cx) {
                    return;
                }
            }
            ForwardDestination::Chat(chat) => {
                if !self
                    .chats
                    .row(chat)
                    .is_some_and(|row| row.can_receive_forwards)
                {
                    return;
                }
                let Some(batch) = self.prepare_forward_batch(targets.clone(), cx) else {
                    return;
                };
                let Some(message) = self.chats.message_at(target) else {
                    return;
                };
                let sender = if let Some(forwarded) = &message.forwarded {
                    self.forward_sender_name(forwarded).map(str::to_owned)
                } else {
                    message
                        .sender
                        .and_then(|id| self.chats.row(id))
                        .map(|row| row.title.clone())
                        .or_else(|| message.sender_name.clone())
                        .or_else(|| {
                            if message.outgoing && !message.post {
                                Some("You".into())
                            } else if message.post || message.chat > 0 {
                                self.chats.row(message.chat).map(|row| row.title.clone())
                            } else {
                                None
                            }
                        })
                };
                let draft = ForwardDraft {
                    batch,
                    text: message.text.clone(),
                    sender,
                    media_caption: self.forward_picker.targets.iter().any(|&target| {
                        self.chats
                            .message_at(target)
                            .is_some_and(|message| message.media_caption)
                    }),
                    preserve_sender: self.forward_picker.targets.iter().any(|&target| {
                        self.chats
                            .message_at(target)
                            .is_some_and(|message| message.preserve_forward_sender)
                    }),
                    options: ForwardOptions::Preserve,
                };
                self.select_chat(chat, window, cx);
                self.restore_draft(window, cx);
                self.clear_message_search();
                self.pinned_list_open = false;
                self.replies.remove(&chat);
                self.forwards.insert(chat, draft);
            }
        }
        let selecting = !self.selected_messages.is_empty();
        self.selected_messages.clear();
        self.forward_picker.reset();
        window.close_dialog(cx);
        if selecting || matches!(destination, ForwardDestination::Chat(_)) {
            let owner = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                if let Some(app) = owner.upgrade() {
                    app.update(cx, |app, cx| app.focus_composer(window, cx));
                }
            });
        }
        cx.notify();
    }

    pub(crate) fn forward_sender_name<'a>(
        &'a self,
        source: &'a crate::session::ForwardedFrom,
    ) -> Option<&'a str> {
        source
            .peer
            .and_then(|peer| self.chats.row(peer))
            .map(|row| row.title.as_str())
            .or(source.name.as_deref())
    }

    pub(crate) fn send_forward(&mut self, chat: i64) -> bool {
        let Some(draft) = self.forwards.get(&chat) else {
            return false;
        };
        self.send(Request::Forward {
            batch: draft.batch.clone(),
            destination: ForwardDestination::Chat(chat),
            options: draft.options,
        });
        self.pending_forward = Some((chat, draft.batch.first()));
        self.send_pending = true;
        true
    }

    pub(crate) fn prepare_forward_batch(
        &mut self,
        targets: Vec<MessageKey>,
        cx: &mut Context<Self>,
    ) -> Option<ForwardBatch> {
        match ForwardBatch::new(targets) {
            Ok(batch) => Some(batch),
            Err(_) => {
                self.error = Some("Could not prepare the forward.".into());
                cx.notify();
                None
            }
        }
    }

    pub(crate) fn change_forward_options(
        &mut self,
        chat: i64,
        options: ForwardOptions,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.forwards.get_mut(&chat).filter(|_| !self.send_pending) {
            draft.options = options;
            cx.notify();
        }
    }
}
