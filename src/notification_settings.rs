use std::collections::VecDeque;

use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu as _, PopupMenuItem},
        spinner::Spinner,
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    Phoenixgram,
    desktop_notifications::{NotifyView, logo},
    session::{
        Authorization, ChatList, DialogAction, MuteDuration, NotificationCategory,
        NotificationDefaults, NotificationEdit, PageState, Request,
    },
    settings_workspace::SettingsPage,
    unix_time,
};

// ServiceCheck::Generator, backgroundCheck (200 ms). Cache the white alpha
// masks by physical diameter so repainting a settings window never rerasterizes them.
const CHECK_STEPS: u32 = 20;
fn check_frame(side: u32, frame: u32) -> Option<std::sync::Arc<RenderImage>> {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex, OnceLock},
    };
    use tiny_skia::{BlendMode, LineCap, LineJoin, Paint, Pixmap, Stroke, Transform};
    type Frames = HashMap<(u32, u32), Arc<RenderImage>>;
    static CACHE: OnceLock<Mutex<Frames>> = OnceLock::new();
    let mut frames = CACHE.get_or_init(Default::default).lock().ok()?;
    if let Some(image) = frames.get(&(side, frame)) {
        return Some(image.clone());
    }
    let mut pixmap = Pixmap::new(side, side)?;
    let scale = side as f32 / 18.;
    let transform = Transform::from_scale(scale, scale);
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    let t = frame as f32 * 2. / CHECK_STEPS as f32;
    let circle = tiny_skia::PathBuilder::from_circle(9., 9., 7. + 2. * (t - 1.).abs())?;
    pixmap.fill_path(&circle, &paint, Default::default(), transform, None);
    paint.blend_mode = BlendMode::Clear;
    if t < 1. {
        let hole = tiny_skia::PathBuilder::from_circle(9., 9., 7. * (1. - t))?;
        pixmap.fill_path(&hole, &paint, Default::default(), transform, None);
    } else if t > 1. {
        let p = t - 1.;
        let mut path = tiny_skia::PathBuilder::new();
        path.move_to(7. - 3. * p, 13. - 3. * p);
        path.line_to(7., 13.);
        path.line_to(7. + 6. * p, 13. - 6. * p);
        let stroke = Stroke {
            width: 2.,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        pixmap.stroke_path(&path.finish()?, &paint, &stroke, transform, None);
    }
    let pixels = image::RgbaImage::from_raw(side, side, pixmap.take_demultiplied())?;
    let image = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
    frames.insert((side, frame), image.clone());
    Some(image)
}

fn service_check(checked: bool, start: Option<std::time::Instant>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let elapsed = start.map_or(1., |time| (time.elapsed().as_secs_f32() / 0.2).min(1.));
            if elapsed < 1. {
                window.request_animation_frame();
            }
            let progress = if checked { elapsed } else { 1. - elapsed };
            let side = (18. * window.scale_factor()).round().clamp(1., 90.) as u32;
            if let Some(image) = check_frame(side, (progress * CHECK_STEPS as f32).round() as u32) {
                let _ = window.paint_image(bounds, bounds, Default::default(), image, 0, false);
            }
        },
    )
    .size(px(18.))
}

#[cfg(test)]
mod tests {
    use super::{CHECK_STEPS, check_frame};

    #[test]
    fn notification_check_frames_reuse_physical_size_cache() {
        for side in [18, 27, 36] {
            for frame in 0..=CHECK_STEPS {
                let first = check_frame(side, frame).unwrap();
                assert!(std::sync::Arc::ptr_eq(
                    &first,
                    &check_frame(side, frame).unwrap()
                ));
            }
        }
    }
}

const MUTE_OPTIONS: [(MuteDuration, &str); 5] = [
    (MuteDuration::Unmute, "Enable notifications"),
    (MuteDuration::For(3600), "Mute for 1 hour"),
    (MuteDuration::For(8 * 3600), "Mute for 8 hours"),
    (MuteDuration::For(2 * 86400), "Mute for 2 days"),
    (MuteDuration::Forever, "Mute forever"),
];

fn notifications_muted(defaults: NotificationDefaults) -> bool {
    defaults
        .muted_until
        .is_some_and(|until| i64::from(until) > unix_time())
}

#[derive(Default)]
struct CategorySettings {
    defaults: Option<NotificationDefaults>,
    defaults_failed: bool,
    saving: bool,
    error: Option<String>,
    exceptions: PageState,
    clear_queue: VecDeque<i64>,
    clearing: Option<i64>,
    clear_failures: usize,
}

fn duration_items(
    submit: impl Fn(i32, &mut Window, &mut App) + Clone + 'static,
) -> [PopupMenuItem; 2] {
    let custom = submit.clone();
    [
        PopupMenuItem::new("Mute for…").on_click(move |_, window, cx| {
            let submit = submit.clone();
            window.defer(cx, move |window, cx| {
                Phoenixgram::pick_mute_period(window, cx, submit)
            });
        }),
        PopupMenuItem::new("Custom…").on_click(move |_, window, cx| {
            let submit = custom.clone();
            window.defer(cx, move |window, cx| {
                Phoenixgram::custom_mute_period(window, cx, submit)
            });
        }),
    ]
}

pub(crate) struct NotificationSettings {
    categories: [CategorySettings; 3],
    preview_slide: Option<(f32, std::time::Instant)>,
    preview_change: Option<(NotifyView, std::time::Instant)>,
    browsing: bool,
    filter: Entity<InputState>,
}

impl NotificationSettings {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Phoenixgram>) -> (Self, Subscription) {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subscription = cx.subscribe_in(&filter, window, |_, _, event, window, _| {
            if matches!(event, InputEvent::Change) {
                window.refresh();
            }
        });
        (
            Self {
                categories: Default::default(),
                preview_slide: None,
                preview_change: None,
                browsing: false,
                filter,
            },
            subscription,
        )
    }

    pub(crate) fn apply_defaults(
        &mut self,
        category: NotificationCategory,
        result: Option<NotificationDefaults>,
    ) {
        let state = &mut self.categories[category as usize];
        if let Some(defaults) = result {
            state.defaults = Some(defaults);
        }
        state.defaults_failed = state.defaults.is_none();
    }

    pub(crate) fn disconnect(&mut self) {
        self.categories = Default::default();
        self.browsing = false;
    }

    pub(crate) fn finish_edit(
        &mut self,
        category: NotificationCategory,
        result: Result<(), String>,
    ) {
        let state = &mut self.categories[category as usize];
        state.saving = false;
        state.error = result.err();
    }

    pub(crate) fn finish_exceptions(&mut self, category: NotificationCategory, loaded: bool) {
        self.categories[category as usize].exceptions = if loaded {
            PageState::Complete
        } else {
            PageState::Failed
        };
    }
}

impl Phoenixgram {
    pub(crate) fn prepare_notification_categories(&mut self) {
        for category in NotificationCategory::ALL {
            if matches!(
                self.notification_settings.categories[category as usize].exceptions,
                PageState::Available | PageState::Failed
            ) {
                self.load_notification_exceptions(category);
            }
        }
    }

    pub(crate) fn enter_notification_category(&mut self, category: NotificationCategory) {
        self.notification_settings.browsing = false;
        self.load_notification_exceptions(category);
    }

    pub(crate) fn leave_notification_picker(&mut self) -> bool {
        std::mem::take(&mut self.notification_settings.browsing)
    }

    fn load_notification_exceptions(&mut self, category: NotificationCategory) {
        let state = &mut self.notification_settings.categories[category as usize].exceptions;
        if *state != PageState::Loading {
            *state = PageState::Loading;
            self.send(Request::LoadNotificationExceptions(category));
        }
    }

    fn change_notification_default(
        &mut self,
        category: NotificationCategory,
        edit: NotificationEdit,
    ) {
        let state = &mut self.notification_settings.categories[category as usize];
        if self.authorization == Authorization::Ready && !state.saving && state.defaults.is_some() {
            state.saving = true;
            state.error = None;
            self.send(Request::ChangeNotificationDefault(category, edit));
        }
    }

    fn toggle_notification_category(
        &mut self,
        category: NotificationCategory,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.notification_settings.categories[category as usize];
        if state.exceptions != PageState::Complete || state.saving {
            return;
        }
        let edit = NotificationEdit::Mute(if enabled {
            MuteDuration::Unmute
        } else {
            MuteDuration::Forever
        });
        if self.notification_exception_count(category) == 0 {
            self.change_notification_default(category, edit);
            cx.notify();
            return;
        }
        let owner = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let apply = owner.clone();
            let view = owner.clone();
            alert
                .confirm()
                .title("Notification exceptions")
                .description(
                    "Chats with individual notification settings keep their current preferences.",
                )
                .ok_text(if enabled { "Enable" } else { "Mute" })
                .cancel_text("Cancel")
                .child(
                    Button::new("view-notification-exceptions")
                        .ghost()
                        .label("View exceptions")
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let view = view.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = view.update(cx, |app, cx| {
                                    app.show_settings(
                                        SettingsPage::NotificationCategory(category),
                                        window,
                                        cx,
                                    );
                                });
                            });
                        }),
                )
                .on_ok(move |_, _, cx| {
                    let _ = apply.update(cx, |app, cx| {
                        app.change_notification_default(category, edit);
                        cx.notify();
                    });
                    true
                })
        });
    }

    fn notification_exception_count(&self, category: NotificationCategory) -> usize {
        self.chats
            .notification_chats(category)
            .filter(|(_, row)| row.notification_override.is_some())
            .count()
    }

    fn start_clearing_notification_exceptions(
        &mut self,
        category: NotificationCategory,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.notification_settings.categories[category as usize];
        if self.authorization != Authorization::Ready
            || state.exceptions != PageState::Complete
            || state.clearing.is_some()
        {
            return;
        }
        state.clear_failures = 0;
        state.clear_queue = self
            .chats
            .notification_chats(category)
            .filter_map(|(id, row)| row.notification_override.map(|_| id))
            .collect();
        self.clear_next_notification_exception(category, cx);
    }

    fn clear_next_notification_exception(
        &mut self,
        category: NotificationCategory,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.notification_settings.categories[category as usize];
        if self.authorization != Authorization::Ready {
            state.clear_failures += state.clear_queue.len();
            state.clear_queue.clear();
            return;
        }
        while let Some(chat) = state.clear_queue.pop_front() {
            if self
                .chats
                .row(chat)
                .is_none_or(|row| row.notification_override.is_none())
            {
                continue;
            }
            if self.pending_dialog_actions.contains(&chat)
                || self
                    .chats
                    .row(chat)
                    .is_none_or(|row| !row.can_change_notifications)
            {
                state.clear_failures += 1;
                continue;
            }
            state.clearing = Some(chat);
            self.change_dialog(chat, ChatList::Main, DialogAction::ResetNotifications, cx);
            break;
        }
    }

    pub(crate) fn finish_clearing_notification_exception(
        &mut self,
        chat: i64,
        action: DialogAction,
        failed: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if action != DialogAction::ResetNotifications {
            return false;
        }
        let Some(category) = NotificationCategory::ALL.into_iter().find(|&category| {
            self.notification_settings.categories[category as usize].clearing == Some(chat)
        }) else {
            return false;
        };
        let state = &mut self.notification_settings.categories[category as usize];
        state.clearing = None;
        state.clear_failures += usize::from(failed);
        self.clear_next_notification_exception(category, cx);
        true
    }

    // SlideWrap interpolates the clipped height linearly, including mid-slide reversals.
    fn sample_visibility(&self, cx: &App) -> f32 {
        let target = if self.desktop_notifications_enabled {
            1.
        } else {
            0.
        };
        if let Some((from, start)) = self.notification_settings.preview_slide
            && !cx.reduce_motion()
        {
            let duration = crate::theme::anim_duration(crate::theme::ANIM_SLIDE_WRAP_MS);
            let t = start.elapsed().as_secs_f32() / duration.as_secs_f32();
            if t < 1. {
                return from + (target - from) * t;
            }
        }
        target
    }

    fn notification_sample(&self, owner: &WeakEntity<Self>, cx: &App) -> Option<AnyElement> {
        let fraction = self.sample_visibility(cx);
        if fraction == 0. && !self.desktop_notifications_enabled {
            return None;
        }
        let mode = self.notify_view;
        let check = |label: &'static str,
                     visible: fn(NotifyView) -> bool,
                     toggle: fn(NotifyView) -> NotifyView| {
            let owner = owner.clone();
            let checked = visible(mode);
            let start = self
                .notification_settings
                .preview_change
                .filter(|(old, _)| visible(*old) != checked && !cx.reduce_motion())
                .map(|(_, start)| start);
            Button::new(label)
                .ghost()
                .p_0()
                .h(px(30.))
                .rounded_full()
                .accessibility_label(format!(
                    "{label}, {}",
                    if checked { "checked" } else { "unchecked" }
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(30.))
                        .px(px(10.))
                        .gap(px(8.))
                        .rounded_full()
                        .bg(crate::theme::msg_service_bg())
                        .text_color(rgb(0xffffff))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(service_check(checked, start))
                        .child(label),
                )
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |app, cx| {
                        app.notification_settings.preview_change =
                            Some((app.notify_view, std::time::Instant::now()));
                        app.change_notify_view(toggle(app.notify_view), cx);
                    });
                })
        };
        // settings.style: notifyPreviewMargins, userpic and text positions.
        let bubble = div()
            .relative()
            .mx(px(40.))
            .min_h(px(58.))
            .rounded(px(8.))
            .bg(crate::theme::incoming_message_background())
            .text_color(crate::theme::window_fg())
            .text_size(px(13.))
            .line_height(px(18.))
            .pl(px(64.))
            .pr(px(14.))
            .pt(px(9.))
            .pb(px(10.))
            .child(
                div()
                    .absolute()
                    .left(px(14.))
                    .top(px(11.))
                    .size(px(36.))
                    .rounded_full()
                    .overflow_hidden()
                    .child(if mode == NotifyView::Nothing {
                        logo(36.).into_any_element()
                    } else {
                        img("icons/dino.svg").size_full().into_any_element()
                    }),
            )
            .child(
                div()
                    .h(px(21.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(mode.title("Dino Rex")),
            )
            .child(div().line_clamp(2).child(crate::emoji::text_element(
                mode.text("It's morning in Tokyo 😎"),
                13.,
            )));
        let sample = div()
            .relative()
            .pt(px(20.))
            .child(
                img(crate::theme::wallpaper_asset_path())
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .absolute()
                    .inset_0(),
            )
            .child(bubble)
            .child(
                div()
                    .flex()
                    .h(px(58.))
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(check(
                        "Name",
                        |m| m != NotifyView::Nothing,
                        NotifyView::toggle_name,
                    ))
                    .child(check(
                        "Text",
                        |m| m == NotifyView::Preview,
                        NotifyView::toggle_text,
                    )),
            );
        // The fixed 392 px layer fits both English strings on one line.
        let sliding = fraction
            != if self.desktop_notifications_enabled {
                1.
            } else {
                0.
            };
        Some(
            div()
                .relative()
                .mx(px(-16.))
                .overflow_hidden()
                .when(sliding, |wrap| {
                    wrap.h(px((20. + 58. + 58.) * fraction)).child(
                        canvas(
                            |_, _, _| (),
                            |_, (), window, _| window.request_animation_frame(),
                        )
                        .absolute()
                        .inset_0(),
                    )
                })
                .child(sample)
                .into_any_element(),
        )
    }

    pub(crate) fn render_notification_categories(
        &self,
        owner: &WeakEntity<Self>,
        cx: &App,
    ) -> impl IntoElement {
        let desktop_owner = owner.clone();
        // `settings_notifications.cpp` global switches below Desktop notifications.
        let alert_switch =
            |id: &'static str, label: &'static str, checked: bool, apply: fn(&mut Self, bool)| {
                let owner = owner.clone();
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(label)
                    .child(
                        Switch::new(id)
                            .checked(checked)
                            .on_change(move |checked, _, cx| {
                                let checked = *checked;
                                let _ = owner.update(cx, |app, cx| {
                                    apply(app, checked);
                                    app.persist_ui_preferences();
                                    cx.notify();
                                });
                            }),
                    )
            };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Global settings"),
            )
            .child(
                // `lng_settings_desktop_notify`: Telegram's own popups above the taskbar.
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child("Desktop notifications")
                    .child(
                        Switch::new("desktop-notifications")
                            .checked(self.desktop_notifications_enabled)
                            .on_change(move |checked, _, cx| {
                                let checked = *checked;
                                let _ = desktop_owner.update(cx, |app, cx| {
                                    app.notification_settings.preview_slide = Some((
                                        app.sample_visibility(cx),
                                        std::time::Instant::now(),
                                    ));
                                    app.desktop_notifications_enabled = checked;
                                    if !checked {
                                        app.clear_all_notifications(cx);
                                    }
                                    app.persist_ui_preferences();
                                    cx.notify();
                                });
                            }),
                    ),
            )
            // `lng_settings_alert_windows`, `lng_settings_sound_allowed`.
            .child(alert_switch(
                "notify-flash",
                "Flash the taskbar icon",
                self.notify_flash,
                |app, checked| app.notify_flash = checked,
            ))
            .child(alert_switch(
                "notify-sound",
                "Allow sound",
                self.notify_sound,
                |app, checked| app.notify_sound = checked,
            ))
            .children(self.notification_sample(owner, cx))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Notifications for chats"),
            )
            .children(NotificationCategory::ALL.map(|category| {
                let state = &self.notification_settings.categories[category as usize];
                let open = owner.clone();
                let toggle = owner.clone();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new(("notification-category", category as usize))
                            .ghost()
                            .flex_1()
                            .min_w_0()
                            .justify_start()
                            .label(category.label())
                            .on_click(move |_, window, cx| {
                                let _ = open.update(cx, |app, cx| {
                                    app.show_settings(
                                        SettingsPage::NotificationCategory(category),
                                        window,
                                        cx,
                                    );
                                });
                            }),
                    )
                    .when_some(state.defaults, |row, defaults| {
                        row.child(
                            Switch::new(("category-notifications-enabled", category as usize))
                                .accessibility_label(format!("{} notifications", category.label()))
                                .label(if notifications_muted(defaults) {
                                    "Muted"
                                } else {
                                    "Enabled"
                                })
                                .checked(!notifications_muted(defaults))
                                .disabled(state.saving || state.exceptions != PageState::Complete)
                                .on_change(move |checked, window, cx| {
                                    let _ = toggle.update(cx, |app, cx| {
                                        app.toggle_notification_category(
                                            category, *checked, window, cx,
                                        );
                                    });
                                }),
                        )
                    })
                    .when(
                        state.saving
                            || state.exceptions == PageState::Loading
                            || (state.defaults.is_none() && !state.defaults_failed),
                        |row| row.child(Spinner::new()),
                    )
                    .when(
                        state.defaults_failed
                            || state.error.is_some()
                            || state.exceptions == PageState::Failed,
                        |row| {
                            row.child(div().text_sm().text_color(cx.theme().danger).child(
                                if state.error.is_some() {
                                    "Save failed"
                                } else {
                                    "Unavailable"
                                },
                            ))
                        },
                    )
            }))
    }

    pub(crate) fn render_notification_settings(
        &self,
        category: NotificationCategory,
        owner: &WeakEntity<Self>,
        cx: &App,
    ) -> impl IntoElement {
        let state = &self.notification_settings.categories[category as usize];
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.render_notification_defaults(category, state, owner, cx))
            .child(self.render_notification_exceptions(category, state, owner, cx))
    }

    fn render_notification_defaults(
        &self,
        category: NotificationCategory,
        state: &CategorySettings,
        owner: &WeakEntity<Self>,
        cx: &App,
    ) -> impl IntoElement {
        let section = div().flex().flex_col().gap_2();
        let Some(defaults) = state.defaults else {
            let owner = owner.clone();
            return section
                .when(state.defaults_failed, |section| {
                    section.child(
                        Button::new("retry-notification-defaults")
                            .label("Retry loading settings")
                            .on_click(move |_, window, cx| {
                                let _ = owner.update(cx, |app, _| {
                                    app.notification_settings.categories[category as usize]
                                        .defaults_failed = false;
                                    app.send(Request::LoadNotificationDefaults(category));
                                });
                                window.refresh();
                            }),
                    )
                })
                .when(!state.defaults_failed, |section| {
                    section.child(Spinner::new())
                });
        };
        let muted = notifications_muted(defaults);
        let mute_owner = owner.clone();
        let sound_owner = owner.clone();
        section
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child("Notifications")
                    .child(
                        Button::new("category-notification-mute")
                            .small()
                            .label(if muted { "Muted" } else { "Enabled" })
                            .accessibility_label(format!("{} notifications", category.label()))
                            .disabled(state.saving)
                            .dropdown_menu(move |mut menu, _, _| {
                                for (duration, label) in MUTE_OPTIONS {
                                    let owner = mute_owner.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label)
                                            .disabled(
                                                (duration == MuteDuration::Unmute && !muted)
                                                    || (duration == MuteDuration::Forever
                                                        && defaults.muted_until == Some(i32::MAX)),
                                            )
                                            .on_click(move |_, window, cx| {
                                                let _ = owner.update(cx, |app, _| {
                                                    app.change_notification_default(
                                                        category,
                                                        NotificationEdit::Mute(duration),
                                                    );
                                                });
                                                window.refresh();
                                            }),
                                    );
                                }
                                let owner = mute_owner.clone();
                                let [presets, custom] =
                                    duration_items(move |seconds, window, cx| {
                                        let _ = owner.update(cx, |app, _| {
                                            app.change_notification_default(
                                                category,
                                                NotificationEdit::Mute(MuteDuration::For(seconds)),
                                            );
                                        });
                                        window.refresh();
                                    });
                                menu.separator().item(presets).item(custom)
                            }),
                    ),
            )
            .when(!muted, |section| {
                section.child(
                    Switch::new("category-notification-sound")
                        .label("Sound")
                        .checked(defaults.sound)
                        .disabled(state.saving)
                        .on_change(move |checked, window, cx| {
                            let _ = sound_owner.update(cx, |app, _| {
                                app.change_notification_default(
                                    category,
                                    NotificationEdit::Sound(*checked),
                                );
                            });
                            window.refresh();
                        }),
                )
            })
            .when(state.saving, |section| section.child(Spinner::new()))
            .when_some(state.error.clone(), |section, error| {
                section.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .child(format!("Could not change notifications. {error}")),
                )
            })
    }

    fn render_notification_exceptions(
        &self,
        category: NotificationCategory,
        state: &CategorySettings,
        owner: &WeakEntity<Self>,
        cx: &App,
    ) -> impl IntoElement {
        let browsing = self.notification_settings.browsing;
        let filter = self
            .notification_settings
            .filter
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let mut rows: Vec<_> = self
            .chats
            .notification_chats(category)
            .filter(|(_, chat)| {
                if browsing {
                    chat.notification_override.is_none()
                        && (chat.positions.contains_key(&ChatList::Main)
                            || chat.positions.contains_key(&ChatList::Archive))
                        && (chat.title.to_lowercase().contains(&filter)
                            || chat.usernames.iter().any(|name| {
                                name.to_lowercase().contains(filter.trim_start_matches('@'))
                            }))
                } else {
                    chat.notification_override.is_some()
                }
            })
            .map(|(id, chat)| {
                (
                    id,
                    chat.title.clone(),
                    chat.notification_override,
                    self.pending_dialog_actions.contains(&id) || state.clearing.is_some(),
                )
            })
            .collect();
        rows.sort_unstable_by(|a, b| (&a.1, a.0).cmp(&(&b.1, b.0)));
        let count = rows.len();
        let rows_owner = owner.clone();
        let view = uniform_list(
            ("notification-exceptions", category as usize),
            count,
            move |range, _, _| {
                rows[range]
                    .iter()
                    .map(|(id, title, mute, pending)| {
                        let id = *id;
                        let mute = *mute;
                        let owner = rows_owner.clone();
                        let label = match mute {
                            Some(until) if i64::from(until) > unix_time() => "Muted",
                            Some(_) => "Unmuted",
                            None => "Add",
                        };
                        Button::new(("notification-chat", id as u64))
                            .ghost()
                            .w_full()
                            .h(px(42.))
                            .disabled(*pending)
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(div().min_w_0().truncate().child(title.clone()))
                                    .child(div().flex_shrink_0().text_sm().child(label)),
                            )
                            .dropdown_menu(move |mut menu, _, _| {
                                for (duration, label) in MUTE_OPTIONS {
                                    let owner = owner.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(label)
                                            .disabled(matches!(
                                                (mute, duration),
                                                (Some(0), MuteDuration::Unmute)
                                                    | (Some(i32::MAX), MuteDuration::Forever)
                                            ))
                                            .on_click(move |_, window, cx| {
                                                let _ = owner.update(cx, |app, cx| {
                                                    app.change_dialog(
                                                        id,
                                                        ChatList::Main,
                                                        DialogAction::NotificationException(
                                                            duration,
                                                        ),
                                                        cx,
                                                    );
                                                });
                                                window.refresh();
                                            }),
                                    );
                                }
                                let duration_owner = owner.clone();
                                let [presets, custom] =
                                    duration_items(move |seconds, window, cx| {
                                        let _ = duration_owner.update(cx, |app, cx| {
                                            app.change_dialog(
                                                id,
                                                ChatList::Main,
                                                DialogAction::NotificationException(
                                                    MuteDuration::For(seconds),
                                                ),
                                                cx,
                                            );
                                        });
                                        window.refresh();
                                    });
                                menu = menu.separator().item(presets).item(custom);
                                if mute.is_some() {
                                    let owner = owner.clone();
                                    menu = menu.separator().item(
                                        PopupMenuItem::new("Use default settings").on_click(
                                            move |_, window, cx| {
                                                let _ = owner.update(cx, |app, cx| {
                                                    app.change_dialog(
                                                        id,
                                                        ChatList::Main,
                                                        DialogAction::ResetNotifications,
                                                        cx,
                                                    );
                                                });
                                                window.refresh();
                                            },
                                        ),
                                    );
                                }
                                menu
                            })
                    })
                    .collect()
            },
        )
        .h(px(42. * count.min(6) as f32));
        let browse_owner = owner.clone();
        let retry_owner = owner.clone();
        let clear_owner = owner.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .pt_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Exceptions"))
                    .child(
                        Button::new("browse-notification-exceptions")
                            .small()
                            .ghost()
                            .disabled(state.clearing.is_some())
                            .label(if browsing { "Done" } else { "Add an exception" })
                            .on_click(move |_, window, cx| {
                                let _ = browse_owner.update(cx, |app, cx| {
                                    app.notification_settings.browsing = !browsing;
                                    if !browsing {
                                        app.notification_settings.filter.update(cx, |input, cx| {
                                            input.set_value("", window, cx);
                                            input.focus(window, cx);
                                        });
                                    }
                                });
                                window.refresh();
                            }),
                    ),
            )
            .when(browsing, |body| {
                body.child(Input::new(&self.notification_settings.filter).cleanable(true))
            })
            .when(count > 0, |body| body.child(view))
            .when(
                !browsing && count > 0 && state.exceptions == PageState::Complete,
                |body| {
                    body.child(
                        Button::new("clear-notification-exceptions")
                            .small()
                            .ghost()
                            .label("Delete all exceptions…")
                            .disabled(state.clearing.is_some())
                            .on_click(move |_, window, cx| {
                                let owner = clear_owner.clone();
                                window.open_alert_dialog(cx, move |alert, _, _| {
                                    let owner = owner.clone();
                                    alert
                                        .confirm()
                                        .title("Delete all exceptions?")
                                        .child(format!(
                                            "{} will use their default notification settings.",
                                            category.label()
                                        ))
                                        .ok_text("Delete")
                                        .ok_variant(ButtonVariant::Danger)
                                        .cancel_text("Cancel")
                                        .on_ok(move |_, window, cx| {
                                            let _ = owner.update(cx, |app, cx| {
                                                app.start_clearing_notification_exceptions(
                                                    category, cx,
                                                )
                                            });
                                            window.refresh();
                                            true
                                        })
                                });
                            }),
                    )
                },
            )
            .when(state.clearing.is_some(), |body| body.child(Spinner::new()))
            .when(
                state.clearing.is_none() && state.clear_failures > 0,
                |body| {
                    body.child(div().text_sm().text_color(cx.theme().danger).child(format!(
                        "Could not reset notification settings for {} chats.",
                        state.clear_failures
                    )))
                },
            )
            .when(
                count == 0 && (browsing || state.exceptions == PageState::Complete),
                |body| {
                    body.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(if browsing {
                                "No matching chats"
                            } else {
                                "No exceptions"
                            }),
                    )
                },
            )
            .when(
                !browsing && state.exceptions == PageState::Loading,
                |body| body.child(Spinner::new()),
            )
            .when(!browsing && state.exceptions == PageState::Failed, |body| {
                body.child(
                    Button::new("retry-notification-exceptions")
                        .label("Retry loading exceptions")
                        .on_click(move |_, window, cx| {
                            let _ = retry_owner
                                .update(cx, |app, _| app.load_notification_exceptions(category));
                            window.refresh();
                        }),
                )
            })
            .when(browsing, |body| {
                body.children(
                    [
                        (ChatList::Main, "Load more chats"),
                        (ChatList::Archive, "Load archived chats"),
                    ]
                    .into_iter()
                    .filter_map(|(list, label)| {
                        let state = self.chats.list_state_for(list);
                        let owner = owner.clone();
                        let button_id = if list == ChatList::Main {
                            "notification-browse-main"
                        } else {
                            "notification-browse-archive"
                        };
                        (state != PageState::Complete).then(|| {
                            Button::new(button_id)
                                .small()
                                .ghost()
                                .label(label)
                                .disabled(state == PageState::Loading)
                                .on_click(move |_, window, cx| {
                                    let _ = owner.update(cx, |app, _| {
                                        if let Some(request) = app.chats.start_list_page_for(list) {
                                            app.send(request);
                                        }
                                    });
                                    window.refresh();
                                })
                        })
                    }),
                )
            })
    }
}
