use std::time::Duration;

use gpui_kit::{
    component::{
        ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        notification::Notification,
        spinner::Spinner,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    CloseProfileAvatarViewer, Phoenixgram,
    icons::{self, TgIcon},
    session::{Authorization, Request, SelfProfile},
    settings_workspace::SettingsPage,
};

const BIO_LIMIT: isize = 70;
const USERNAME_CHECK_DEBOUNCE: Duration = Duration::from_millis(450);

pub(crate) struct ProfileWorkspace {
    pub data: Option<SelfProfile>,
    pub loading: bool,
    pub saving: bool,
    pub error: Option<String>,
    pub editing_name: bool,
    pub first_name_input: Entity<InputState>,
    pub last_name_input: Entity<InputState>,
    pub bio_input: Entity<InputState>,
    pub bio_dirty: bool,
    pub editing_username: bool,
    pub username_input: Entity<InputState>,
    pub username_status: Option<(String, Result<bool, String>)>,
    pub username_timer: Option<Task<()>>,
    /// Active avatar lightbox `(peer_id, title, photo_id)` shared by My Profile and Peer Info.
    pub avatar_lightbox: Option<(i64, String, i64)>,
}

impl ProfileWorkspace {
    pub(crate) fn new(
        window: &mut Window,
        cx: &mut Context<Phoenixgram>,
    ) -> (Self, [Subscription; 4]) {
        let first_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("First name"));
        let last_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Last name"));
        let bio_input = cx.new(|cx| InputState::new(window, cx).placeholder("Bio"));
        let username_input = cx.new(|cx| InputState::new(window, cx).placeholder("Username"));

        let first_sub = cx.subscribe_in(&first_name_input, window, |app, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                app.save_profile_name(window, cx);
            }
        });
        let last_sub = cx.subscribe_in(&last_name_input, window, |app, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                app.save_profile_name(window, cx);
            }
        });
        let bio_sub = cx.subscribe_in(
            &bio_input,
            window,
            |app, _, event, window, cx| match event {
                InputEvent::Change => {
                    let text = app.profile.bio_input.read(cx).value().to_string();
                    let current = app
                        .profile
                        .data
                        .as_ref()
                        .map(|p| p.bio.as_str())
                        .unwrap_or_default();
                    app.profile.bio_dirty = text != current;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => app.save_profile_bio(window, cx),
                _ => {}
            },
        );
        let username_sub =
            cx.subscribe_in(
                &username_input,
                window,
                |app, _, event, window, cx| match event {
                    InputEvent::Change => app.schedule_username_check(cx),
                    InputEvent::PressEnter { .. } => app.save_profile_username(window, cx),
                    _ => {}
                },
            );

        (
            Self {
                data: None,
                loading: false,
                saving: false,
                error: None,
                editing_name: false,
                first_name_input,
                last_name_input,
                bio_input,
                bio_dirty: false,
                editing_username: false,
                username_input,
                username_status: None,
                username_timer: None,
                avatar_lightbox: None,
            },
            [first_sub, last_sub, bio_sub, username_sub],
        )
    }

    pub(crate) fn reset(&mut self) {
        self.data = None;
        self.loading = false;
        self.saving = false;
        self.error = None;
        self.editing_name = false;
        self.bio_dirty = false;
        self.editing_username = false;
        self.username_status = None;
        self.username_timer = None;
        self.avatar_lightbox = None;
    }
}

pub(crate) fn validate_username_format(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim().trim_start_matches('@');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.len() < 5 {
        return Err("Username must be at least 5 characters.");
    }
    if trimmed.len() > 32 {
        return Err("Username is too long.");
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("Use only a-z, 0-9, and underscores.");
    }
    if trimmed.starts_with(|c: char| c.is_ascii_digit() || c == '_') || trimmed.ends_with('_') {
        return Err("Start with a letter and do not end with an underscore.");
    }
    Ok(trimmed.to_owned())
}

impl Phoenixgram {
    pub(crate) fn enter_my_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.profile.error = None;
        self.profile.editing_name = false;
        self.profile.editing_username = false;
        self.profile.username_status = None;
        if let Some(profile) = self.profile.data.clone() {
            self.sync_profile_inputs(&profile, true, window, cx);
        }
        if !self.profile.loading {
            self.profile.loading = true;
            self.send(Request::LoadProfile);
        }
    }

    pub(crate) fn sync_profile_inputs(
        &mut self,
        profile: &SelfProfile,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if force || !self.profile.bio_dirty {
            let bio = profile.bio.clone();
            self.profile
                .bio_input
                .update(cx, |input, cx| input.set_value(bio, window, cx));
            self.profile.bio_dirty = false;
        }
        if force || !self.profile.editing_name {
            let first = profile.first_name.clone();
            let last = profile.last_name.clone();
            self.profile
                .first_name_input
                .update(cx, |input, cx| input.set_value(first, window, cx));
            self.profile
                .last_name_input
                .update(cx, |input, cx| input.set_value(last, window, cx));
        }
        if force || !self.profile.editing_username {
            let username = profile.username.clone();
            self.profile
                .username_input
                .update(cx, |input, cx| input.set_value(username, window, cx));
            self.profile.username_status = None;
        }
    }

    pub(crate) fn on_profile_loaded(
        &mut self,
        result: Result<SelfProfile, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.profile.loading = false;
        match result {
            Ok(profile) => {
                self.sync_profile_inputs(&profile, false, window, cx);
                self.profile.data = Some(profile);
                self.profile.error = None;
                true
            }
            Err(error) => {
                if self.settings_page == Some(SettingsPage::MyProfile) {
                    self.profile.error = Some(error);
                    true
                } else {
                    false
                }
            }
        }
    }

    pub(crate) fn on_profile_saved(
        &mut self,
        result: Result<SelfProfile, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.profile.saving = false;
        match result {
            Ok(profile) => {
                self.profile.editing_name = false;
                self.profile.editing_username = false;
                self.profile.bio_dirty = false;
                self.profile.username_status = None;
                self.profile.error = None;
                self.sync_profile_inputs(&profile, true, window, cx);
                self.profile.data = Some(profile);
                window.push_notification(Notification::info("Profile updated."), cx);
                true
            }
            Err(error) => {
                self.profile.error = Some(error);
                true
            }
        }
    }

    pub(crate) fn on_username_checked(
        &mut self,
        username: String,
        available: Result<bool, String>,
    ) -> bool {
        if !self.profile.editing_username {
            return false;
        }
        self.profile.username_status = Some((username, available));
        true
    }

    fn save_profile_name(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready || self.profile.saving {
            return;
        }
        let first_name = self
            .profile
            .first_name_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let last_name = self
            .profile
            .last_name_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        if first_name.is_empty() {
            self.profile.error = Some("First name cannot be empty.".into());
            cx.notify();
            return;
        }
        self.profile.saving = true;
        self.profile.error = None;
        self.send(Request::SaveProfileName {
            first_name,
            last_name,
        });
        cx.notify();
    }

    fn save_profile_bio(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready || self.profile.saving {
            return;
        }
        let bio = self
            .profile
            .bio_input
            .read(cx)
            .value()
            .replace(['\r', '\n'], " ");
        if bio.chars().count() as isize > BIO_LIMIT {
            self.profile.error = Some(format!("Bio cannot exceed {BIO_LIMIT} characters."));
            cx.notify();
            return;
        }
        self.profile.saving = true;
        self.profile.error = None;
        self.send(Request::SaveProfileBio(bio));
        cx.notify();
    }

    fn schedule_username_check(&mut self, cx: &mut Context<Self>) {
        let raw = self.profile.username_input.read(cx).value().to_string();
        let current = self
            .profile
            .data
            .as_ref()
            .map(|p| p.username.as_str())
            .unwrap_or_default();
        match validate_username_format(&raw) {
            Ok(normalized) => {
                if normalized.is_empty() || normalized.eq_ignore_ascii_case(current) {
                    self.profile.username_timer = None;
                    self.profile.username_status = None;
                    cx.notify();
                    return;
                }
                self.profile.username_status = None;
                self.profile.username_timer = Some(cx.spawn(async move |entity, cx| {
                    cx.background_executor()
                        .timer(USERNAME_CHECK_DEBOUNCE)
                        .await;
                    let _ = entity.update(cx, |app, cx| {
                        app.send(Request::CheckUsername(normalized));
                        cx.notify();
                    });
                }));
            }
            Err(message) => {
                self.profile.username_timer = None;
                self.profile.username_status = Some((raw, Err(message.into())));
                cx.notify();
            }
        }
    }

    fn save_profile_username(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready || self.profile.saving {
            return;
        }
        let raw = self.profile.username_input.read(cx).value().to_string();
        let normalized = match validate_username_format(&raw) {
            Ok(name) => name,
            Err(message) => {
                self.profile.error = Some(message.into());
                cx.notify();
                return;
            }
        };
        self.profile.username_timer = None;
        self.profile.saving = true;
        self.profile.error = None;
        self.send(Request::SaveUsername(normalized));
        cx.notify();
    }

    fn pick_profile_photo(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready
            || self.profile.saving
            || self.file_picker_open
        {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose profile photo (JPEG or PNG)".into()),
        });
        self.file_picker_open = true;
        self.profile.error = None;
        cx.notify();
        cx.spawn(async move |entity, cx| {
            let paths = picker.await;
            let selected = if let Ok(Ok(Some(paths))) = paths {
                paths.into_iter().next_back()
            } else {
                None
            };
            let _ = entity.update(cx, |app, cx| {
                app.file_picker_open = false;
                if let Some(path) = selected {
                    if !crate::photo_upload::is_supported(&path) {
                        app.profile.error = Some(
                            "Choose a static JPEG or PNG image for your profile photo.".into(),
                        );
                    } else if app.authorization == Authorization::Ready {
                        app.profile.saving = true;
                        app.send(Request::UploadProfilePhoto(path));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn render_settings_profile_header(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let profile = self.profile.data.as_ref();
        let peer_id = profile.map_or(0, |p| p.id);
        let full_name = profile
            .map(SelfProfile::full_name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "My Profile".into());
        let subtitle = match profile {
            Some(p) => match (p.formatted_phone(), p.display_username()) {
                (phone, Some(username)) if !phone.is_empty() => format!("{phone} · {username}"),
                (phone, None) if !phone.is_empty() => phone,
                (_, Some(username)) => username,
                _ => "Tap to view profile".into(),
            },
            None => "Loading account…".into(),
        };

        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("settings-profile-cover")
                    .w_full()
                    .px(px(20.))
                    .py(px(14.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .hover(|style| style.bg(crate::theme::window_hover()))
                    .child(self.render_peer_avatar_cached(
                        peer_id,
                        &full_name,
                        false,
                        60.,
                        cx.weak_entity(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(15.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(crate::theme::window_bold_foreground())
                                    .child(full_name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(crate::theme::window_subtext())
                                    .child(subtitle),
                            ),
                    )
                    .child(icons::render(
                        TgIcon::MenuEdit,
                        crate::theme::menu_icon_fg(),
                    ))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.show_settings(SettingsPage::MyProfile, window, cx);
                    })),
            )
            .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
            .child(
                div()
                    .id("settings-my-profile-row")
                    .w_full()
                    .h(px(46.))
                    .pl(px(20.))
                    .pr(px(22.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .hover(|style| style.bg(crate::theme::window_hover()))
                    .child(icons::render(
                        TgIcon::MenuProfile,
                        crate::theme::menu_icon_color(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.))
                            .text_color(crate::theme::window_bold_foreground())
                            .child("My Profile"),
                    )
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.show_settings(SettingsPage::MyProfile, window, cx);
                    })),
            )
    }

    pub(crate) fn render_my_profile_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let profile = self.profile.data.as_ref();
        let peer_id = profile.map_or(0, |p| p.id);
        let full_name = profile
            .map(SelfProfile::full_name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "My Profile".into());
        let has_photo = profile.is_some_and(|p| p.photo_id.is_some());
        let phone = profile
            .map(SelfProfile::formatted_phone)
            .filter(|phone| !phone.is_empty())
            .unwrap_or_else(|| "Unavailable".into());
        let username = profile
            .and_then(SelfProfile::display_username)
            .unwrap_or_else(|| "None".into());
        let collectible = profile
            .map(|p| p.collectible_usernames.clone())
            .unwrap_or_default();

        let bio_len = self.profile.bio_input.read(cx).value().chars().count() as isize;
        let bio_remaining = BIO_LIMIT - bio_len;
        let bio_over = bio_remaining < 0;

        div()
            .flex()
            .flex_col()
            .when(self.profile.loading && profile.is_none(), |col| {
                col.child(
                    div()
                        .py_6()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(Spinner::new())
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(crate::theme::window_subtext())
                                .child("Loading profile…"),
                        ),
                )
            })
            .child(
                div()
                    .w_full()
                    .pt(px(18.))
                    .pb(px(14.))
                    .px(px(20.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .relative()
                            .size(px(90.))
                            .child(
                                div()
                                    .id("profile-large-avatar")
                                    .size_full()
                                    .rounded_full()
                                    .when(has_photo, |avatar| avatar.cursor_pointer())
                                    .child(self.render_peer_avatar_cached(
                                        peer_id,
                                        &full_name,
                                        false,
                                        90.,
                                        cx.weak_entity(),
                                    ))
                                    .when_some(
                                        profile.and_then(|p| p.photo_id.map(|pid| (p.id, p.full_name(), pid))),
                                        |avatar, (peer_id, title, photo_id)| {
                                            avatar.on_click(cx.listener(move |app, _, window, cx| {
                                                app.open_avatar_lightbox(
                                                    peer_id,
                                                    title.clone(),
                                                    photo_id,
                                                    window,
                                                    cx,
                                                );
                                            }))
                                        },
                                    ),
                            )
                            .child(
                                Button::new("upload-profile-photo")
                                    .small()
                                    .ghost()
                                    .p_0()
                                    .absolute()
                                    .bottom(px(0.))
                                    .right(px(0.))
                                    .size(px(30.))
                                    .rounded_full()
                                    .bg(crate::theme::dialog_active())
                                    .border_2()
                                    .border_color(crate::theme::window_bg())
                                    .disabled(self.profile.saving || self.file_picker_open)
                                    .tooltip("Set profile photo")
                                    .accessibility_label("Set profile photo")
                                    .child(icons::render_sized(TgIcon::MenuPhotoSet, 16., white()))
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.pick_profile_photo(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(12.))
                            .max_w_full()
                            .truncate()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(crate::theme::window_bold_foreground())
                            .child(full_name.clone()),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .text_size(px(13.))
                            .text_color(crate::theme::window_active_text())
                            .child("online"),
                    )
                    .child(
                        div()
                            .mt(px(10.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .child(
                                Button::new("profile-action-set-photo")
                                    .small()
                                    .ghost()
                                    .disabled(self.profile.saving || self.file_picker_open)
                                    .child("Set Photo")
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.pick_profile_photo(window, cx);
                                    })),
                            )
                            .when(has_photo, |row| {
                                row.child(
                                    Button::new("profile-action-remove-photo")
                                        .small()
                                        .ghost()
                                        .disabled(self.profile.saving)
                                        .text_color(cx.theme().danger)
                                        .child("Remove Photo")
                                        .on_click(cx.listener(|app, _, _, cx| {
                                            app.profile.saving = true;
                                            app.profile.error = None;
                                            app.send(Request::DeleteProfilePhoto);
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .when_some(self.profile.error.clone(), |col, error| {
                col.child(
                    div()
                        .mx(px(20.))
                        .mb(px(10.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(cx.theme().danger.opacity(0.1))
                        .text_size(px(12.5))
                        .text_color(cx.theme().danger)
                        .child(error),
                )
            })
            .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
            .child(
                div()
                    .px(px(20.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(crate::theme::window_active_text())
                                    .child("Bio"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(if bio_over {
                                        cx.theme().danger
                                    } else {
                                        crate::theme::window_subtext()
                                    })
                                    .child(format!("{bio_remaining}")),
                            ),
                    )
                    .child(
                        div()
                            .pb(px(4.))
                            .border_b_1()
                            .border_color(if bio_over {
                                cx.theme().danger
                            } else {
                                cx.theme().border
                            })
                            .child(
                                Input::new(&self.profile.bio_input)
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_bordered(false),
                            ),
                    )
                    .when(self.profile.bio_dirty, |sec| {
                        sec.child(
                            div()
                                .flex()
                                .justify_end()
                                .gap_2()
                                .pt(px(4.))
                                .child(
                                    Button::new("save-profile-bio")
                                        .small()
                                        .primary()
                                        .disabled(self.profile.saving || bio_over)
                                        .child(if self.profile.saving {
                                            "Saving…"
                                        } else {
                                            "Save"
                                        })
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.save_profile_bio(window, cx);
                                        })),
                                ),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(crate::theme::window_subtext())
                            .child("Any details such as age, occupation or city.\nExample: 23 y.o. designer from San Francisco."),
                    ),
            )
            .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
            .child(
                Self::profile_info_row(
                    "profile-row-name",
                    TgIcon::MenuProfile,
                    full_name,
                    "Name",
                    cx.listener(|app, _, window, cx| {
                        app.profile.editing_name = !app.profile.editing_name;
                        if app.profile.editing_name {
                            if let Some(data) = app.profile.data.clone() {
                                app.sync_profile_inputs(&data, true, window, cx);
                            }
                            app.profile
                                .first_name_input
                                .update(cx, |input, cx| input.focus(window, cx));
                        }
                        cx.notify();
                    }),
                ),
            )
            .when(self.profile.editing_name, |col| {
                let reduce_motion = cx.reduce_motion();
                let editor = div()
                    .mx(px(20.))
                    .mb(px(10.))
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(crate::theme::window_hover())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        Input::new(&self.profile.first_name_input)
                            .appearance(false)
                            .bordered(true),
                    )
                    .child(
                        Input::new(&self.profile.last_name_input)
                            .appearance(false)
                            .bordered(true),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("cancel-profile-name")
                                    .small()
                                    .ghost()
                                    .child("Cancel")
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.profile.editing_name = false;
                                        app.profile.error = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("save-profile-name")
                                    .small()
                                    .primary()
                                    .disabled(self.profile.saving)
                                    .child("Save")
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.save_profile_name(window, cx);
                                    })),
                            ),
                    );
                col.child(if reduce_motion {
                    editor.into_any_element()
                } else {
                    editor
                        .with_animation(
                            "profile-edit-name-open",
                            Animation::new(crate::theme::anim_duration(
                                crate::theme::ANIM_FAST_MS,
                            ))
                            .with_easing(crate::theme::ease_out_cubic),
                            |el, p| el.opacity(p).relative().top(px(6.0 * (1.0 - p))),
                        )
                        .into_any_element()
                })
            })
            .child(
                Self::profile_info_row(
                    "profile-row-phone",
                    TgIcon::MenuPhone,
                    phone.clone(),
                    "Phone Number",
                    cx.listener(move |app, _, window, cx| {
                        if let Some(p) = app.profile.data.as_ref() {
                            let formatted = p.formatted_phone();
                            if !formatted.is_empty() {
                                cx.write_to_clipboard(ClipboardItem::new_string(formatted));
                                window.push_notification(
                                    Notification::info("Phone number copied."),
                                    cx,
                                );
                            }
                        }
                    }),
                ),
            )
            .child(
                Self::profile_info_row(
                    "profile-row-username",
                    TgIcon::MenuUsername,
                    username,
                    "Username",
                    cx.listener(|app, _, window, cx| {
                        app.profile.editing_username = !app.profile.editing_username;
                        if app.profile.editing_username {
                            if let Some(data) = app.profile.data.clone() {
                                app.sync_profile_inputs(&data, true, window, cx);
                            }
                            app.profile
                                .username_input
                                .update(cx, |input, cx| input.focus(window, cx));
                        }
                        cx.notify();
                    }),
                ),
            )
            .when(self.profile.editing_username, |col| {
                let reduce_motion = cx.reduce_motion();
                let raw = self.profile.username_input.read(cx).value().to_string();
                let trimmed = raw.trim().trim_start_matches('@').to_owned();
                let status_line = match &self.profile.username_status {
                    Some((checked, Ok(true))) if checked == &trimmed && !trimmed.is_empty() => {
                        Some((format!("@{trimmed} is available."), crate::theme::box_text_good()))
                    }
                    Some((checked, Ok(false))) if checked == &trimmed => {
                        Some((format!("@{trimmed} is already taken."), crate::theme::box_text_error()))
                    }
                    Some((_, Err(err))) => Some((err.clone(), crate::theme::box_text_error())),
                    _ if !trimmed.is_empty() => {
                        Some((format!("Link: https://t.me/{trimmed}"), crate::theme::window_subtext()))
                    }
                    _ => Some(("Clear field to remove your username.".into(), crate::theme::window_subtext())),
                };
                let editor = div()
                    .mx(px(20.))
                    .mb(px(12.))
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(crate::theme::window_hover())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        Input::new(&self.profile.username_input)
                            .appearance(false)
                            .bordered(true),
                    )
                    .when_some(status_line, |box_col, (text, color)| {
                        box_col.child(div().text_size(px(12.)).text_color(color).child(text))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("cancel-profile-username")
                                    .small()
                                    .ghost()
                                    .child("Cancel")
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.profile.editing_username = false;
                                        app.profile.username_timer = None;
                                        app.profile.username_status = None;
                                        app.profile.error = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("save-profile-username")
                                    .small()
                                    .primary()
                                    .disabled(self.profile.saving)
                                    .child("Save")
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.save_profile_username(window, cx);
                                    })),
                            ),
                    );
                col.child(if reduce_motion {
                    editor.into_any_element()
                } else {
                    editor
                        .with_animation(
                            "profile-edit-username-open",
                            Animation::new(crate::theme::anim_duration(
                                crate::theme::ANIM_FAST_MS,
                            ))
                            .with_easing(crate::theme::ease_out_cubic),
                            |el, p| el.opacity(p).relative().top(px(6.0 * (1.0 - p))),
                        )
                        .into_any_element()
                })
            })
            .when(!collectible.is_empty(), |col| {
                col.child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
                    .child(
                        div()
                            .px(px(20.))
                            .pt(px(12.))
                            .pb(px(4.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(crate::theme::window_active_text())
                            .child("Collectible Usernames"),
                    )
                    .children(collectible.into_iter().map(|handle| {
                        let copy_handle = format!("@{handle}");
                        Self::profile_info_row(
                            SharedString::from(format!("profile-collectible-{handle}")),
                            TgIcon::MenuUsername,
                            copy_handle.clone(),
                            "Fragment username",
                            cx.listener(move |_, _, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_handle.clone(),
                                ));
                                window.push_notification(
                                    Notification::info("Username copied."),
                                    cx,
                                );
                            }),
                        )
                    }))
            })
    }

    pub(crate) fn open_avatar_lightbox(
        &mut self,
        peer: i64,
        title: String,
        photo_id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profile.avatar_lightbox = Some((peer, title, photo_id));
        self.request_avatar(crate::session::AvatarKey { peer, photo_id }, cx);
        self.profile_avatar_viewer_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_profile_avatar_viewer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.profile.avatar_lightbox.take().is_none() {
            return;
        }
        if self.settings_state.is_visible() {
            self.settings_focus.focus(window, cx);
        } else if self.chats.selected().is_some() && !self.pinned_list_open {
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn render_profile_avatar_viewer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((peer, name, photo_id)) = self.profile.avatar_lightbox.clone() else {
            return div().into_any_element();
        };
        let key = crate::session::AvatarKey { peer, photo_id };
        let raw_bytes = self.avatars.cached_raw(key);
        let should_request = raw_bytes.is_none() && self.avatars.should_request(key);
        let owner = cx.weak_entity();
        let reduce_motion = cx.reduce_motion();

        let overlay = div()
            .occlude()
            .absolute()
            .inset_0()
            .when(should_request, |viewer| {
                viewer.on_children_prepainted(move |_, window, cx| {
                    let owner = owner.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |app, cx| app.request_avatar(key, cx));
                    });
                })
            })
            .child(
                div()
                    .id("profile-avatar-lightbox")
                    .occlude()
                    .track_focus(&self.profile_avatar_viewer_focus)
                    .key_context("PhoenixgramProfileAvatarViewer")
                    .on_action(
                        cx.listener(|app, _: &CloseProfileAvatarViewer, window, cx| {
                            app.close_profile_avatar_viewer(window, cx);
                        }),
                    )
                    .size_full()
                    .bg(crate::theme::media_view_background())
                    .flex()
                    .flex_col()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, window, cx| {
                            app.close_profile_avatar_viewer(window, cx);
                        }),
                    )
                    .child(
                        div()
                            .h(px(52.))
                            .px(px(18.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(white())
                                    .child(name),
                            )
                            .child(
                                Button::new("close-profile-avatar-viewer")
                                    .small()
                                    .ghost()
                                    .p_0()
                                    .size(px(36.))
                                    .rounded_full()
                                    .child(icons::render(TgIcon::Close, white()))
                                    .tooltip("Close (Esc)")
                                    .accessibility_label("Close photo")
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.close_profile_avatar_viewer(window, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p(px(28.))
                            .child(
                                div()
                                    .id("profile-avatar-lightbox-frame")
                                    .occlude()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(if let Some(bytes) = raw_bytes {
                                        let photo = canvas(
                                            |_, _, _| (),
                                            move |bounds, (), window, _| {
                                                let scale = window.scale_factor().clamp(1.0, 4.0);
                                                let phys_px = (f32::from(bounds.size.width) * scale)
                                                    .round()
                                                    .clamp(64.0, 1024.0)
                                                    as u32;
                                                let Some(image) =
                                                    crate::avatars::cached_avatar_render(
                                                        key, &bytes, phys_px, false,
                                                    )
                                                else {
                                                    return;
                                                };
                                                let _ = window.paint_image(
                                                    bounds,
                                                    bounds,
                                                    Corners::all(px(12.)),
                                                    image,
                                                    0,
                                                    false,
                                                );
                                            },
                                        )
                                        .size(px(480.));
                                        if reduce_motion {
                                            photo.into_any_element()
                                        } else {
                                            photo
                                                .with_animation(
                                                    "avatar-lightbox-img",
                                                    Animation::new(crate::theme::anim_duration(
                                                        crate::theme::ANIM_FAST_MS,
                                                    ))
                                                    .with_easing(crate::theme::ease_out_cubic),
                                                    |el, p| el.opacity(p),
                                                )
                                                .into_any_element()
                                        }
                                    } else {
                                        Spinner::new().color(white()).into_any_element()
                                    }),
                            ),
                    ),
            );

        if reduce_motion {
            overlay.into_any_element()
        } else {
            overlay
                .with_animation(
                    "avatar-lightbox-open",
                    Animation::new(crate::theme::anim_duration(crate::theme::ANIM_BOX_MS))
                        .with_easing(crate::theme::ease_out_cubic),
                    |el, p| el.opacity(p),
                )
                .into_any_element()
        }
    }

    fn profile_info_row(
        id: impl Into<ElementId>,
        icon: TgIcon,
        value: String,
        label: &'static str,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .w_full()
            .px(px(20.))
            .py(px(11.))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(18.))
            .hover(|style| style.bg(crate::theme::window_hover()))
            .child(icons::render(icon, crate::theme::menu_icon_color()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.))
                            .text_color(crate::theme::window_bold_foreground())
                            .child(value),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(crate::theme::window_subtext())
                            .child(label),
                    ),
            )
            .on_click(on_click)
    }
}

#[cfg(test)]
mod tests {
    use super::validate_username_format;

    #[test]
    fn validates_telegram_username_rules() {
        assert_eq!(validate_username_format(""), Ok(String::new()));
        assert_eq!(validate_username_format("@alice_42"), Ok("alice_42".into()));
        assert!(validate_username_format("abc").is_err());
        assert!(validate_username_format("1alice").is_err());
        assert!(validate_username_format("_alice").is_err());
        assert!(validate_username_format("alice_").is_err());
        assert!(validate_username_format("bad-name").is_err());
    }
}
