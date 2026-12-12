use gpui_kit::{
    component::{
        Disableable as _, Sizable as _, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        checkbox::Checkbox,
        input::Input,
        menu::{ContextMenuExt as _, PopupMenuItem},
        notification::Notification,
        spinner::Spinner,
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::{
    BackFromSettings, CloseMainMenu, Phoenixgram,
    devices::DeviceId,
    icons::{self, TgIcon},
    session::{Authorization, ChatList, NotificationCategory, Request},
};

const MAIN_MENU_WIDTH: f32 = 274.;
const MAIN_MENU_COVER_HEIGHT: f32 = 134.;
const SETTINGS_LAYER_WIDTH: f32 = 392.;
const SETTINGS_TOP_BAR_HEIGHT: f32 = 56.;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum OverlayVisibility {
    #[default]
    Hidden,
    Opening(u64),
    Closing(u64),
}

impl OverlayVisibility {
    pub(crate) fn is_visible(self) -> bool {
        !matches!(self, Self::Hidden)
    }

    pub(crate) fn is_open(self) -> bool {
        matches!(self, Self::Opening(_))
    }

    pub(crate) fn is_closing(self) -> bool {
        matches!(self, Self::Closing(_))
    }

    pub(crate) fn generation(self) -> u64 {
        match self {
            Self::Hidden => 0,
            Self::Opening(seq) | Self::Closing(seq) => seq,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsPage {
    Main,
    MyProfile,
    Contacts,
    NewGroup,
    NewChannel,
    ChatSettings,
    DataAndStorage,
    PowerUsage,
    Notifications,
    NotificationCategory(NotificationCategory),
    Folders,
    Privacy,
    Devices,
    DeviceDetails(DeviceId),
}

impl Phoenixgram {
    pub(crate) fn render_main_menu(&self, on_rail: bool, cx: &Context<Self>) -> impl IntoElement {
        let icon_color = if on_rail {
            crate::theme::sidebar_rail_icon(false)
        } else {
            crate::theme::menu_icon_fg()
        };
        Button::new("main-menu")
            .small()
            .ghost()
            .p_0()
            .when(on_rail, |btn| btn.w_full().h(px(54.)).rounded_none())
            .when(!on_rail, |btn| btn.size(px(40.)).rounded_full())
            .child(icons::render(TgIcon::Menu, icon_color))
            .tooltip("Main menu")
            .accessibility_label("Main menu")
            .on_click(cx.listener(|app, _, window, cx| {
                app.overlay_seq = app.overlay_seq.wrapping_add(1);
                app.main_menu_state = OverlayVisibility::Opening(app.overlay_seq);
                app.main_menu_focus.focus(window, cx);
                cx.notify();
            }))
    }

    fn restore_focus_after_main_menu(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_state.is_visible() {
            self.settings_focus.focus(window, cx);
        } else if self.chats.selected().is_some() && !self.pinned_list_open {
            self.focus_composer(window, cx);
        } else {
            self.search_input.focus_handle(cx).focus(window, cx);
        }
    }

    pub(crate) fn close_main_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.main_menu_state.is_open() {
            return;
        }
        if cx.reduce_motion() {
            self.main_menu_state = OverlayVisibility::Hidden;
            self.restore_focus_after_main_menu(window, cx);
            cx.notify();
            return;
        }
        self.overlay_seq = self.overlay_seq.wrapping_add(1);
        let seq = self.overlay_seq;
        self.main_menu_state = OverlayVisibility::Closing(seq);
        cx.spawn_in(window, async move |entity, cx| {
            cx.background_executor()
                .timer(crate::theme::anim_duration(crate::theme::ANIM_CLOSE_MS))
                .await;
            let _ = entity.update_in(cx, |app, window, cx| {
                if app.main_menu_state != OverlayVisibility::Closing(seq) {
                    return;
                }
                app.main_menu_state = OverlayVisibility::Hidden;
                app.restore_focus_after_main_menu(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn render_main_menu_drawer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let profile = self.profile.data.as_ref();
        let saved_count = self.saved_messages.and_then(|id| self.chats.row(id));
        let account_title = profile
            .map(crate::session::SelfProfile::full_name)
            .filter(|name| !name.is_empty())
            .or_else(|| {
                saved_count
                    .filter(|row| !row.is_self)
                    .map(|row| row.title.clone())
            })
            .unwrap_or_else(|| "Phoenixgram".to_owned());
        let account_subtitle = profile
            .map(crate::session::SelfProfile::formatted_phone)
            .filter(|phone| !phone.is_empty())
            .or_else(|| profile.and_then(crate::session::SelfProfile::display_username))
            .unwrap_or_else(|| "Signed in".to_owned());
        let profile_peer_id = profile.map_or(0, |p| p.id);

        let reduce_motion = cx.reduce_motion();
        let drawer_closing = self.main_menu_state.is_closing();
        let drawer_gen = self.main_menu_state.generation();
        let drawer_anim_ms = if drawer_closing {
            crate::theme::ANIM_CLOSE_MS
        } else {
            crate::theme::ANIM_BOX_MS
        };

        let night_mode = crate::theme::is_night_mode();
        let entity = cx.entity().clone();
        let drawer_card = div()
            .id("main-menu-drawer")
            .occlude()
            .relative()
            .w(px(MAIN_MENU_WIDTH))
            .h_full()
            .bg(crate::theme::window_bg())
            .flex()
            .flex_col()
            .shadow(vec![BoxShadow {
                color: rgba(0x00_00_00_3c).into(),
                offset: point(px(2.), px(0.)),
                blur_radius: px(12.),
                spread_radius: px(0.),
                inset: false,
            }])
            // Telegram Desktop v7.5.1 MainMenu cover: mainMenuBg, 48px userpic, bold name, subtext.
            .child(
                div()
                    .w_full()
                    .h(px(MAIN_MENU_COVER_HEIGHT))
                    .flex_shrink_0()
                    .bg(crate::theme::window_bg())
                    .border_b_1()
                    .border_color(crate::theme::border_color())
                    .pl(px(24.))
                    .pr(px(20.))
                    .pt(px(20.))
                    .pb(px(14.))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(
                        div()
                            .id("drawer-profile-avatar")
                            .w(px(48.))
                            .h(px(48.))
                            .cursor_pointer()
                            .child(self.render_peer_avatar_cached(
                                profile_peer_id,
                                &account_title,
                                false,
                                48.,
                                cx.weak_entity(),
                            ))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.close_main_menu(window, cx);
                                app.show_settings(SettingsPage::MyProfile, window, cx);
                            })),
                    )
                    .child(
                        div()
                            .id("drawer-profile-summary")
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(crate::theme::window_bold_foreground())
                                    .child(account_title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.5))
                                    .text_color(crate::theme::window_subtext())
                                    .child(account_subtitle),
                            )
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.close_main_menu(window, cx);
                                app.show_settings(SettingsPage::MyProfile, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .py(px(6.))
                    .flex()
                    .flex_col()
                    .child(Self::drawer_item(
                        "menu-my-profile",
                        TgIcon::MenuProfile,
                        "My Profile",
                        cx.listener(|app, _, window, cx| {
                            app.close_main_menu(window, cx);
                            app.show_settings(SettingsPage::MyProfile, window, cx);
                        }),
                    ))
                    .child(
                        div()
                            .my(px(6.))
                            .h(px(1.))
                            .w_full()
                            .bg(crate::theme::border_color()),
                    )
                    .child(Self::drawer_item(
                        "menu-new-group",
                        TgIcon::MenuGroups,
                        "New Group",
                        cx.listener(|app, _, window, cx| {
                            app.close_main_menu(window, cx);
                            app.show_settings(SettingsPage::NewGroup, window, cx);
                        }),
                    ))
                    .child(Self::drawer_item(
                        "menu-new-channel",
                        TgIcon::MenuChannel,
                        "New Channel",
                        cx.listener(|app, _, window, cx| {
                            app.close_main_menu(window, cx);
                            app.show_settings(SettingsPage::NewChannel, window, cx);
                        }),
                    ))
                    .child(Self::drawer_item(
                        "menu-contacts",
                        TgIcon::MenuContacts,
                        "Contacts",
                        cx.listener(|app, _, window, cx| {
                            app.close_main_menu(window, cx);
                            app.show_settings(SettingsPage::Contacts, window, cx);
                        }),
                    ))
                    .child(Self::drawer_item(
                        "menu-saved-messages",
                        TgIcon::MenuSavedMessages,
                        "Saved Messages",
                        cx.listener(|app, _, window, cx| {
                            app.close_main_menu(window, cx);
                            app.open_saved_messages(window, cx);
                        }),
                    ))
                    .when(self.archive_in_main_menu, |menu| {
                        // Shown only after "Move to main menu"; right click returns it.
                        let to_list = cx.weak_entity();
                        menu.child(
                            div()
                                .id("menu-archived-chats-wrapper")
                                .child(Self::drawer_item(
                                    "menu-archived-chats",
                                    TgIcon::MenuArchive,
                                    "Archived chats",
                                    cx.listener(|app, _, window, cx| {
                                        app.close_main_menu(window, cx);
                                        app.close_settings(window, cx);
                                        app.search_input.update(cx, |input, cx| {
                                            input.set_value("", window, cx)
                                        });
                                        app.select_list(ChatList::Archive, cx);
                                    }),
                                ))
                                .context_menu(move |menu, _, _| {
                                    let to_list = to_list.clone();
                                    menu.item(PopupMenuItem::new("Move to chat list").on_click(
                                        move |_, window, cx| {
                                            let _ = to_list.update(cx, |app, cx| {
                                                app.toggle_archive_in_main_menu(window, cx)
                                            });
                                        },
                                    ))
                                }),
                        )
                    })
                    .child(Self::drawer_item(
                        "menu-settings",
                        TgIcon::MenuSettings,
                        "Settings",
                        cx.listener(|app, _, window, cx| {
                            app.close_main_menu(window, cx);
                            app.show_settings(SettingsPage::Main, window, cx);
                        }),
                    ))
                    .child(
                        div()
                            .id("menu-night-mode")
                            .w_full()
                            .h(px(44.))
                            .pl(px(21.))
                            .pr(px(20.))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .hover(|style| style.bg(crate::theme::window_hover()))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let next = if crate::theme::is_night_mode() {
                                    crate::theme::AppTheme::Day
                                } else {
                                    crate::theme::AppTheme::Night
                                };
                                app.set_theme(next, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(18.))
                                    .child(icons::render(
                                        TgIcon::MenuNightMode,
                                        crate::theme::menu_icon_color(),
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(crate::theme::window_bold_foreground())
                                            .child("Night Mode"),
                                    ),
                            )
                            .child(
                                Switch::new("drawer-night-mode-switch")
                                    .checked(night_mode)
                                    .on_change(move |checked, _, cx| {
                                        let next = if *checked {
                                            crate::theme::AppTheme::Night
                                        } else {
                                            crate::theme::AppTheme::Day
                                        };
                                        entity.update(cx, |app, cx| app.set_theme(next, cx));
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .pl(px(25.))
                    .pr(px(20.))
                    .py(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(crate::theme::window_subtext())
                            .child("Phoenixgram"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(crate::theme::window_subtext())
                            .child("Version 0.1.0 · Desktop 7.5.1"),
                    ),
            );

        let drawer_el = if reduce_motion {
            drawer_card.into_any_element()
        } else {
            drawer_card
                .with_animation(
                    ("main-menu-slide", drawer_gen),
                    Animation::new(crate::theme::anim_duration(drawer_anim_ms))
                        .with_easing(crate::theme::ease_out_circ),
                    move |el, p| {
                        let shift = if drawer_closing {
                            -MAIN_MENU_WIDTH * p
                        } else {
                            -MAIN_MENU_WIDTH * (1.0 - p)
                        };
                        el.relative().left(px(shift))
                    },
                )
                .into_any_element()
        };

        let backdrop = div()
            .id("main-menu-backdrop")
            .occlude()
            .track_focus(&self.main_menu_focus)
            .key_context("PhoenixgramMainMenu")
            .on_action(cx.listener(|app, _: &CloseMainMenu, window, cx| {
                app.close_main_menu(window, cx);
            }))
            .absolute()
            .inset_0()
            .flex()
            .child(
                div()
                    .id("main-menu-scrim")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x00_00_00_7f))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, window, cx| {
                            app.close_main_menu(window, cx);
                        }),
                    ),
            )
            .child(drawer_el);

        if reduce_motion {
            backdrop.into_any_element()
        } else {
            backdrop
                .with_animation(
                    ("main-menu-fade", drawer_gen),
                    Animation::new(crate::theme::anim_duration(drawer_anim_ms))
                        .with_easing(crate::theme::ease_out_cubic),
                    move |el, p| el.opacity(if drawer_closing { 1.0 - p } else { p }),
                )
                .into_any_element()
        }
    }

    fn drawer_item(
        id: &'static str,
        icon: TgIcon,
        label: &'static str,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .w_full()
            .h(px(44.))
            .pl(px(21.))
            .pr(px(20.))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(18.))
            .hover(|style| style.bg(crate::theme::window_hover()))
            .child(icons::render(icon, crate::theme::menu_icon_color()))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::theme::window_bold_foreground())
                    .child(label),
            )
            .on_click(on_click)
    }

    pub(crate) fn show_settings(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(page, true, window, cx);
    }

    fn open_settings(
        &mut self,
        page: SettingsPage,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.authorization != Authorization::Ready {
            return;
        }
        self.navigation_generation = self.navigation_generation.wrapping_add(1);
        self.profile.avatar_lightbox = None;
        let was_open = self.settings_state.is_open();
        let previous = self.settings_page;
        if !was_open {
            self.overlay_seq = self.overlay_seq.wrapping_add(1);
            self.settings_state = OverlayVisibility::Opening(self.overlay_seq);
        }
        if was_open && previous != Some(page) {
            self.settings_nav_seq = self.settings_nav_seq.wrapping_add(1);
            self.settings_nav_forward = forward;
        }
        self.settings_page = Some(page);
        match page {
            SettingsPage::MyProfile => self.enter_my_profile(window, cx),
            SettingsPage::Contacts => self.enter_contacts(window, cx),
            SettingsPage::NewGroup => self.enter_create_chat(true, window, cx),
            SettingsPage::NewChannel => self.enter_create_chat(false, window, cx),
            SettingsPage::Notifications => self.prepare_notification_categories(),
            SettingsPage::NotificationCategory(category) => {
                self.enter_notification_category(category)
            }
            SettingsPage::Folders => self.prepare_folder_settings(window),
            SettingsPage::Devices | SettingsPage::DeviceDetails(_) => self.enter_devices(cx),
            SettingsPage::Main
            | SettingsPage::ChatSettings
            | SettingsPage::DataAndStorage
            | SettingsPage::PowerUsage
            | SettingsPage::Privacy => {}
        }
        if !matches!(page, SettingsPage::Devices | SettingsPage::DeviceDetails(_)) {
            self.device_settings.poll = None;
        }
        self.settings_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn open_saved_messages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready || self.send_pending {
            return;
        }
        if let Some(chat) = self.saved_messages {
            self.select_chat(chat, window, cx);
        } else {
            self.close_settings(window, cx);
            self.navigation_generation = self.navigation_generation.wrapping_add(1);
            self.send(Request::OpenSavedMessages(self.navigation_generation));
        }
    }

    fn restore_focus_after_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.message_search.is_open() {
            self.message_search_input.focus_handle(cx).focus(window, cx);
        } else if self.chats.selected().is_some() && !self.pinned_list_open {
            self.focus_composer(window, cx);
        } else {
            self.search_input.focus_handle(cx).focus(window, cx);
        }
    }

    pub(crate) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_state.is_open() {
            return;
        }
        self.profile.avatar_lightbox = None;
        self.device_settings.poll = None;
        if cx.reduce_motion() {
            self.settings_state = OverlayVisibility::Hidden;
            self.settings_page = None;
            self.restore_focus_after_settings(window, cx);
            cx.notify();
            return;
        }
        self.overlay_seq = self.overlay_seq.wrapping_add(1);
        let seq = self.overlay_seq;
        self.settings_state = OverlayVisibility::Closing(seq);
        cx.spawn_in(window, async move |entity, cx| {
            cx.background_executor()
                .timer(crate::theme::anim_duration(crate::theme::ANIM_CLOSE_MS))
                .await;
            let _ = entity.update_in(cx, |app, window, cx| {
                if app.settings_state != OverlayVisibility::Closing(seq) {
                    return;
                }
                app.settings_state = OverlayVisibility::Hidden;
                app.settings_page = None;
                app.restore_focus_after_settings(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn back_in_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profile.avatar_lightbox.is_some() {
            self.close_profile_avatar_viewer(window, cx);
            return;
        }
        let parent = match self.settings_page {
            Some(SettingsPage::MyProfile) => SettingsPage::Main,
            Some(SettingsPage::NotificationCategory(_)) => {
                if self.leave_notification_picker() {
                    self.settings_focus.focus(window, cx);
                    cx.notify();
                    return;
                }
                SettingsPage::Notifications
            }
            Some(SettingsPage::Folders) => {
                if self.back_in_folder_settings(window, cx) {
                    cx.notify();
                    return;
                }
                SettingsPage::Main
            }
            Some(SettingsPage::Devices) => SettingsPage::Privacy,
            Some(SettingsPage::DeviceDetails(_)) => SettingsPage::Devices,
            Some(
                SettingsPage::Notifications
                | SettingsPage::Privacy
                | SettingsPage::ChatSettings
                | SettingsPage::DataAndStorage
                | SettingsPage::PowerUsage,
            ) => SettingsPage::Main,
            Some(
                SettingsPage::Main
                | SettingsPage::Contacts
                | SettingsPage::NewGroup
                | SettingsPage::NewChannel,
            )
            | None => {
                self.close_settings(window, cx);
                return;
            }
        };
        self.open_settings(parent, false, window, cx);
    }

    fn settings_menu_row(
        id: &'static str,
        icon: TgIcon,
        label: &'static str,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .w_full()
            .h(px(46.))
            .pl(px(20.))
            .pr(px(22.))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(16.))
            .hover(|style| style.bg(crate::theme::window_hover()))
            .child(icons::render(icon, crate::theme::menu_icon_color()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.))
                    .text_color(crate::theme::window_bold_foreground())
                    .child(label),
            )
            .on_click(on_click)
    }

    pub(crate) fn render_settings_workspace(
        &self,
        page: SettingsPage,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let owner = cx.weak_entity();
        let is_root = matches!(
            page,
            SettingsPage::Main
                | SettingsPage::Contacts
                | SettingsPage::NewGroup
                | SettingsPage::NewChannel
        );
        let reduce_motion = cx.reduce_motion();
        let (id, title, body) = match page {
            SettingsPage::Main => (
                "settings-index",
                "Settings",
                div()
                    .flex()
                    .flex_col()
                    .child(self.render_settings_profile_header(cx))
                    .child(Self::settings_menu_row(
                        "settings-row-notifications",
                        TgIcon::MenuNotifications,
                        "Notifications and Sounds",
                        cx.listener(|app, _, window, cx| {
                            app.show_settings(SettingsPage::Notifications, window, cx);
                        }),
                    ))
                    .child(Self::settings_menu_row(
                        "settings-row-privacy",
                        TgIcon::MenuLock,
                        "Privacy and Security",
                        cx.listener(|app, _, window, cx| {
                            app.show_settings(SettingsPage::Privacy, window, cx);
                        }),
                    ))
                    .child(Self::settings_menu_row(
                        "settings-row-chat-settings",
                        TgIcon::MenuChatBubble,
                        "Chat Settings",
                        cx.listener(|app, _, window, cx| {
                            app.show_settings(SettingsPage::ChatSettings, window, cx);
                        }),
                    ))
                    .child(Self::settings_menu_row(
                        "settings-row-data-storage",
                        TgIcon::MenuStorage,
                        "Data and Storage",
                        cx.listener(|app, _, window, cx| {
                            app.show_settings(SettingsPage::DataAndStorage, window, cx);
                        }),
                    ))
                    .child(Self::settings_menu_row(
                        "settings-row-folders",
                        TgIcon::MenuFolders,
                        "Folders",
                        cx.listener(|app, _, window, cx| {
                            app.show_settings(SettingsPage::Folders, window, cx);
                        }),
                    ))
                    .child(Self::settings_menu_row(
                        "settings-row-power",
                        TgIcon::MenuPowerUsage,
                        "Battery and Animations",
                        cx.listener(|app, _, window, cx| {
                            app.show_settings(SettingsPage::PowerUsage, window, cx);
                        }),
                    ))
                    .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
                    .child(
                        div()
                            .id("settings-row-logout")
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
                                TgIcon::MenuLogout,
                                crate::theme::attention_button_fg(),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(crate::theme::attention_button_fg())
                                    .child(if self.logout_pending {
                                        "Logging out…"
                                    } else {
                                        "Log Out"
                                    }),
                            )
                            .on_click(cx.listener(|_, _, window, cx| {
                                let entity = cx.weak_entity();
                                window.open_alert_dialog(cx, move |alert, _, _| {
                                    let entity = entity.clone();
                                    alert
                                        .confirm()
                                        .centered()
                                        .width(px(320.))
                                        .title("Log out of Phoenixgram?")
                                        .description(
                                            "Your active MTProto session will be terminated on this device.",
                                        )
                                        .ok_text("Log Out")
                                        .ok_variant(ButtonVariant::Danger)
                                        .cancel_text("Cancel")
                                        .on_ok(move |_, _, cx| {
                                            let _ = entity.update(cx, |app, cx| {
                                                app.request_logout(cx);
                                            });
                                            true
                                        })
                                });
                            })),
                    )
                    .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
                    .into_any_element(),
            ),
            SettingsPage::MyProfile => (
                "settings-my-profile",
                "My Profile",
                self.render_my_profile_page(cx).into_any_element(),
            ),
            SettingsPage::Contacts => (
                "settings-contacts",
                "Contacts",
                self.render_contacts_page(cx).into_any_element(),
            ),
            SettingsPage::NewGroup => (
                "settings-new-group",
                "New Group",
                self.render_new_group_page(cx).into_any_element(),
            ),
            SettingsPage::NewChannel => (
                "settings-new-channel",
                "New Channel",
                self.render_new_channel_page(cx).into_any_element(),
            ),
            SettingsPage::ChatSettings => (
                "settings-chat",
                "Chat Settings",
                self.render_chat_settings_page(cx).into_any_element(),
            ),
            SettingsPage::DataAndStorage => (
                "settings-data-storage",
                "Data and Storage",
                self.render_data_storage_page(cx).into_any_element(),
            ),
            SettingsPage::PowerUsage => (
                "settings-power",
                "Power Usage",
                self.render_power_usage_page(cx).into_any_element(),
            ),
            SettingsPage::Privacy => (
                "settings-privacy",
                "Privacy and Security",
                div()
                    .flex()
                    .flex_col()
                    .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
                    .child(Self::settings_menu_row(
                        "active-sessions",
                        TgIcon::MenuDevices,
                        "Active sessions",
                        cx.listener(|app, _, window, cx| {
                            app.show_settings(SettingsPage::Devices, window, cx);
                        }),
                    ))
                    .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
                    .into_any_element(),
            ),
            SettingsPage::Devices => (
                "settings-devices",
                "Active sessions",
                div()
                    .p_4()
                    .child(self.render_devices(cx))
                    .into_any_element(),
            ),
            SettingsPage::DeviceDetails(id) => (
                "settings-device-details",
                "Session Info",
                div()
                    .p_4()
                    .child(self.render_device_details(id, cx))
                    .into_any_element(),
            ),
            SettingsPage::Notifications => (
                "settings-notifications",
                "Notifications and Sounds",
                div()
                    .p_4()
                    .child(self.render_notification_categories(&owner, cx))
                    .into_any_element(),
            ),
            SettingsPage::NotificationCategory(category) => (
                category.label(),
                category.label(),
                div()
                    .p_4()
                    .child(self.render_notification_settings(category, &owner, cx))
                    .into_any_element(),
            ),
            SettingsPage::Folders => {
                let (id, title, content) = self.render_folder_settings(&owner, cx);
                (id, title, div().p_4().child(content).into_any_element())
            }
        };

        let settings_closing = self.settings_state.is_closing();
        let settings_gen = self.settings_state.generation();
        let settings_anim_ms = if settings_closing {
            crate::theme::ANIM_CLOSE_MS
        } else {
            crate::theme::ANIM_BOX_MS
        };
        let nav_seq = self.settings_nav_seq;
        let nav_dir = if self.settings_nav_forward { 1.0 } else { -1.0 };

        let page_content = if nav_seq > 0 && !reduce_motion {
            div()
                .child(body)
                .with_animation(
                    ("settings-page-slide", nav_seq),
                    Animation::new(crate::theme::anim_duration(crate::theme::ANIM_SLIDE_MS))
                        .with_easing(crate::theme::ease_out_circ),
                    move |el, p| {
                        el.relative()
                            .opacity(0.3 + 0.7 * p)
                            .left(px(nav_dir * 48.0 * (1.0 - p)))
                    },
                )
                .into_any_element()
        } else {
            div().child(body).into_any_element()
        };

        let card = div()
            .id("settings-workspace")
            .occlude()
            .relative()
            .w(px(SETTINGS_LAYER_WIDTH))
            .max_w_full()
            .max_h_full()
            .rounded(px(8.))
            .overflow_hidden()
            .bg(crate::theme::window_bg())
            .shadow(vec![BoxShadow {
                color: rgba(0x00_00_00_3c).into(),
                offset: point(px(0.), px(6.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(SETTINGS_TOP_BAR_HEIGHT))
                    .bg(crate::theme::window_bg())
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .px(px(10.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .flex_1()
                            .when(!is_root, |left| {
                                left.child(
                                    Button::new("settings-back")
                                        .small()
                                        .ghost()
                                        .p_0()
                                        .size(px(40.))
                                        .rounded_full()
                                        .child(icons::render(
                                            TgIcon::Back,
                                            crate::theme::menu_icon_fg(),
                                        ))
                                        .tooltip("Back (Esc)")
                                        .accessibility_label("Back")
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.back_in_settings(window, cx);
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .when(is_root, |t| t.pl(px(14.)))
                                    .truncate()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(crate::theme::box_title_fg())
                                    .child(title),
                            ),
                    )
                    .child(
                        Button::new("settings-close")
                            .small()
                            .ghost()
                            .p_0()
                            .size(px(40.))
                            .rounded_full()
                            .child(icons::render(TgIcon::Close, crate::theme::menu_icon_fg()))
                            .tooltip("Close")
                            .accessibility_label("Close")
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.close_settings(window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id(id)
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .overflow_y_scroll()
                    .child(page_content),
            );

        let card_el = if reduce_motion {
            card.into_any_element()
        } else {
            card.with_animation(
                ("settings-card-anim", settings_gen),
                Animation::new(crate::theme::anim_duration(settings_anim_ms))
                    .with_easing(crate::theme::ease_out_circ),
                move |el, p| {
                    let shift = if settings_closing {
                        12.0 * p
                    } else {
                        16.0 * (1.0 - p)
                    };
                    el.relative().top(px(shift))
                },
            )
            .into_any_element()
        };

        let backdrop = div()
            .id("settings-layer-backdrop")
            .occlude()
            .track_focus(&self.settings_focus)
            .key_context("PhoenixgramSettings")
            .on_action(cx.listener(|app, _: &BackFromSettings, window, cx| {
                app.back_in_settings(window, cx);
            }))
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(
                div()
                    .id("settings-layer-scrim")
                    .occlude()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x00_00_00_7f))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, window, cx| {
                            app.close_settings(window, cx);
                        }),
                    ),
            )
            .child(card_el);

        if reduce_motion {
            backdrop.into_any_element()
        } else {
            backdrop
                .with_animation(
                    ("settings-backdrop-fade", settings_gen),
                    Animation::new(crate::theme::anim_duration(settings_anim_ms))
                        .with_easing(crate::theme::ease_out_cubic),
                    move |el, p| el.opacity(if settings_closing { 1.0 - p } else { p }),
                )
                .into_any_element()
        }
    }

    fn render_chat_settings_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_theme = crate::theme::current_theme();
        let theme_cards = [
            (
                "theme-card-day",
                crate::theme::AppTheme::Day,
                "Day Classic",
                rgb(0x88_b884),
                rgb(0xff_ffff),
                rgb(0xef_fdde),
            ),
            (
                "theme-card-night",
                crate::theme::AppTheme::Night,
                "Night",
                rgb(0x0e_1621),
                rgb(0x18_2533),
                rgb(0x2b_5278),
            ),
        ];

        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(148.))
                    .overflow_hidden()
                    .px(px(16.))
                    .py(px(14.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(8.))
                    .child(
                        img(crate::theme::wallpaper_asset_path())
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .absolute()
                            .inset_0(),
                    )
                    .child(
                        div()
                            .max_w(px(260.))
                            .rounded(px(14.))
                            .rounded_bl(px(5.))
                            .bg(crate::theme::incoming_message_background())
                            .px(px(11.))
                            .py(px(7.))
                            .text_size(px(13.))
                            .text_color(crate::theme::window_fg())
                            .child("How does the new theme look?"),
                    )
                    .child(
                        div().w_full().flex().justify_end().child(
                            div()
                                .max_w(px(260.))
                                .rounded(px(14.))
                                .rounded_br(px(5.))
                                .bg(crate::theme::outgoing_message_background())
                                .px(px(11.))
                                .py(px(7.))
                                .text_size(px(13.))
                                .text_color(crate::theme::window_fg())
                                .child("Crisp and fast in Rust!"),
                        ),
                    ),
            )
            .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
            .child(
                div()
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(10.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::theme::window_active_text())
                    .child("Color theme"),
            )
            .child(div().px(px(20.)).pb(px(18.)).flex().gap(px(12.)).children(
                theme_cards.into_iter().map(
                    |(id, mode, label, bg_swatch, in_bubble, out_bubble)| {
                        let selected = active_theme == mode;
                        div()
                            .id(id)
                            .flex_1()
                            .cursor_pointer()
                            .rounded(px(10.))
                            .border_2()
                            .border_color(if selected {
                                crate::theme::window_active()
                            } else {
                                crate::theme::border_color()
                            })
                            .p(px(8.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .hover(|style| style.bg(crate::theme::window_hover()))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.set_theme(mode, cx);
                            }))
                            .child(
                                div()
                                    .w_full()
                                    .h(px(64.))
                                    .rounded(px(6.))
                                    .bg(bg_swatch)
                                    .p(px(8.))
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .gap(px(6.))
                                    .child(
                                        div().w(px(62.)).h(px(14.)).rounded(px(6.)).bg(in_bubble),
                                    )
                                    .child(div().w_full().flex().justify_end().child(
                                        div().w(px(68.)).h(px(14.)).rounded(px(6.)).bg(out_bubble),
                                    )),
                            )
                            .child(
                                div()
                                    .text_center()
                                    .text_size(px(13.))
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if selected {
                                        crate::theme::window_active_text()
                                    } else {
                                        crate::theme::window_bold_foreground()
                                    })
                                    .child(label),
                            )
                    },
                ),
            ))
            .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
    }

    /// `PowerSavingBox`: "Power saving options" switches, on when the feature is
    /// allowed (`PowerSaving::Flags` holds the disabled ones).
    fn render_power_usage_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let switch_row =
            |id: &'static str,
             label: &'static str,
             checked: bool,
             apply: fn(&mut Phoenixgram, bool, &mut Context<Phoenixgram>)| {
                let owner = cx.weak_entity();
                div()
                    .w_full()
                    .h(px(46.))
                    .pl(px(20.))
                    .pr(px(22.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(crate::theme::window_bold_foreground())
                            .child(label),
                    )
                    .child(
                        Switch::new(id)
                            .checked(checked)
                            .on_change(move |checked, _, cx| {
                                let checked = *checked;
                                let _ = owner.update(cx, |app, cx| {
                                    apply(app, checked, cx);
                                    app.persist_ui_preferences();
                                    cx.notify();
                                });
                            }),
                    )
            };
        let section = |title: &'static str| {
            div()
                .px(px(20.))
                .pt(px(14.))
                .pb(px(6.))
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(crate::theme::window_active_text())
                .child(title)
        };
        div()
            .flex()
            .flex_col()
            .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
            .child(section("Power saving options"))
            .child(switch_row(
                "power-stickers-chat",
                "Animated Stickers: Autoplay in chat",
                self.autoplay_stickers,
                |app, checked, _| app.autoplay_stickers = checked,
            ))
            .child(switch_row(
                "power-gifs-chat",
                "Autoplay GIFs",
                self.autoplay_gifs,
                |app, checked, _| app.autoplay_gifs = checked,
            ))
            .child(section("Animated Emoji"))
            .child(switch_row(
                "power-emoji-chat",
                "Autoplay in messages",
                self.autoplay_emoji_chat,
                |app, checked, _| app.autoplay_emoji_chat = checked,
            ))
            .child(switch_row(
                "power-emoji-status",
                "Autoplay in premium status",
                self.autoplay_emoji_status,
                |app, checked, _| app.autoplay_emoji_status = checked,
            ))
            .child(switch_row(
                "power-interface-animations",
                "Interface animations",
                self.interface_animations,
                |app, checked, cx| {
                    app.interface_animations = checked;
                    crate::theme::apply_interface_animations(checked, cx);
                },
            ))
            .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
    }

    fn render_data_storage_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (file_count, total_bytes) = crate::avatars::disk_cache_stats();
        let size_label = if total_bytes >= 1024 * 1024 {
            format!("{:.1} MB", total_bytes as f64 / (1024.0 * 1024.0))
        } else if total_bytes >= 1024 {
            format!("{:.1} KB", total_bytes as f64 / 1024.0)
        } else {
            format!("{total_bytes} B")
        };
        let detail = if file_count == 1 {
            format!("1 cached avatar · {size_label}")
        } else {
            format!("{file_count} cached avatars · {size_label}")
        };
        let owner = cx.weak_entity();

        div()
            .flex()
            .flex_col()
            .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
            .child(
                div()
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(6.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::theme::window_active_text())
                    .child("Local Storage"),
            )
            .child(
                div()
                    .px(px(20.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .text_color(crate::theme::window_bold_foreground())
                                    .child("Avatar cache"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(crate::theme::window_subtext())
                                    .child(detail),
                            ),
                    )
                    .child(
                        Button::new("clear-local-cache")
                            .small()
                            .ghost()
                            .text_color(crate::theme::attention_button_fg())
                            .label("Clear")
                            .on_click(move |_, window, cx| {
                                let entity = owner.clone();
                                window.open_alert_dialog(cx, move |alert, _, _| {
                                    let entity = entity.clone();
                                    alert
                                        .confirm()
                                        .centered()
                                        .width(px(320.))
                                        .title("Clear local avatar cache?")
                                        .description(
                                            "Cached profile photos will be removed from disk and re-fetched when needed.",
                                        )
                                        .ok_text("Clear Cache")
                                        .ok_variant(ButtonVariant::Danger)
                                        .cancel_text("Cancel")
                                        .on_ok(move |_, window, cx| {
                                            let _ = entity.update(cx, |app, cx| {
                                                app.clear_local_avatar_cache(cx);
                                            });
                                            window.push_notification(
                                                Notification::info("Local cache cleared."),
                                                cx,
                                            );
                                            true
                                        })
                                });
                            }),
                    ),
            )
            .child(
                div()
                    .px(px(20.))
                    .pb(px(14.))
                    .text_size(px(12.))
                    .text_color(crate::theme::window_subtext())
                    .child(
                        "Stored separately per account profile and capped at 500 files. Avatars update automatically whenever a peer changes their photo.",
                    ),
            )
            .child(div().h(px(8.)).w_full().bg(crate::theme::box_divider_bg()))
    }

    fn render_contacts_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self
            .contacts_search_input
            .read(cx)
            .value()
            .trim()
            .to_lowercase();
        let now_unix = crate::unix_time();
        let mut filtered: Vec<_> = self
            .contacts
            .iter()
            .filter(|c| {
                query.is_empty()
                    || c.name.to_lowercase().contains(&query)
                    || c.username
                        .as_deref()
                        .is_some_and(|u| u.to_lowercase().contains(&query))
            })
            .cloned()
            .collect();
        filtered.sort_by_key(|c| match c.status {
            crate::session::PeerStatus::Online(exp) if i64::from(exp) > now_unix => (0u8, 0i64),
            crate::session::PeerStatus::Offline(was) => (1u8, -i64::from(was)),
            crate::session::PeerStatus::Recently => (2u8, 0),
            crate::session::PeerStatus::LastWeek => (3u8, 0),
            crate::session::PeerStatus::LastMonth => (4u8, 0),
            _ => (5u8, 0),
        });

        div()
            .flex()
            .flex_col()
            .child(
                div().px(px(16.)).pb(px(10.)).child(
                    div()
                        .h(px(35.))
                        .rounded(px(18.))
                        .bg(crate::theme::filter_input_inactive_bg())
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .child(
                            Input::new(&self.contacts_search_input)
                                .appearance(false)
                                .bordered(false)
                                .focus_bordered(false)
                                .cleanable(true),
                        ),
                ),
            )
            .when(self.contacts_loading && self.contacts.is_empty(), |col| {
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
                                .child("Loading contacts…"),
                        ),
                )
            })
            .when_some(self.contacts_error.clone(), |col, err| {
                col.child(
                    div()
                        .px(px(20.))
                        .py(px(12.))
                        .text_size(px(13.))
                        .text_color(crate::theme::attention_button_fg())
                        .child(err),
                )
            })
            .when(
                !self.contacts_loading && filtered.is_empty() && self.contacts_error.is_none(),
                |col| {
                    col.child(
                        div()
                            .py_6()
                            .text_center()
                            .text_size(px(13.))
                            .text_color(crate::theme::window_subtext())
                            .child("No contacts found"),
                    )
                },
            )
            .children(filtered.into_iter().map(|contact| {
                let contact_id = contact.id;
                let status_label = match contact.status {
                    crate::session::PeerStatus::Online(exp) if i64::from(exp) > now_unix => {
                        ("online".to_owned(), true)
                    }
                    crate::session::PeerStatus::Online(exp) => {
                        (crate::theme::format_last_seen(exp, now_unix), false)
                    }
                    crate::session::PeerStatus::Offline(was) => {
                        (crate::theme::format_last_seen(was, now_unix), false)
                    }
                    crate::session::PeerStatus::Recently => {
                        ("last seen recently".to_owned(), false)
                    }
                    crate::session::PeerStatus::LastWeek => {
                        ("last seen within a week".to_owned(), false)
                    }
                    crate::session::PeerStatus::LastMonth => {
                        ("last seen within a month".to_owned(), false)
                    }
                    crate::session::PeerStatus::Unknown => {
                        (contact.username.unwrap_or_default(), false)
                    }
                };
                div()
                    .id(("contact-row", contact_id as u64))
                    .w_full()
                    .px(px(18.))
                    .py(px(8.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .hover(|s| s.bg(crate::theme::window_hover()))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.close_settings(window, cx);
                        app.select_chat(contact_id, window, cx);
                    }))
                    .child(self.render_peer_avatar_cached(
                        contact_id,
                        &contact.name,
                        false,
                        42.,
                        cx.weak_entity(),
                    ))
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
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(crate::theme::window_bold_foreground())
                                    .child(crate::emoji::text_element(contact.name, 14.)),
                            )
                            .when(!status_label.0.is_empty(), |stack| {
                                stack.child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(if status_label.1 {
                                            crate::theme::window_active_text()
                                        } else {
                                            crate::theme::window_subtext()
                                        })
                                        .child(status_label.0),
                                )
                            }),
                    )
            }))
    }

    fn render_new_group_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_count = self.create_members.len();
        div()
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .pb(px(4.))
                    .border_b_1()
                    .border_color(crate::theme::window_active())
                    .child(
                        Input::new(&self.create_title_input)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false),
                    ),
            )
            .when_some(self.create_error.clone(), |col, err| {
                col.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(crate::theme::attention_button_fg())
                        .child(err),
                )
            })
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::theme::window_active_text())
                    .child(if selected_count == 0 {
                        "Add members (optional)".to_owned()
                    } else {
                        format!("{selected_count} selected")
                    }),
            )
            .child(
                div()
                    .id("new-group-members-list")
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(self.contacts.iter().take(60).map(|contact| {
                        let cid = contact.id;
                        let checked = self.create_members.contains(&cid);
                        div()
                            .id(("new-group-member", cid as u64))
                            .w_full()
                            .px(px(6.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .hover(|s| s.bg(crate::theme::window_hover()))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if !app.create_members.insert(cid) {
                                    app.create_members.remove(&cid);
                                }
                                cx.notify();
                            }))
                            .child(
                                Checkbox::new(("new-group-check", cid as u64))
                                    .checked(checked)
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        if !app.create_members.insert(cid) {
                                            app.create_members.remove(&cid);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(self.render_peer_avatar_cached(
                                cid,
                                &contact.name,
                                false,
                                34.,
                                cx.weak_entity(),
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .text_color(crate::theme::window_bold_foreground())
                                    .child(crate::emoji::text_element(contact.name.clone(), 13.5)),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-new-group")
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.close_settings(window, cx);
                            })),
                    )
                    .child(
                        Button::new("submit-new-group")
                            .primary()
                            .disabled(self.create_pending)
                            .label(if self.create_pending {
                                "Creating…"
                            } else {
                                "Create"
                            })
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.submit_create_group(cx);
                            })),
                    ),
            )
    }

    fn render_new_channel_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .pb(px(4.))
                    .border_b_1()
                    .border_color(crate::theme::window_active())
                    .child(
                        Input::new(&self.create_title_input)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false),
                    ),
            )
            .child(
                div()
                    .pb(px(4.))
                    .border_b_1()
                    .border_color(crate::theme::border_color())
                    .child(
                        Input::new(&self.create_about_input)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false),
                    ),
            )
            .when_some(self.create_error.clone(), |col, err| {
                col.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(crate::theme::attention_button_fg())
                        .child(err),
                )
            })
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(crate::theme::window_subtext())
                    .child(
                        "Channels are a tool for broadcasting your messages to large audiences.",
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-new-channel")
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.close_settings(window, cx);
                            })),
                    )
                    .child(
                        Button::new("submit-new-channel")
                            .primary()
                            .disabled(self.create_pending)
                            .label(if self.create_pending {
                                "Creating…"
                            } else {
                                "Create"
                            })
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.submit_create_channel(cx);
                            })),
                    ),
            )
    }
}
