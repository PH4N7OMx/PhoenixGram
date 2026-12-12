use gpui_kit::{
    component::{
        Disableable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    Phoenixgram,
    icons::{self, TgIcon},
    session::{ChatKind, DialogAction, MuteDuration, PageState, PeerFullInfo, Request},
};

// Telegram Desktop v7.5.1 third-column info panel width (info.style: infoMinimalWidth = 324px, infoTopBarHeight = 54px).
pub(crate) const INFO_PANEL_WIDTH: f32 = 324.;
const INFO_TOP_BAR_HEIGHT: f32 = 54.;
const INFO_PROFILE_PHOTO_SIZE: f32 = 72.;

#[derive(Default)]
pub(crate) struct InfoPanelState {
    pub open: bool,
    layered: bool,
    previous_focus: Option<FocusHandle>,
    pub peer: Option<i64>,
    fallback: Option<(i64, String)>,
    pub loading: std::collections::HashSet<i64>,
    pub state: PageState,
    pub error: Option<String>,
    pub pending_block: Option<i64>,
}

impl InfoPanelState {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
}

fn info_section_divider() -> impl IntoElement {
    div()
        .w_full()
        .h(px(8.))
        .bg(crate::theme::box_divider_bg())
        .border_t_1()
        .border_b_1()
        .border_color(crate::theme::border_color())
}

fn info_detail_row(
    id: impl Into<ElementId>,
    icon: TgIcon,
    value: String,
    caption: &'static str,
    accent_color: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w_full()
        .px(px(20.))
        .py(px(9.))
        .flex()
        .items_start()
        .gap(px(20.))
        .cursor_pointer()
        .hover(|style| style.bg(crate::theme::window_hover()))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(
            div()
                .w(px(24.))
                .pt(px(2.))
                .flex_shrink_0()
                .flex()
                .justify_center()
                .child(icons::render(icon, crate::theme::menu_icon_color())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .w_full()
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .text_color(if accent_color {
                            crate::theme::window_active_text()
                        } else {
                            crate::theme::window_bold_foreground()
                        })
                        .child(value),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(crate::theme::window_subtext())
                        .child(caption),
                ),
        )
}

impl Phoenixgram {
    pub(crate) fn update_info_focus(
        &mut self,
        layered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.info_panel.layered == layered {
            return;
        }
        self.info_panel.layered = layered;
        if layered {
            self.info_panel.previous_focus = window.focused(cx);
            self.info_layer_focus.focus(window, cx);
        } else if let Some(previous) = self.info_panel.previous_focus.take()
            && self.info_layer_focus.contains_focused(window, cx)
        {
            previous.focus(window, cx);
        }
    }

    pub(crate) fn resolve_mention(
        &mut self,
        username: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation_generation = self.navigation_generation.wrapping_add(1);
        if let Some(peer) = self.chats.peer_by_username(username) {
            self.open_mention(peer, window, cx);
        } else {
            self.send(Request::ResolveMention(
                self.navigation_generation,
                username.to_owned(),
            ));
        }
    }

    pub(crate) fn open_mention(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.chats.row(id) else {
            return;
        };
        if row.kind == ChatKind::User {
            self.show_peer_profile(id, row.title.clone(), cx);
        } else {
            self.select_chat(id, window, cx);
        }
    }

    pub(crate) fn show_peer_profile(&mut self, peer: i64, name: String, cx: &mut Context<Self>) {
        self.navigation_generation = self.navigation_generation.wrapping_add(1);
        self.info_panel.fallback = Some((peer, name));
        self.info_panel.peer = Some(peer);
        self.info_panel.open = true;
        self.request_peer_info(peer);
        cx.notify();
    }

    pub(crate) fn toggle_info_panel(
        &mut self,
        chat: i64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigation_generation = self.navigation_generation.wrapping_add(1);
        if self.info_panel.is_open() && self.info_panel.peer == Some(chat) {
            self.close_info_panel(cx);
            return;
        }
        self.info_panel.peer = Some(chat);
        self.info_panel.open = true;
        self.request_peer_info(chat);
        cx.notify();
    }

    pub(crate) fn close_info_panel(&mut self, cx: &mut Context<Self>) {
        if !self.info_panel.open {
            return;
        }
        self.navigation_generation = self.navigation_generation.wrapping_add(1);
        self.info_panel.open = false;
        cx.notify();
    }

    pub(crate) fn request_peer_info(&mut self, chat: i64) {
        if self.chats.peer_info(chat).is_none() {
            self.info_panel.state = PageState::Loading;
        }
        self.info_panel.error = None;
        if self.info_panel.loading.insert(chat) {
            self.send(Request::LoadPeerInfo(chat));
        }
    }

    pub(crate) fn render_info_panel(
        &self,
        now_unix: i64,
        third: Option<f32>,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.info_panel.is_open() {
            return None;
        }
        let selected = self.chats.selected()?;
        let chat = self.info_panel.peer.unwrap_or(selected);
        let fallback;
        let row = if let Some(row) = self.chats.row(chat) {
            row
        } else {
            fallback = crate::session::Dialog {
                title: self
                    .info_panel
                    .fallback
                    .as_ref()
                    .filter(|(id, _)| *id == chat)
                    .map_or_else(|| "Profile".into(), |(_, name)| name.clone()),
                kind: if chat < 0 {
                    ChatKind::Channel
                } else {
                    ChatKind::User
                },
                ..Default::default()
            };
            &fallback
        };
        let info = self.chats.peer_info(chat);
        let heading = match row.kind {
            ChatKind::Channel => "Channel Info",
            ChatKind::Group => "Group Info",
            ChatKind::Bot => "Bot Info",
            ChatKind::User => "User Info",
        };
        let subtitle = self.chats.subtitle_for(chat, now_unix);
        let entity = cx.entity().clone();

        let body_content =
            self.render_info_panel_body(chat, row, info, subtitle, now_unix, entity.clone(), cx);

        // Matches Telegram Desktop's third-column info panel (`infoSlideDuration: 0`, no layout-thrashing width anim).
        let panel = div()
            .w(px(third.unwrap_or_else(|| {
                (width - 96.).clamp(INFO_PANEL_WIDTH, 392.)
            })))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(crate::theme::window_bg())
            .when(third.is_some(), |panel| panel.border_l_1())
            .border_color(crate::theme::border_color())
            .child(
                div()
                    .w_full()
                    .h(px(INFO_TOP_BAR_HEIGHT))
                    .pl(px(22.))
                    .pr(px(10.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .when(chat != selected, |header| {
                        header.child(
                            Button::new("info-back")
                                .ghost()
                                .p_0()
                                .size(px(40.))
                                .rounded_full()
                                .accessibility_label("Back")
                                .child(icons::render(TgIcon::Back, crate::theme::menu_icon_fg()))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.navigation_generation =
                                        app.navigation_generation.wrapping_add(1);
                                    app.info_panel.peer = Some(selected);
                                    app.request_peer_info(selected);
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(crate::theme::window_bold_foreground())
                            .child(heading),
                    )
                    .child(
                        Button::new("close-info-panel")
                            .ghost()
                            .small()
                            .p_0()
                            .size(px(40.))
                            .rounded_full()
                            .tooltip("Close")
                            .accessibility_label("Close info panel")
                            .child(icons::render(TgIcon::Close, crate::theme::menu_icon_fg()))
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |app, cx| {
                                    app.close_info_panel(cx);
                                });
                            }),
                    ),
            )
            .child(
                div()
                    .id(("info-panel-scroll", chat as u64))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body_content),
            );
        if third.is_none() {
            // Info::LayerWidget::MaxVisibleSize and countGeometry.
            let margin = (height / 24.).floor().clamp(20., 40.);
            let card = panel
                .id("info-layer-card")
                .occlude()
                .rounded(px(8.))
                .overflow_hidden();
            let layer = div()
                .id("info-layer")
                .absolute()
                .inset_0()
                .occlude()
                .track_focus(&self.info_layer_focus)
                .key_context("PhoenixgramInfoLayer")
                .on_action(
                    cx.listener(|app, _: &crate::CloseInfoLayer, _, cx| app.close_info_panel(cx)),
                )
                .flex()
                .justify_center()
                .py(px(margin))
                .child(
                    div()
                        .id("info-layer-scrim")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(rgba(0x0000007f))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|app, _, _, cx| app.close_info_panel(cx)),
                        ),
                )
                .child(card);
            return Some(if cx.reduce_motion() {
                layer.into_any_element()
            } else {
                layer
                    .with_animation(
                        ("info-layer-open", chat as u64),
                        Animation::new(crate::theme::anim_duration(crate::anim::APPEAR_MS))
                            .with_easing(crate::theme::ease_out_cubic),
                        |el, p| el.opacity(p),
                    )
                    .into_any_element()
            });
        }
        if cx.reduce_motion() {
            return Some(panel.into_any_element());
        }
        // The panel slides in from the right edge while it fades in.
        Some(
            panel
                .relative()
                .with_animation(
                    ("info-panel-open", chat as u64),
                    Animation::new(crate::theme::anim_duration(crate::anim::APPEAR_MS))
                        .with_easing(crate::theme::ease_out_cubic),
                    |el, p| el.opacity(p).left(px(24. * (1. - p))),
                )
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_info_panel_body(
        &self,
        chat: i64,
        row: &crate::session::Dialog,
        info: Option<&PeerFullInfo>,
        subtitle: Option<(String, bool)>,
        now_unix: i64,
        entity: Entity<Self>,
        cx: &Context<Self>,
    ) -> Div {
        let avatar = self.render_peer_avatar_cached(
            chat,
            &row.title,
            row.is_self,
            INFO_PROFILE_PHOTO_SIZE,
            cx.weak_entity(),
        );
        let avatar_photo_id = (!row.is_self)
            .then(|| self.chats.avatar_photo_id(chat))
            .flatten();
        let avatar_title = row.title.clone();
        let avatar_entity = entity.clone();
        let mut col = div().w_full().flex().flex_col();

        // Telegram Desktop v7.5.1 modern Peer Info cover: centered avatar, title, status, and quick action pills.
        let cover_accent = crate::theme::peer_name_color_index(chat, row.color);
        let mute_entity = entity.clone();
        let search_entity = entity.clone();
        let current = self.chats.selected() == Some(chat);
        let available = self.chats.row(chat).is_some();
        let muted = row.muted_until.is_some();
        let mute_disabled = self.pending_dialog_actions.contains(&chat);
        let invite_link_for_pill = info.and_then(|item| item.invite_link.clone());

        col = col.child(
            div()
                .w_full()
                .px(px(18.))
                .pt(px(14.))
                .pb(px(16.))
                .bg(cover_accent.opacity(if crate::theme::is_night_mode() {
                    0.18
                } else {
                    0.10
                }))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("info-panel-peer-avatar")
                        .when_some(avatar_photo_id, |wrap, photo_id| {
                            wrap.cursor_pointer().on_click(move |_, window, cx| {
                                avatar_entity.update(cx, |app, cx| {
                                    app.open_avatar_lightbox(
                                        chat,
                                        avatar_title.clone(),
                                        photo_id,
                                        window,
                                        cx,
                                    );
                                });
                            })
                        })
                        .child(avatar),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(2.))
                        .child(
                            div()
                                .max_w_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(16.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(crate::theme::window_bold_foreground())
                                        .child(crate::emoji::text_element(row.title.clone(), 16.)),
                                )
                                .children(crate::view::peer_badges(
                                    row,
                                    &crate::view::PeerBadgeStyle::profile(),
                                )),
                        )
                        .when_some(subtitle, |block, (label, is_online)| {
                            block.child(
                                div()
                                    .max_w_full()
                                    .truncate()
                                    .text_center()
                                    .text_size(px(13.))
                                    .text_color(if is_online {
                                        crate::theme::window_active_text()
                                    } else {
                                        crate::theme::window_subtext()
                                    })
                                    .child(label),
                            )
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .pt(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .when(row.can_change_notifications, |actions| {
                            let toggle_action = if muted {
                                DialogAction::Mute(MuteDuration::Unmute)
                            } else {
                                DialogAction::Mute(MuteDuration::Forever)
                            };
                            actions.child(
                                div()
                                    .id("info-pill-mute")
                                    .flex_1()
                                    .h(px(56.))
                                    .py(px(6.))
                                    .rounded(px(10.))
                                    .bg(crate::theme::window_bg().opacity(0.65))
                                    .when(!mute_disabled, |pill| {
                                        pill.cursor_pointer()
                                            .hover(|s| s.bg(crate::theme::window_hover()))
                                            .on_click(move |_, _, cx| {
                                                mute_entity.update(cx, |app, cx| {
                                                    app.change_dialog(
                                                        chat,
                                                        app.chats.list(),
                                                        toggle_action,
                                                        cx,
                                                    );
                                                });
                                            })
                                    })
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(4.))
                                    .child(icons::render(
                                        if muted {
                                            TgIcon::MenuNotifications
                                        } else {
                                            TgIcon::MenuMute
                                        },
                                        crate::theme::window_bold_foreground(),
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(crate::theme::window_bold_foreground())
                                            .child(if muted { "Unmute" } else { "Mute" }),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id("info-pill-search")
                                .flex_1()
                                .h(px(56.))
                                .py(px(6.))
                                .rounded(px(10.))
                                .bg(crate::theme::window_bg().opacity(0.65))
                                .cursor_pointer()
                                .hover(|s| s.bg(crate::theme::window_hover()))
                                .on_click(move |_, window, cx| {
                                    search_entity.update(cx, |app, cx| {
                                        if current {
                                            if app.info_panel.layered {
                                                app.close_info_panel(cx);
                                            }
                                            app.open_message_search(window, cx);
                                        } else if available && !app.send_pending {
                                            app.select_chat(chat, window, cx);
                                            app.close_info_panel(cx);
                                        }
                                    });
                                })
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(4.))
                                .child(icons::render_sized(
                                    if current {
                                        TgIcon::Search
                                    } else {
                                        TgIcon::MenuChatBubble
                                    },
                                    24.,
                                    crate::theme::window_bold_foreground(),
                                ))
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(crate::theme::window_bold_foreground())
                                        .child(if current { "Search" } else { "Send Message" }),
                                ),
                        )
                        .when_some(invite_link_for_pill, |actions, link| {
                            actions.child(
                                div()
                                    .id("info-pill-copy-link")
                                    .flex_1()
                                    .h(px(56.))
                                    .py(px(6.))
                                    .rounded(px(10.))
                                    .bg(crate::theme::window_bg().opacity(0.65))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(crate::theme::window_hover()))
                                    .on_click(move |_, window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            link.clone(),
                                        ));
                                        window.push_notification(
                                            gpui_kit::component::notification::Notification::info(
                                                "Link copied to clipboard.",
                                            ),
                                            cx,
                                        );
                                    })
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(4.))
                                    .child(icons::render(
                                        TgIcon::MenuLink,
                                        crate::theme::window_bold_foreground(),
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(crate::theme::window_bold_foreground())
                                            .child("Copy link"),
                                    ),
                            )
                        }),
                ),
        );

        let has_details = info.is_some_and(|item| {
            item.phone.is_some()
                || !item.about.trim().is_empty()
                || !item.usernames.is_empty()
                || item.invite_link.is_some()
        }) || !row.usernames.is_empty();

        if has_details {
            col = col.child(info_section_divider());
            let mut details = div().w_full().py(px(6.)).flex().flex_col();
            if let Some(phone) = info.and_then(|item| item.phone.clone()) {
                let copy_phone = phone.clone();
                details = details.child(info_detail_row(
                    "info-phone-row",
                    TgIcon::MenuPhone,
                    phone,
                    "Mobile",
                    false,
                    move |window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_phone.clone()));
                        window.push_notification(
                            gpui_kit::component::notification::Notification::info(
                                "Phone number copied.",
                            ),
                            cx,
                        );
                    },
                ));
            }
            if let Some(about) = info
                .map(|item| item.about.trim().to_owned())
                .filter(|about| !about.is_empty())
            {
                let copy_about = about.clone();
                let caption = if matches!(row.kind, ChatKind::Group | ChatKind::Channel) {
                    "Description"
                } else {
                    "Bio"
                };
                details = details.child(info_detail_row(
                    "info-bio-row",
                    TgIcon::MenuInfo,
                    about,
                    caption,
                    false,
                    move |window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_about.clone()));
                        window.push_notification(
                            gpui_kit::component::notification::Notification::info(
                                "Text copied to clipboard.",
                            ),
                            cx,
                        );
                    },
                ));
            }
            let usernames = info
                .map(|item| item.usernames.clone())
                .filter(|names| !names.is_empty())
                .unwrap_or_else(|| {
                    row.usernames
                        .iter()
                        .map(|name| {
                            if name.starts_with('@') {
                                name.clone()
                            } else {
                                format!("@{name}")
                            }
                        })
                        .collect()
                });
            for (index, handle) in usernames.into_iter().enumerate() {
                let copy_handle = handle.clone();
                let caption = if index == 0 {
                    "Username"
                } else {
                    "Additional username"
                };
                details = details.child(info_detail_row(
                    SharedString::from(format!("info-username-{handle}")),
                    TgIcon::MenuUsername,
                    handle,
                    caption,
                    true,
                    move |window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_handle.clone()));
                        window.push_notification(
                            gpui_kit::component::notification::Notification::info(
                                "Username copied to clipboard.",
                            ),
                            cx,
                        );
                    },
                ));
            }
            if let Some(link) = info.and_then(|item| item.invite_link.clone()) {
                let copy_link = link.clone();
                details = details.child(info_detail_row(
                    "info-invite-link-row",
                    TgIcon::MenuLink,
                    link,
                    "Invite link",
                    true,
                    move |window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_link.clone()));
                        window.push_notification(
                            gpui_kit::component::notification::Notification::info(
                                "Link copied to clipboard.",
                            ),
                            cx,
                        );
                    },
                ));
            }
            col = col.child(details);
        }

        if let Some(bot) = info.and_then(|i| i.bot.as_deref()) {
            col = col.child(info_section_divider());
            for (name, label, icon) in [
                ("/help", "Bot Help", TgIcon::MenuInfo),
                ("/settings", "Bot Settings", TgIcon::MenuSettings),
                ("/privacy", "Bot Privacy Policy", TgIcon::MenuInfo),
            ] {
                let command = bot
                    .commands
                    .iter()
                    .find(|(cmd, _)| cmd.eq_ignore_ascii_case(name))
                    .map(|(cmd, _)| cmd.clone());
                let url = if name == "/privacy" {
                    bot.privacy_url.clone().or_else(|| {
                        command
                            .is_none()
                            .then(|| "https://telegram.org/privacy-tpa".into())
                    })
                } else {
                    None
                };
                if url.is_none() && command.is_none() {
                    continue;
                }
                col = col.child(
                    Button::new(name)
                        .ghost()
                        .w_full()
                        .h(px(46.))
                        .px(px(20.))
                        .justify_start()
                        .disabled(self.send_pending && url.is_none())
                        .child(icons::render(icon, crate::theme::menu_icon_color()))
                        .child(div().ml(px(14.)).child(label))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            if let Some(url) = &url {
                                crate::bots::confirm_link(url, window, cx);
                            } else if let Some(cmd) = &command
                                && !app.send_pending
                            {
                                app.select_chat(chat, window, cx);
                                app.close_info_panel(cx);
                                app.send_bot_text(chat, cmd.clone(), None, cx);
                            }
                        })),
                );
            }
        }

        if row.can_change_notifications {
            col = col.child(info_section_divider());
            let notifications_enabled = row.muted_until.is_none();
            let notify_entity = entity.clone();
            let toggle_action = if notifications_enabled {
                DialogAction::Mute(MuteDuration::Forever)
            } else {
                DialogAction::Mute(MuteDuration::Unmute)
            };
            let disabled = self.pending_dialog_actions.contains(&chat);
            col = col.child(
                div()
                    .id("info-notifications-row")
                    .w_full()
                    .px(px(20.))
                    .py(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(20.))
                            .child(icons::render(
                                if notifications_enabled {
                                    TgIcon::MenuNotifications
                                } else {
                                    TgIcon::MenuMute
                                },
                                crate::theme::menu_icon_color(),
                            ))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .text_color(crate::theme::window_bold_foreground())
                                    .child("Notifications"),
                            ),
                    )
                    .child(
                        Switch::new("info-notifications-switch")
                            .checked(notifications_enabled)
                            .disabled(disabled)
                            .on_change(move |_, _, cx| {
                                notify_entity.update(cx, |app, cx| {
                                    app.change_dialog(chat, app.chats.list(), toggle_action, cx);
                                });
                            }),
                    ),
            );
        }

        if info.is_none() {
            match self.info_panel.state {
                PageState::Loading => {
                    col = col.child(
                        div()
                            .px(px(20.))
                            .py(px(16.))
                            .text_size(px(13.))
                            .text_color(crate::theme::window_subtext())
                            .child("Loading details…"),
                    );
                }
                PageState::Failed => {
                    let retry_entity = entity.clone();
                    col =
                        col.child(
                            div()
                                .px(px(20.))
                                .py(px(14.))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(13.))
                                        .text_color(crate::theme::attention_button_fg())
                                        .child(self.info_panel.error.clone().unwrap_or_else(
                                            || "Could not load chat details.".into(),
                                        )),
                                )
                                .child(
                                    Button::new("retry-info-panel")
                                        .ghost()
                                        .small()
                                        .label("Retry")
                                        .on_click(move |_, _, cx| {
                                            retry_entity.update(cx, |app, cx| {
                                                app.request_peer_info(chat);
                                                cx.notify();
                                            });
                                        }),
                                ),
                        );
                }
                _ => {}
            }
        }

        if let Some(members) = info.map(|item| &item.members).filter(|m| !m.is_empty()) {
            col = col.child(info_section_divider());
            let total_label = info.and_then(|item| item.participants_count).map_or_else(
                || format!("{} MEMBERS", members.len()),
                |total| format!("{total} MEMBERS"),
            );
            col = col.child(
                div()
                    .px(px(20.))
                    .pt(px(12.))
                    .pb(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icons::render(
                        TgIcon::MenuGroups,
                        crate::theme::window_active_text(),
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(crate::theme::window_active_text())
                            .child(total_label),
                    ),
            );
            for member in members {
                let member_id = member.id;
                let member_name = member.name.clone();
                let member_avatar = self.render_peer_avatar_cached(
                    member_id,
                    &member.name,
                    false,
                    38.,
                    cx.weak_entity(),
                );
                let member_entity = entity.clone();
                let member_status = match member.status {
                    crate::session::PeerStatus::Online(expires)
                        if i64::from(expires) > now_unix =>
                    {
                        Some(("online".to_owned(), true))
                    }
                    crate::session::PeerStatus::Online(expires) => {
                        Some((crate::theme::format_last_seen(expires, now_unix), false))
                    }
                    crate::session::PeerStatus::Offline(was) => {
                        Some((crate::theme::format_last_seen(was, now_unix), false))
                    }
                    crate::session::PeerStatus::Recently => {
                        Some(("last seen recently".to_owned(), false))
                    }
                    crate::session::PeerStatus::LastWeek => {
                        Some(("last seen within a week".to_owned(), false))
                    }
                    crate::session::PeerStatus::LastMonth => {
                        Some(("last seen within a month".to_owned(), false))
                    }
                    crate::session::PeerStatus::Unknown => None,
                };
                col = col.child(
                    div()
                        .id(("info-member", member_id as u64))
                        .w_full()
                        .px(px(16.))
                        .py(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .cursor_pointer()
                        .hover(|style| style.bg(crate::theme::window_hover()))
                        .on_click(move |_, _, cx| {
                            member_entity.update(cx, |app, cx| {
                                app.show_peer_profile(member_id, member_name.clone(), cx);
                            });
                        })
                        .child(member_avatar)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(crate::theme::window_bold_foreground())
                                        .truncate()
                                        .child(crate::emoji::text_element(
                                            member.name.clone(),
                                            13.5,
                                        )),
                                )
                                .when_some(member_status, |stack, (label, is_online)| {
                                    stack.child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(if is_online {
                                                crate::theme::window_active_text()
                                            } else {
                                                crate::theme::window_subtext()
                                            })
                                            .child(label),
                                    )
                                }),
                        )
                        .when_some(member.role.clone(), |row_view, role| {
                            row_view.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .text_color(crate::theme::window_subtext())
                                    .child(role),
                            )
                        }),
                );
            }
        }

        let shared_photos: Vec<_> = self
            .history_ids
            .iter()
            .rev()
            .filter_map(|&msg_id| {
                let message = self
                    .chats
                    .message_at(crate::session::MessageKey { chat, id: msg_id })?;
                let photo = message.photo.as_deref()?;
                Some((
                    crate::session::PhotoKey {
                        message: message.key(),
                        id: photo.id,
                    },
                    photo,
                ))
            })
            .take(12)
            .collect();
        if !shared_photos.is_empty() {
            let photo_count = shared_photos.len();
            col = col.child(info_section_divider()).child(
                div()
                    .px(px(20.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::theme::window_active_text())
                    .child(if photo_count == 1 {
                        "SHARED MEDIA · 1 PHOTO".to_owned()
                    } else {
                        format!("SHARED MEDIA · {photo_count} PHOTOS")
                    }),
            );
            let mut grid = div().px(px(16.)).pb(px(14.)).flex().flex_wrap().gap(px(6.));
            for (photo_key, photo) in shared_photos {
                let open_entity = entity.clone();
                let preview = self.photos.preview_image(photo_key);
                let revealed = self.photos.is_revealed(photo_key, photo);
                grid = grid.child(
                    div()
                        .id(("info-shared-photo", photo_key.message.id as u64))
                        .size(px(90.))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .bg(crate::theme::filter_input_inactive_bg())
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(move |_, window, cx| {
                            open_entity.update(cx, |app, cx| {
                                app.open_photo(photo_key, window, cx);
                            });
                        })
                        .child(if let Some(image) = preview.filter(|_| revealed) {
                            img(image)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .into_any_element()
                        } else {
                            div()
                                .text_size(px(11.))
                                .text_color(crate::theme::window_subtext())
                                .child(if revealed { "Photo" } else { "Spoiler" })
                                .into_any_element()
                        }),
                );
            }
            col = col.child(grid);
        }

        if let Some(item) = info
            && (item.can_block || item.common_chats_count.is_some_and(|count| count > 0))
        {
            col = col.child(info_section_divider());
            if let Some(common) = item.common_chats_count.filter(|&count| count > 0) {
                col = col.child(
                    div()
                        .px(px(20.))
                        .py(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(20.))
                        .child(icons::render(
                            TgIcon::MenuGroups,
                            crate::theme::menu_icon_color(),
                        ))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(crate::theme::window_bold_foreground())
                                .child(if common == 1 {
                                    "1 group in common".into()
                                } else {
                                    format!("{common} groups in common")
                                }),
                        ),
                );
            }
            if item.can_block {
                let blocked = item.blocked;
                let block_entity = entity.clone();
                let busy = self.info_panel.pending_block == Some(chat);
                let label = if blocked {
                    "Unblock User"
                } else {
                    "Block User"
                };
                let color: Hsla = if blocked {
                    crate::theme::window_active_text()
                } else {
                    crate::theme::attention_button_fg()
                };
                col = col.child(
                    div()
                        .id("info-block-user")
                        .w_full()
                        .px(px(20.))
                        .py(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(20.))
                        .when(!busy, |row_view| {
                            row_view
                                .cursor_pointer()
                                .hover(|style| style.bg(crate::theme::window_hover()))
                                .on_click(move |_, _, cx| {
                                    block_entity.update(cx, |app, cx| {
                                        app.info_panel.pending_block = Some(chat);
                                        app.send(Request::SetUserBlocked {
                                            user: chat,
                                            blocked: !blocked,
                                        });
                                        cx.notify();
                                    });
                                })
                        })
                        .child(icons::render(TgIcon::MenuBlock, color))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(color)
                                .child(if busy { "Updating…" } else { label }),
                        ),
                );
            }
        }

        col
    }
}
