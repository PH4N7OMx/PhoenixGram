use std::time::Duration;

use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        menu::{DropdownMenu as _, PopupMenuItem},
        spinner::Spinner,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    Phoenixgram,
    devices::{DeviceChange, DeviceId, DeviceSession, DeviceSessions, SESSION_TIMEOUTS},
    search_controls::search_result_date,
    session::{Authorization, Request},
    settings_workspace::SettingsPage,
};

const REFRESH_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(crate) struct DeviceSettings {
    sessions: Option<DeviceSessions>,
    busy: bool,
    refresh_queued: bool,
    load_error: Option<String>,
    change_error: Option<String>,
    pub(crate) poll: Option<Task<()>>,
}

fn timeout_label(days: i32) -> String {
    if days <= 0 {
        return "Unavailable".into();
    }

    let (count, unit) = if days > 25 {
        ((days / 30).max(1), "month")
    } else {
        ((days / 7).max(1), "week")
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural}")
}

#[cfg(test)]
mod tests {
    use super::timeout_label;

    #[test]
    fn server_timeout_uses_the_same_units_as_the_picker() {
        for (days, expected) in [
            (0, "Unavailable"),
            (7, "1 week"),
            (14, "2 weeks"),
            (25, "3 weeks"),
            (26, "1 month"),
            (31, "1 month"),
            (60, "2 months"),
            (91, "3 months"),
            (180, "6 months"),
            (366, "12 months"),
        ] {
            assert_eq!(timeout_label(days), expected);
        }
    }
}

impl Phoenixgram {
    pub(crate) fn enter_devices(&mut self, cx: &mut Context<Self>) {
        if self.device_settings.poll.is_some() {
            return;
        }
        self.refresh_devices();
        self.device_settings.poll = Some(cx.spawn(async move |entity, cx| {
            loop {
                cx.background_executor().timer(REFRESH_INTERVAL).await;
                if entity
                    .update(cx, |app, cx| {
                        app.refresh_devices();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn refresh_devices(&mut self) {
        if self.authorization != Authorization::Ready {
            return;
        }
        if self.device_settings.busy {
            self.device_settings.refresh_queued = true;
        } else {
            self.device_settings.busy = true;
            self.device_settings.load_error = None;
            self.send(Request::LoadDevices);
        }
    }

    pub(crate) fn devices_changed(&mut self) -> bool {
        if self.device_settings.poll.is_some() {
            self.refresh_devices();
            true
        } else {
            self.device_settings.sessions = None;
            false
        }
    }

    pub(crate) fn devices_loaded(
        &mut self,
        result: Result<DeviceSessions, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.device_settings.busy = false;
        match result {
            Ok(sessions) => self.device_settings.sessions = Some(sessions),
            Err(error) => self.device_settings.load_error = Some(error),
        }
        self.check_device_details(window, cx);
        if std::mem::take(&mut self.device_settings.refresh_queued)
            && self.device_settings.poll.is_some()
        {
            self.refresh_devices();
        }
    }

    pub(crate) fn finish_device_change(
        &mut self,
        change: DeviceChange,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.device_settings.busy = false;
        self.device_settings.change_error = result.err();
        if self.device_settings.change_error.is_none()
            && let Some(sessions) = &mut self.device_settings.sessions
        {
            sessions.apply(change);
        }
        self.check_device_details(window, cx);
        self.device_settings.refresh_queued = false;
        if self.device_settings.poll.is_some() {
            self.refresh_devices();
        }
    }

    fn check_device_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(SettingsPage::DeviceDetails(id)) = self.settings_page
            && self
                .device_settings
                .sessions
                .as_ref()
                .is_some_and(|sessions| sessions.get(id).is_none())
        {
            self.show_settings(SettingsPage::Devices, window, cx);
        }
    }

    fn change_device(&mut self, change: DeviceChange, cx: &mut Context<Self>) {
        if self.authorization == Authorization::Ready
            && !self.device_settings.busy
            && self
                .device_settings
                .sessions
                .as_ref()
                .is_some_and(|sessions| sessions.allows(change))
        {
            self.device_settings.busy = true;
            self.device_settings.change_error = None;
            self.send(Request::ChangeDevice(change));
            cx.notify();
        }
    }

    fn confirm_termination(&self, id: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        let change = id.map_or(DeviceChange::TerminateOthers, DeviceChange::Terminate);
        let title = match id {
            Some(_) => "Terminate this session?",
            None => "Terminate all other sessions?",
        };
        let owner = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let owner = owner.clone();
            alert
                .confirm()
                .title(title)
                .description(if id.is_some() {
                    "This device will be signed out of your Telegram account."
                } else {
                    "All other devices will be signed out of your Telegram account."
                })
                .ok_text("Terminate")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("Cancel")
                .on_ok(move |_, _, cx| {
                    owner
                        .update(cx, |app, cx| {
                            if app.device_settings.busy {
                                return false;
                            }
                            app.change_device(change, cx);
                            true
                        })
                        .unwrap_or(true)
                })
        });
    }

    fn device_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(self.device_settings.busy, |body| {
                body.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(Spinner::new())
                        .child("Updating sessions…"),
                )
            })
            .children(
                self.device_settings
                    .change_error
                    .iter()
                    .chain(self.device_settings.load_error.iter())
                    .map(|error| {
                        div()
                            .text_sm()
                            .text_color(cx.theme().danger)
                            .child(error.clone())
                    }),
            )
    }

    pub(crate) fn render_devices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.device_status(cx));
        if let Some(sessions) = &self.device_settings.sessions {
            let current = sessions.get(DeviceId::Current);
            let (incomplete, active): (Vec<_>, Vec<_>) = sessions
                .sessions
                .iter()
                .filter(|device| device.id != DeviceId::Current)
                .partition(|device| device.incomplete);
            body = body
                .when_some(current, |body, device| {
                    body.child(self.device_section("This device", [device], cx))
                })
                .when(sessions.allows(DeviceChange::TerminateOthers), |body| {
                    body.child(
                        Button::new("terminate-other-sessions")
                            .danger()
                            .label("Terminate all other sessions")
                            .disabled(self.device_settings.busy)
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.confirm_termination(None, window, cx)
                            })),
                    )
                })
                .when(!incomplete.is_empty(), |body| {
                    body.child(self.device_section("Incomplete login attempts", incomplete, cx))
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("These devices have not finished signing in."),
                        )
                })
                .when(active.is_empty(), |body| {
                    body.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("No other active devices"),
                    )
                })
                .when(!active.is_empty(), |body| {
                    body.child(self.device_section("Active Devices", active, cx))
                })
                .child(self.render_device_timeout(sessions.ttl_days, cx));
        }
        body.child(
            Button::new("refresh-device-sessions")
                .ghost()
                .icon(IconName::RefreshCw)
                .label("Refresh")
                .disabled(self.device_settings.busy)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.refresh_devices();
                    cx.notify();
                })),
        )
    }

    fn device_section<'a>(
        &self,
        title: &'static str,
        devices: impl IntoIterator<Item = &'a DeviceSession>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .children(devices.into_iter().map(|device| {
                let id = device.id;
                let key = match id {
                    DeviceId::Current => "current-device".into(),
                    DeviceId::Other(hash) => ElementId::from(("other-device", hash as usize)),
                };
                let model = if device.model.trim().is_empty() {
                    "Unknown device"
                } else {
                    &device.model
                };
                let activity = if id == DeviceId::Current {
                    "Online".into()
                } else if device.active_at > 0 {
                    search_result_date(device.active_at)
                } else {
                    String::new()
                };
                Button::new(key)
                    .ghost()
                    .w_full()
                    .h_auto()
                    .py_2()
                    .justify_start()
                    .accessibility_label(format!("{model} {activity}"))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start()
                                    .child(div().w_full().truncate().child(model.to_owned()))
                                    .when(!device.application.is_empty(), |body| {
                                        body.child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_sm()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(device.application.clone()),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .flex_shrink_0()
                                    .child(activity),
                            ),
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.show_settings(SettingsPage::DeviceDetails(id), window, cx);
                    }))
            }))
    }

    fn render_device_timeout(&self, days: i32, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .pt_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Terminate old sessions"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child("If inactive for…")
                    .child(
                        Button::new("device-session-timeout")
                            .small()
                            .label(timeout_label(days))
                            .accessibility_label(format!(
                                "Inactive session timeout, {}",
                                timeout_label(days)
                            ))
                            .disabled(self.device_settings.busy)
                            .dropdown_menu(move |menu, _, _| {
                                SESSION_TIMEOUTS.into_iter().fold(menu, |menu, choice| {
                                    let owner = owner.clone();
                                    menu.item(
                                        PopupMenuItem::new(timeout_label(choice))
                                            .disabled(choice == days)
                                            .on_click(move |_, _, cx| {
                                                let _ = owner.update(cx, |app, cx| {
                                                    app.change_device(
                                                        DeviceChange::SetTimeout(choice),
                                                        cx,
                                                    )
                                                });
                                            }),
                                    )
                                })
                            }),
                    ),
            )
    }

    pub(crate) fn render_device_details(
        &self,
        id: DeviceId,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(self.device_status(cx));
        if let Some(device) = self
            .device_settings
            .sessions
            .as_ref()
            .and_then(|sessions| sessions.get(id))
        {
            body = body
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(
                    if device.model.trim().is_empty() {
                        "Unknown device".to_owned()
                    } else {
                        device.model.clone()
                    },
                ))
                .when_some(
                    (device.active_at > 0)
                        .then(|| jiff::Timestamp::from_second(i64::from(device.active_at)).ok())
                        .flatten(),
                    |body, timestamp| {
                        body.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    timestamp
                                        .to_zoned_datetime(jiff::tz::TimeZone::system())
                                        .strftime("Last active %b %-d, %Y at %H:%M")
                                        .to_string(),
                                ),
                        )
                    },
                )
                .children(
                    [
                        ("Application", &device.application),
                        ("System version", &device.system),
                        ("IP address", &device.ip),
                        ("Location", &device.location),
                    ]
                    .into_iter()
                    .filter(|(_, value)| !value.is_empty())
                    .map(|(label, value)| {
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(label),
                            )
                            .child(div().whitespace_normal().child(value.clone()))
                    }),
                )
                .when(!device.location.is_empty(), |body| {
                    body.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Location is estimated from the IP address."),
                    )
                });
            if let DeviceId::Other(hash) = id {
                body = body.child(
                    Button::new("terminate-device-session")
                        .danger()
                        .label("Terminate Session")
                        .disabled(self.device_settings.busy)
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.confirm_termination(Some(hash), window, cx)
                        })),
                );
            }
        } else {
            body = body.child("Session details are unavailable.");
        }
        body
    }
}
