//! History service labels and structured message media.
use crate::{
    Phoenixgram,
    icons::{self, TgIcon},
    session::{Message, MessageCard as Card, Request},
    theme,
};
use gpui_kit::{
    component::{Disableable as _, WindowExt as _, checkbox::Checkbox, notification::Notification},
    prelude::FluentBuilder as _,
    *,
};

// HistoryView::Document compresses the 5-bit samples to the actual available width.
pub(crate) fn waveform(
    samples: std::sync::Arc<[u8]>,
    outgoing: bool,
    selected: bool,
) -> AnyElement {
    let color = rgb(match (theme::is_night_mode(), outgoing, selected) {
        (true, _, true) => 0x6fa5d4,
        (true, true, false) => 0x4b7fb3,
        (true, false, false) => 0x3a4d61,
        (false, true, false) => 0xb3e2b4,
        (false, false, false) => 0xd4dee6,
        (false, true, true) => 0x91c3c3,
        (false, false, true) => 0x9cc1e1,
    });
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let samples: &[u8] = if samples.is_empty() {
                &[0; 100]
            } else {
                &samples
            };
            let count = samples.len().min(f32::from(bounds.size.width) as usize / 3);
            if count == 0 {
                return;
            }
            let norm = usize::from(samples.iter().copied().max().unwrap_or(0)) + 1;
            let mut sum = 0;
            let mut maximum = 0;
            let mut left = px(0.);
            for &value in samples {
                sum += count;
                if sum < samples.len() {
                    maximum = maximum.max(value);
                    continue;
                }
                sum -= samples.len();
                let include = sum < count.div_ceil(2);
                if include {
                    maximum = maximum.max(value);
                }
                let delta = ((usize::from(maximum) * 14 + norm / 2) / norm) as f32;
                let corner = bounds.origin + point(left, px(1. + (17. - delta) / 2.));
                window.paint_quad(fill(
                    Bounds::new(corner, size(px(2.), px(3. + delta))),
                    color,
                ));
                left += px(3.);
                maximum = if include { 0 } else { value };
            }
        },
    )
    .w_full()
    .h(px(21.))
    .into_any_element()
}

fn heading(text: &str) -> Div {
    div()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::window_bold_foreground())
        .child(crate::emoji::text_element(text.to_owned(), 13.))
}

impl Phoenixgram {
    pub(crate) fn service_message(&self, message: &Message, owner: WeakEntity<Self>) -> AnyElement {
        let origin = message.key();
        let reply = message
            .reply
            .as_ref()
            .map(|r| r.target)
            .filter(|target| target.chat == origin.chat && target.id != origin.id);
        div()
            .flex()
            .justify_center()
            .w_full()
            .px(px(10.))
            .pt(px(10.))
            .pb(px(2.))
            .child(
                div()
                    .id(("service", message.id as u64))
                    .max_w(px(430.))
                    .min_w_0()
                    .text_size(px(13.))
                    .text_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(white())
                    .bg(theme::msg_service_bg())
                    .rounded(px(12.))
                    .px(px(12.))
                    .pt(px(3.))
                    .pb(px(4.))
                    .when_some(reply, |el, target| {
                        el.cursor_pointer().on_click(move |_, _, cx| {
                            let _ = owner
                                .update(cx, |app, cx| app.reveal_message(target, Some(origin), cx));
                        })
                    })
                    .child(crate::emoji::text_element(message.text.clone(), 13.)),
            )
            .into_any_element()
    }

    pub(crate) fn message_card(
        &self,
        message: &Message,
        card: &Card,
        owner: WeakEntity<Self>,
    ) -> AnyElement {
        let key = message.key();
        let accent = if message.outgoing && !theme::is_night_mode() {
            theme::msg_out_service()
        } else {
            theme::window_active_text()
        };
        let meta = if message.outgoing {
            theme::msg_out_date()
        } else {
            theme::msg_in_date()
        };
        let body = div()
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(theme::window_fg())
            .min_w_0();
        match card {
            Card::Contact { name, phone, user } => {
                let id = *user;
                let title = name.clone();
                let phone = phone.clone();
                let avatar = self.render_peer_avatar_cached(id, name, false, 42., owner.clone());
                body.id(("contact", key.id as u64))
                    .min_w(px(218.))
                    .flex()
                    .gap(px(11.))
                    .items_center()
                    .when(id > 0, |el| {
                        el.cursor_pointer().on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = owner
                                .update(cx, |app, cx| app.show_peer_profile(id, title.clone(), cx));
                        })
                    })
                    .child(avatar)
                    .child(
                        div().min_w_0().child(heading(name)).child(
                            div()
                                .id(("phone", key.id as u64))
                                .cursor_pointer()
                                .text_color(accent)
                                .child(phone.clone())
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    cx.write_to_clipboard(ClipboardItem::new_string(phone.clone()));
                                    window.push_notification(
                                        Notification::info("Phone number copied."),
                                        cx,
                                    );
                                }),
                        ),
                    )
                    .into_any_element()
            }
            Card::Location {
                title,
                address,
                coordinates,
            } => body
                .id(("location", key.id as u64))
                .min_w(px(220.))
                .child(heading(title))
                .when(!address.is_empty(), |el| el.child(address.clone()))
                .when_some(coordinates.clone(), |el, point| {
                    let url = format!("https://maps.google.com/maps?q={point}&ll={point}&z=16");
                    el.cursor_pointer()
                        .child(div().text_color(accent).child(point))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            crate::bots::confirm_link(&url, window, cx);
                        })
                })
                .into_any_element(),
            Card::Call {
                title,
                duration,
                video,
            } => {
                let time = theme::message_time(message.date);
                let subtitle = duration.filter(|&s| s > 0).map_or_else(
                    || time.clone(),
                    |s| format!("{time}, {}", crate::view::format_media_duration(s)),
                );
                let arrow = if message.outgoing {
                    TgIcon::CallArrowOut
                } else {
                    TgIcon::CallArrowIn
                };
                let color = if title.starts_with("Missed") || title.starts_with("Declined") {
                    theme::attention_button_fg()
                } else {
                    rgb(0x32b032).into()
                };
                body.w(px(218.))
                    .h(px(40.))
                    .pl(px(5.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div().child(heading(title)).child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_color(meta)
                                .child(icons::render(arrow, color))
                                .child(subtitle),
                        ),
                    )
                    .child(icons::render(
                        if *video {
                            TgIcon::CallVideo
                        } else {
                            TgIcon::CallAnswer
                        },
                        accent,
                    ))
                    .into_any_element()
            }
            Card::Dice { emoji, value } => body
                .flex()
                .items_center()
                .gap(px(8.))
                .child(crate::emoji::text_element(emoji.clone(), 36.))
                .when(*value > 0, |el| el.child(heading(&value.to_string())))
                .into_any_element(),
            Card::Preview {
                title,
                description,
                label,
            } => body
                .min_w(px(200.))
                .pl(px(9.))
                .py(px(4.))
                .border_l(px(3.))
                .border_color(accent)
                .bg(accent.opacity(0.08))
                .child(heading(title))
                .when(!description.is_empty(), |el| {
                    el.child(crate::emoji::text_element(description.clone(), 13.))
                })
                .when(!label.is_empty(), |el| {
                    el.child(
                        div()
                            .text_color(accent)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::emoji::text_element(label.clone(), 13.)),
                    )
                })
                .into_any_element(),
            Card::Checklist {
                title,
                items,
                shared,
            } => {
                let can_complete = message.regular
                    && message.forwarded.is_none()
                    && (message.outgoing
                        || *shared
                        || self.chats.row(key.chat).is_some_and(|r| r.is_self));
                let count = items.iter().filter(|i| i.done).count();
                let summary = if count == 0 {
                    format!("None of {} completed", items.len())
                } else {
                    format!("{count} of {} completed", items.len())
                };
                body.min_w(px(240.)).child(heading(title))
                    .child(div().text_color(meta).child(if *shared {"Group Checklist"} else {"Checklist"}))
                    .children(items.iter().map(|item| {
                        let owner = owner.clone();
                        let task = item.id;
                        let done = item.done;
                        div().py(px(12.)).child(Checkbox::new(SharedString::from(format!("task-{}-{task}",key.id)))
                            .label(item.title.clone()).checked(done)
                            .disabled(!can_complete || self.pending_tasks.contains(&(key,task)))
                            .on_change(move |checked,window,cx| {
                                let _ = owner.update(cx,|app,cx| {
                                    if app.profile.data.as_ref().is_some_and(|p| !p.premium) {
                                        window.push_notification(Notification::info("Telegram Premium is required to mark tasks as done."),cx);
                                        return;
                                    }
                                    if app.chats.message_at(key).is_some() && app.pending_tasks.insert((key,task)) {
                                        app.send(Request::ToggleTask(key,task,*checked));
                                        cx.notify();
                                    }
                                });
                            }))
                    })).child(div().text_color(meta).child(summary)).into_any_element()
            }
        }
    }
}
