//! The media viewer for videos and GIFs, like Telegram Desktop's
//! `Media::View::OverlayWidget` with `PlaybackControls`
//! (`media/view/media_view_playback_controls.cpp`, `media_view.style`).

use std::{cell::Cell, path::Path, rc::Rc};

use gpui_kit::{
    component::{
        button::{Button, ButtonVariants},
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem},
        spinner::Spinner,
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};

use crate::{
    Phoenixgram,
    icons::TgIcon,
    media_zoom::Rect,
    session::{MessageKey, PhotoKey},
    video_player::{self, SEEK_STEP, SEEK_STEP_LONG, VideoPlayer},
};

/// `Media::Player::SpeedController` points with `lng_voice_speed_*` labels.
const SPEEDS: [(f64, &str); 6] = [
    (0.5, "Slow"),
    (1.0, "Normal"),
    (1.2, "Medium"),
    (1.5, "Fast"),
    (1.7, "Very fast"),
    (2.0, "Super fast"),
];
/// `mediaviewCaptionMargin.height` above the video and the controller area below it
/// (`recountSkipTop`: controller height plus twice `mediaviewCaptionPadding.bottom`).
const VIDEO_SKIP_TOP: f32 = 11.;
const VIDEO_SKIP_BOTTOM: f32 = CONTROLLER_HEIGHT + 2. * CONTROLLER_BOTTOM;

/// One item of the viewer's photo-and-video gallery (`SharedMediaType::PhotoVideo`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewerMedia {
    Photo(PhotoKey),
    Video(MessageKey),
}

pub(crate) fn rect_of(bounds: Bounds<Pixels>) -> Rect {
    Rect {
        x: f32::from(bounds.origin.x),
        y: f32::from(bounds.origin.y),
        w: f32::from(bounds.size.width),
        h: f32::from(bounds.size.height),
    }
}

pub(crate) fn bounds_of(rect: Rect) -> Bounds<Pixels> {
    Bounds::new(point(px(rect.x), px(rect.y)), size(px(rect.w), px(rect.h)))
}

/// Wheel notches in a scroll event, like `QWheelEvent::angleDelta / 120`.
pub(crate) fn wheel_notches(delta: &ScrollDelta) -> f32 {
    match delta {
        ScrollDelta::Lines(lines) => lines.y / crate::media_zoom::wheel_lines_per_notch(),
        ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 50.,
    }
}

/// A speed as Telegram's `SettingsButton` badge writes it: `1.5` or `2X`.
fn speed_badge(speed: f64) -> String {
    let tenths = (speed * 10.).round() as i64;
    if tenths % 10 == 0 {
        format!("{}X", tenths / 10)
    } else {
        format!("{}", tenths as f64 / 10.)
    }
}

/// mediaviewControllerSize, mediaviewControllerRadius, and mediaviewCaptionPadding.bottom.
const CONTROLLER_WIDTH: f32 = 480.;
const CONTROLLER_HEIGHT: f32 = 72.;
const CONTROLLER_RADIUS: f32 = 9.;
const CONTROLLER_BOTTOM: f32 = 6.;
/// mediaviewPlayProgressLeft + mediaviewPlayProgressSkip, mediaviewPlayProgressTop.
const PROGRESS_INSET: f32 = 14.;
const PROGRESS_SKIP: f32 = 10.;
const PROGRESS_TOP: f32 = 46.;
/// MediaSlider: 3 px line inside a 12 px seek area.
const SLIDER_HEIGHT: f32 = 12.;
const SLIDER_LINE: f32 = 3.;
/// mediaviewVolumeWidth, mediaviewVolumeToggleLeft, mediaviewVolumeTop, mediaviewVolumeSkip.
const VOLUME_WIDTH: f32 = 75.;
const VOLUME_LEFT: f32 = 6.;
const VOLUME_TOP: f32 = 6.;
const VOLUME_SKIP: f32 = 3.;
/// mediaviewButtonsRight, mediaviewButtonsTop, mediaviewPlayButtonTop.
const BUTTONS_RIGHT: f32 = 8.;
const BUTTONS_TOP: f32 = 6.;
const PLAY_TOP: f32 = 2.;
const MEDIAVIEW_TEXT_LEFT: f32 = 14.;
const MEDIAVIEW_TEXT_TOP: f32 = 26.;
const MEDIAVIEW_HEADER_TOP: f32 = 47.;
const MEDIAVIEW_TEXT_SKIP_HALF: f32 = 5.;
const MEDIAVIEW_ICON_OPACITY: f32 = 0.6;
const LINE_HEIGHT: f32 = 18.;

/// colors.palette: toastBg (mediaviewSaveMsgBg) and the mediaviewPlayback* colors.
fn controller_bg() -> Hsla {
    rgba(0x2c_30_33_e5).into()
}
fn playback_active() -> Hsla {
    rgb(0xc7_c7_c7).into()
}
fn playback_inactive() -> Hsla {
    rgb(0x25_25_25).into()
}
fn playback_inactive_over() -> Hsla {
    rgb(0x47_47_47).into()
}
fn playback_text() -> Hsla {
    rgba(0xff_ff_ff_c7).into()
}
fn playback_ripple() -> Hsla {
    rgba(0xff_ff_ff_14).into()
}

/// The open video: the message, the player once the file is local, and whether
/// it loops like a GIF.
pub(crate) struct VideoView {
    pub target: MessageKey,
    player: Option<VideoPlayer>,
    looping: bool,
    open_seq: u64,
}

/// An icon drawn in mediaviewPlaybackIconFg that brightens while `group` is hovered.
fn playback_icon(group: SharedString, icon: TgIcon) -> Div {
    let (width, height) = icon.logical_size();
    div()
        .relative()
        .w(px(width))
        .h(px(height))
        .child(
            div()
                .absolute()
                .inset_0()
                .group_hover(group.clone(), |style| style.invisible())
                .child(crate::icons::render(icon, playback_active())),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .invisible()
                .group_hover(group, |style| style.visible())
                .child(crate::icons::render(icon, white())),
        )
}

/// A mediaviewControlsButton: a round hover area with a centered icon.
fn playback_button(
    id: &'static str,
    side: f32,
    icon: TgIcon,
    tooltip: &'static str,
) -> Stateful<Div> {
    div()
        .id(id)
        .tooltip(move |window, cx| Tooltip::new(tooltip).build(window, cx))
        .group(id)
        .size(px(side))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|style| style.bg(playback_ripple()))
        .child(playback_icon(id.into(), icon))
}

/// Telegram's MediaSlider: a 3 px line with the played part, a 12 px seek handle
/// shown on hover, and click or drag seeking. `on_seek` gets the 0..1 position.
fn media_slider(
    id: &'static str,
    value: f32,
    on_seek: impl Fn(f32, &mut App) + Clone + 'static,
) -> Stateful<Div> {
    let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
    let fraction = {
        let bounds = Rc::clone(&bounds);
        move |position: Point<Pixels>| {
            let bounds = bounds.get();
            let width = f32::from(bounds.size.width).max(1.);
            (f32::from(position.x - bounds.origin.x) / width).clamp(0., 1.)
        }
    };
    let value = value.clamp(0., 1.);
    let line_top = (SLIDER_HEIGHT - SLIDER_LINE) / 2.;
    let press_seek = on_seek.clone();
    let press_fraction = fraction.clone();
    div()
        .id(id)
        .group(id)
        .relative()
        .h(px(SLIDER_HEIGHT))
        .cursor_pointer()
        .child(
            canvas(move |area, _, _| bounds.set(area), |_, (), _, _| {})
                .absolute()
                .inset_0(),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(line_top))
                .h(px(SLIDER_LINE))
                .rounded(px(SLIDER_LINE / 2.))
                .bg(playback_inactive())
                .group_hover(id, |style| style.bg(playback_inactive_over())),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(line_top))
                .h(px(SLIDER_LINE))
                .w(relative(value))
                .rounded(px(SLIDER_LINE / 2.))
                .bg(playback_active())
                .group_hover(id, |style| style.bg(white())),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left(relative(value))
                .ml(px(-SLIDER_HEIGHT / 2.))
                .size(px(SLIDER_HEIGHT))
                .rounded_full()
                .bg(white())
                .invisible()
                .group_hover(id, |style| style.visible()),
        )
        .on_mouse_down(MouseButton::Left, move |event, _, cx| {
            cx.stop_propagation();
            press_seek(press_fraction(event.position), cx);
        })
        .on_mouse_move(move |event, _, cx| {
            if event.pressed_button == Some(MouseButton::Left) {
                on_seek(fraction(event.position), cx);
            }
        })
        .on_click(|_, _, cx| cx.stop_propagation())
}

impl Phoenixgram {
    /// Videos and GIFs open in the media viewer instead of the system player.
    pub(crate) fn plays_in_viewer(&self, target: MessageKey) -> bool {
        self.chats.message_at(target).is_some_and(|message| {
            message.document.as_ref().is_some_and(|doc| doc.is_video)
                || message
                    .media_thumb
                    .as_ref()
                    .is_some_and(|thumb| (thumb.is_video || thumb.is_gif) && !thumb.is_sticker)
        })
    }

    /// Opens the viewer for `target`; playback starts once the file is local.
    pub(crate) fn show_video_viewer(
        &mut self,
        target: MessageKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .video_view
            .as_ref()
            .is_some_and(|view| view.target == target)
        {
            return;
        }
        let looping = self
            .chats
            .message_at(target)
            .and_then(|message| message.media_thumb.as_ref())
            .is_some_and(|thumb| thumb.is_gif);
        self.video_open_seq = self.video_open_seq.wrapping_add(1);
        self.video_view = Some(VideoView {
            target,
            player: None,
            looping,
            open_seq: self.video_open_seq,
        });
        self.activate_viewer_controls(cx);
        self.video_viewer_focus.focus(window, cx);
        cx.notify();
    }

    /// Starts playback once the file for the open video is in the media cache.
    pub(crate) fn play_video_file(
        &mut self,
        target: MessageKey,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        let volume = self.video_volume;
        let Some(view) = self
            .video_view
            .as_mut()
            .filter(|view| view.target == target && view.player.is_none())
        else {
            return;
        };
        let (repaint, wake) = async_channel::bounded::<()>(1);
        let mut player = VideoPlayer::open(path, volume, repaint);
        if (self.video_speed - 1.).abs() > f64::EPSILON {
            player.set_speed(self.video_speed);
        }
        view.player = Some(player);
        cx.spawn(async move |app, cx| {
            while wake.recv().await.is_ok() {
                if app.update(cx, |app, cx| app.video_tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Loops GIFs and repaints for a new frame.
    fn video_tick(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = &self.video_view
            && let Some(player) = &view.player
            && view.looping
            && player.snapshot_ended()
        {
            player.toggle();
        }
        cx.notify();
    }

    pub(crate) fn close_video_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.leave_video_viewer(window, cx) {
            return;
        }
        self.photos_controls_reset();
        if self.chats.selected().is_some() {
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    /// Stops the video and its download without moving focus. Returns whether a
    /// video was open.
    fn leave_video_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.video_view.take() else {
            return false;
        };
        self.viewer_zoom.borrow_mut().reset();
        if self
            .active_download
            .as_ref()
            .is_some_and(|download| download.target == view.target)
        {
            self.cancel_download(view.target, cx);
        }
        if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        true
    }

    /// The previous (`step < 0`) or next photo or video in the loaded history.
    pub(crate) fn adjacent_media(&self, from: MessageKey, step: i32) -> Option<ViewerMedia> {
        let index = self.history_ids.binary_search(&from.id).ok()?;
        let eligible = |&id: &i64| {
            let message = MessageKey {
                chat: from.chat,
                id,
            };
            let item = self.chats.message_at(message)?;
            if let Some(photo) = item.photo.as_deref() {
                let key = PhotoKey {
                    message,
                    id: photo.id,
                };
                return self
                    .photo_is_revealed(key)
                    .then_some(ViewerMedia::Photo(key));
            }
            let video = item.document.as_ref().is_some_and(|doc| doc.is_video)
                || item
                    .media_thumb
                    .as_ref()
                    .is_some_and(|thumb| thumb.is_video && !thumb.is_sticker);
            video.then_some(ViewerMedia::Video(message))
        };
        if step < 0 {
            self.history_ids[..index].iter().rev().find_map(eligible)
        } else {
            self.history_ids[index + 1..].iter().find_map(eligible)
        }
    }

    /// `OverlayWidget::moveToNext`: switches between the photo and video viewers.
    pub(crate) fn show_viewer_media(
        &mut self,
        media: ViewerMedia,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.viewer_zoom.borrow_mut().reset();
        match media {
            ViewerMedia::Photo(key) => {
                self.leave_video_viewer(window, cx);
                self.open_photo(key, window, cx);
            }
            ViewerMedia::Video(target) => {
                self.leave_photo_viewer(window);
                self.open_media(target, window, cx);
            }
        }
        self.activate_viewer_controls(cx);
    }

    /// `OverlayWidget::handleWheelEvent`: Ctrl zooms around the pointer, a plain
    /// wheel moves through the gallery.
    pub(crate) fn viewer_wheel(
        &mut self,
        event: &ScrollEvent,
        current: MessageKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let steps = self
            .viewer_zoom
            .borrow_mut()
            .wheel_steps(wheel_notches(&event.delta));
        if steps == 0 {
            return;
        }
        if event.modifiers.control {
            let anchor = Some((f32::from(event.position.x), f32::from(event.position.y)));
            let mut zoom = self.viewer_zoom.borrow_mut();
            for _ in 0..steps.unsigned_abs() {
                if steps > 0 {
                    zoom.zoom_in(anchor);
                } else {
                    zoom.zoom_out(anchor);
                }
            }
            drop(zoom);
            cx.notify();
        } else if let Some(media) = self.adjacent_media(current, if steps > 0 { -1 } else { 1 }) {
            self.show_viewer_media(media, window, cx);
        }
    }

    pub(crate) fn viewer_zoom_in(&mut self, cx: &mut Context<Self>) {
        self.viewer_zoom.borrow_mut().zoom_in(None);
        cx.notify();
    }

    pub(crate) fn viewer_zoom_out(&mut self, cx: &mut Context<Self>) {
        self.viewer_zoom.borrow_mut().zoom_out(None);
        cx.notify();
    }

    pub(crate) fn viewer_zoom_reset(&mut self, cx: &mut Context<Self>) {
        self.viewer_zoom.borrow_mut().zoom_reset();
        cx.notify();
    }

    /// Pans zoomed media while the left button is held.
    pub(crate) fn viewer_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.dragging()
            && self
                .viewer_zoom
                .borrow_mut()
                .drag_to(f32::from(event.position.x), f32::from(event.position.y))
        {
            cx.notify();
        }
    }

    /// `OverlayWidget::fillContextMenuActions` for a message photo or video.
    pub(crate) fn viewer_context_menu(
        &self,
        target: MessageKey,
        copy_label: Option<&'static str>,
        menu: PopupMenu,
        owner: &WeakEntity<Self>,
    ) -> PopupMenu {
        let Some(message) = self.chats.message_at(target) else {
            return menu;
        };
        let mut menu = menu;
        if message.regular {
            let owner = owner.clone();
            menu = menu.item(
                PopupMenuItem::new("Go To Message").on_click(move |_, window, cx| {
                    let _ =
                        owner.update(cx, |app, cx| app.viewer_go_to_message(target, window, cx));
                }),
            );
        }
        if let Some(label) = copy_label {
            let owner = owner.clone();
            menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                let _ = owner.update(cx, |app, cx| app.viewer_copy(target, cx));
            }));
        }
        if self.chats.can_save_message(target) && !self.send_pending {
            let owner = owner.clone();
            menu = menu.item(
                PopupMenuItem::new("Forward").on_click(move |_, window, cx| {
                    let owner = owner.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = owner.update(cx, |app, cx| {
                            app.close_viewers(window, cx);
                            app.open_forward_picker(vec![target], window, cx);
                        });
                    });
                }),
            );
        }
        if message.can_delete() && !self.send_pending && self.pending_delete.is_none() {
            let owner = owner.clone();
            menu = menu.item(PopupMenuItem::new("Delete").on_click(move |_, window, cx| {
                let _ = owner.update(cx, |app, cx| {
                    app.close_viewers(window, cx);
                    app.confirm_message_deletion(target, window, cx);
                });
            }));
        }
        if self.downloadable_media(target).is_some() {
            let owner = owner.clone();
            menu = menu.item(
                PopupMenuItem::new("Save As\u{2026}")
                    .disabled(self.file_picker_open || self.active_download.is_some())
                    .on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |app, cx| app.save_media_as(target, cx));
                    }),
            );
        }
        menu
    }

    fn close_viewers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.video_view.is_some() {
            self.close_video_viewer(window, cx);
        } else {
            self.close_photo_viewer(window, cx);
        }
    }

    /// `OverlayWidget::toMessage`.
    fn viewer_go_to_message(
        &mut self,
        target: MessageKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_viewers(window, cx);
        self.reveal_message(target, None, cx);
    }

    /// Copy for photos and Copy Frame for videos (`OverlayWidget::copyMedia`).
    fn viewer_copy(&mut self, target: MessageKey, cx: &mut Context<Self>) {
        if self.video_view.is_none() {
            if let Some(photo) = self
                .chats
                .message_at(target)
                .and_then(|m| m.photo.as_deref())
            {
                let key = PhotoKey {
                    message: target,
                    id: photo.id,
                };
                self.copy_photo(key, cx);
            }
            return;
        }
        let Some(frame) = self
            .video_view
            .as_ref()
            .and_then(|view| view.player.as_ref())
            .and_then(|player| player.snapshot().frame)
        else {
            return;
        };
        let native = frame.size(0);
        let Some(mut pixels) = frame.as_bytes(0).map(<[u8]>::to_vec) else {
            return;
        };
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let encode = cx.background_spawn(async move {
            let image =
                image::RgbaImage::from_raw(native.width.0 as u32, native.height.0 as u32, pixels)?;
            let mut png = std::io::Cursor::new(Vec::new());
            image.write_to(&mut png, image::ImageFormat::Png).ok()?;
            Some(png.into_inner())
        });
        cx.spawn(async move |_, cx| {
            if let Some(png) = encode.await {
                cx.update(|cx| {
                    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                        ImageFormat::Png,
                        png,
                    )));
                });
            }
        })
        .detach();
    }

    fn set_video_speed(&mut self, speed: f64, cx: &mut Context<Self>) {
        self.video_speed = speed;
        self.with_video_player(|player| player.set_speed(speed));
        self.persist_ui_preferences();
        cx.notify();
    }

    fn with_video_player(&mut self, action: impl FnOnce(&mut VideoPlayer)) {
        if let Some(player) = self
            .video_view
            .as_mut()
            .and_then(|view| view.player.as_mut())
        {
            action(player);
        }
    }

    pub(crate) fn video_toggle_play(&mut self, cx: &mut Context<Self>) {
        self.with_video_player(|player| player.toggle());
        self.activate_viewer_controls(cx);
    }

    pub(crate) fn video_seek_by(&mut self, delta: f64, cx: &mut Context<Self>) {
        self.with_video_player(|player| player.seek_by(delta));
        self.activate_viewer_controls(cx);
    }

    fn video_seek_fraction(&mut self, fraction: f32, cx: &mut Context<Self>) {
        self.with_video_player(|player| {
            let duration = player.snapshot().duration;
            player.seek(duration * f64::from(fraction));
        });
        self.activate_viewer_controls(cx);
    }

    fn set_video_volume(&mut self, volume: f64, cx: &mut Context<Self>) {
        if volume > 0. {
            self.video_volume_before_mute = volume;
        }
        self.video_volume = volume.clamp(0., 1.);
        let volume = self.video_volume;
        self.with_video_player(|player| player.set_volume(volume));
        self.persist_ui_preferences();
        cx.notify();
    }

    fn toggle_video_mute(&mut self, cx: &mut Context<Self>) {
        let volume = if self.video_volume > 0. {
            0.
        } else {
            self.video_volume_before_mute.max(0.1)
        };
        self.set_video_volume(volume, cx);
    }

    /// `mediaviewSpeedButton`: the settings icon with a speed badge and Telegram's
    /// speed menu.
    fn render_speed_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let speed = self.video_speed;
        let owner = cx.weak_entity();
        let changed = (speed - 1.).abs() > f64::EPSILON;
        div()
            .relative()
            .child(
                Button::new("video-speed")
                    .ghost()
                    .p_0()
                    .size(px(32.))
                    .rounded_full()
                    .child(playback_icon("video-speed".into(), TgIcon::PlayerSettings))
                    .tooltip("Playback speed")
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, _| {
                        for (value, label) in SPEEDS {
                            let owner = owner.clone();
                            menu = menu.item(
                                PopupMenuItem::new(format!("{label} ({}x)", value))
                                    .checked((speed - value).abs() < 0.01)
                                    .on_click(move |_, _, cx| {
                                        let _ = owner.update(cx, |app, cx| {
                                            app.set_video_speed(value, cx);
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .when(changed, |button| {
                button.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(2.))
                        .px(px(2.))
                        .rounded(px(3.))
                        .bg(playback_active())
                        .text_color(controller_bg().opacity(1.))
                        .text_size(px(8.))
                        .line_height(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .child(speed_badge(speed)),
                )
            })
    }

    pub(crate) fn render_video_viewer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = self.video_view.as_ref()?;
        let target = view.target;
        let snapshot = view.player.as_ref().map(|player| {
            let mut snapshot = player.snapshot();
            snapshot.retired = player.take_retired();
            snapshot
        });
        let message = self.chats.message_at(target);
        let header_text = message
            .and_then(|message| message.document.as_ref())
            .map(|doc| doc.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "File".to_owned());
        let from_name = message.and_then(|message| {
            message
                .signature
                .clone()
                .filter(|_| message.post)
                .or_else(|| message.sender_name.clone())
                .or_else(|| {
                    let title = self.chats.title();
                    (!title.is_empty()).then(|| title.to_owned())
                })
        });
        let date_text = message
            .map(|message| crate::theme::media_date_time(message.date))
            .unwrap_or_default();
        let caption = message
            .and_then(|message| message.copy_text.clone())
            .filter(|text| !text.is_empty());
        let download = self
            .active_download
            .as_ref()
            .filter(|download| download.target == target)
            .map(|download| {
                if download.size > 0 {
                    (download.received as f64 / download.size as f64 * 100.).round() as u32
                } else {
                    0
                }
            });
        let paused = snapshot.as_ref().is_none_or(|snapshot| snapshot.paused);
        let shown = self.photos_controls_shown() || paused;
        let maximized = window.is_maximized();
        let reduce_motion = cx.reduce_motion();
        let owner = cx.weak_entity();

        let stage = match &snapshot {
            Some(snapshot) if snapshot.failed => div()
                .text_color(crate::theme::media_view_foreground())
                .child("This video could not be played.")
                .into_any_element(),
            Some(snapshot) if snapshot.frame.is_some() => {
                let frame = snapshot.frame.clone();
                let retired = snapshot.retired.clone();
                let zoom = Rc::clone(&self.viewer_zoom);
                let zoom_key = target.id as u64;
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        for old in &retired {
                            let _ = window.drop_image(old.clone());
                        }
                        let Some(frame) = frame.clone() else {
                            return;
                        };
                        let native = frame.size(0);
                        let scale = window.scale_factor().max(1.);
                        let natural = (
                            native.width.0 as f32 / scale,
                            native.height.0 as f32 / scale,
                        );
                        let outer = rect_of(bounds);
                        let available = Rect {
                            y: outer.y + VIDEO_SKIP_TOP,
                            h: (outer.h - VIDEO_SKIP_TOP - VIDEO_SKIP_BOTTOM).max(1.),
                            ..outer
                        };
                        let rect = zoom
                            .borrow_mut()
                            .layout(zoom_key, natural, available, outer);
                        let draw = bounds_of(rect);
                        let _ =
                            window.paint_image(bounds, draw, Corners::default(), frame, 0, false);
                    },
                )
                .absolute()
                .inset_0()
                .into_any_element()
            }
            _ => div()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .child(Spinner::new().color(white()))
                .when_some(download, |column, percent| {
                    column.child(
                        div()
                            .text_color(playback_text())
                            .child(format!("{percent}%")),
                    )
                })
                .into_any_element(),
        };

        let controller = snapshot
            .as_ref()
            .filter(|snapshot| !snapshot.failed)
            .map(|snapshot| {
                let progress = if snapshot.duration > 0. {
                    (snapshot.position / snapshot.duration) as f32
                } else {
                    0.
                };
                let played = video_player::format_time(snapshot.position);
                let left = format!(
                    "-{}",
                    video_player::format_time((snapshot.duration - snapshot.position).max(0.))
                );
                let volume = self.video_volume;
                let volume_icon = if volume <= 0. {
                    TgIcon::PlayerVolumeOff
                } else if volume < 0.5 {
                    TgIcon::PlayerVolumeSmall
                } else {
                    TgIcon::PlayerVolumeOn
                };
                let fullscreen = window.is_fullscreen();
                let seek_owner = owner.clone();
                let volume_owner = owner.clone();
                div()
                    .id("video-controller")
                    .relative()
                    .w(px(CONTROLLER_WIDTH))
                    .max_w_full()
                    .h(px(CONTROLLER_HEIGHT))
                    .rounded(px(CONTROLLER_RADIUS))
                    .bg(controller_bg())
                    .occlude()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(PLAY_TOP))
                            .flex()
                            .justify_center()
                            .child(
                                playback_button(
                                    "video-play-pause",
                                    40.,
                                    if snapshot.paused {
                                        TgIcon::PlayerPlayBig
                                    } else {
                                        TgIcon::PlayerPauseBig
                                    },
                                    if snapshot.paused { "Play" } else { "Pause" },
                                )
                                .on_click(cx.listener(
                                    |app, _, _, cx| {
                                        cx.stop_propagation();
                                        app.video_toggle_play(cx);
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(VOLUME_LEFT))
                            .top(px(VOLUME_TOP))
                            .flex()
                            .items_center()
                            .gap(px(VOLUME_SKIP))
                            .child(
                                playback_button(
                                    "video-volume-toggle",
                                    32.,
                                    volume_icon,
                                    if volume > 0. { "Mute" } else { "Unmute" },
                                )
                                .on_click(cx.listener(
                                    |app, _, _, cx| {
                                        cx.stop_propagation();
                                        app.toggle_video_mute(cx);
                                    },
                                )),
                            )
                            .child(
                                media_slider("video-volume", volume as f32, move |value, cx| {
                                    let _ = volume_owner.update(cx, |app, cx| {
                                        app.set_video_volume(f64::from(value), cx);
                                    });
                                })
                                .w(px(VOLUME_WIDTH)),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(BUTTONS_RIGHT))
                            .top(px(BUTTONS_TOP))
                            .child(self.render_speed_button(cx)),
                    )
                    .child(
                        div()
                            .absolute()
                            .right(px(BUTTONS_RIGHT + 32. + 4.))
                            .top(px(BUTTONS_TOP))
                            .child(
                                playback_button(
                                    "video-fullscreen",
                                    32.,
                                    if fullscreen {
                                        TgIcon::PlayerMinimize
                                    } else {
                                        TgIcon::PlayerFullscreen
                                    },
                                    if fullscreen {
                                        "Exit Full Screen"
                                    } else {
                                        "Full Screen"
                                    },
                                )
                                .on_click(|_, window, cx| {
                                    cx.stop_propagation();
                                    window.toggle_fullscreen();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(PROGRESS_INSET))
                            .right(px(PROGRESS_INSET))
                            .top(px(PROGRESS_TOP))
                            .h(px(LINE_HEIGHT))
                            .flex()
                            .items_center()
                            .gap(px(PROGRESS_SKIP))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(playback_text())
                            .child(div().flex_shrink_0().child(played))
                            .child(
                                media_slider("video-seek", progress, move |value, cx| {
                                    let _ = seek_owner.update(cx, |app, cx| {
                                        app.video_seek_fraction(value, cx);
                                    });
                                })
                                .flex_1(),
                            )
                            .child(div().flex_shrink_0().child(left)),
                    )
            });

        let controls = div()
            .id("video-viewer-controls")
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("video-viewer-title")
                    .absolute()
                    .top_0()
                    .right_0()
                    .flex()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        crate::photos::viewer_title_button(
                            "video-viewer-minimize",
                            TgIcon::ViewerMinimize,
                        )
                        .window_control_area(WindowControlArea::Min),
                    )
                    .child(
                        crate::photos::viewer_title_button(
                            "video-viewer-maximize",
                            if maximized {
                                TgIcon::ViewerRestore
                            } else {
                                TgIcon::ViewerMaximize
                            },
                        )
                        .window_control_area(WindowControlArea::Max),
                    )
                    .child(
                        crate::photos::viewer_title_button(
                            "close-video-viewer",
                            TgIcon::ViewerClose,
                        )
                        .on_click(cx.listener(|app, _, window, cx| {
                            cx.stop_propagation();
                            app.close_video_viewer(window, cx);
                        })),
                    ),
            )
            .child(
                div()
                    .id("video-viewer-header")
                    .absolute()
                    .text_color(white().opacity(MEDIAVIEW_ICON_OPACITY))
                    .left(px(MEDIAVIEW_TEXT_LEFT))
                    .bottom(px(MEDIAVIEW_TEXT_TOP - LINE_HEIGHT))
                    .flex()
                    .flex_col()
                    .gap(px(MEDIAVIEW_HEADER_TOP - MEDIAVIEW_TEXT_TOP - LINE_HEIGHT))
                    .line_height(px(LINE_HEIGHT))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("video-viewer-header-text")
                            .max_w(px(320.))
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .hover(|style| style.text_color(white()))
                            .child(header_text),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(MEDIAVIEW_TEXT_SKIP_HALF))
                            .when_some(from_name, |line, name| {
                                line.child(
                                    div()
                                        .id("video-viewer-name")
                                        .max_w(px(320.))
                                        .truncate()
                                        .hover(|style| style.text_color(white()))
                                        .child(name),
                                )
                                .child("\u{2022}")
                            })
                            .child(
                                div()
                                    .id("video-viewer-date")
                                    .hover(|style| style.text_color(white()))
                                    .child(date_text),
                            ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(CONTROLLER_BOTTOM))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(11.))
                    .when_some(caption, |column, text| {
                        column.child(
                            div()
                                .id("video-viewer-caption")
                                .max_w(px(CONTROLLER_WIDTH))
                                .rounded(px(6.))
                                .bg(rgba(0x11_11_11_80))
                                .px(px(11.))
                                .py(px(6.))
                                .line_height(px(LINE_HEIGHT))
                                .text_color(white())
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(text),
                        )
                    })
                    .children(controller),
            );
        let controls = if reduce_motion {
            controls
                .opacity(if shown { 1. } else { 0. })
                .into_any_element()
        } else {
            let (from, to, duration) = if shown { (0., 1., 200) } else { (1., 0., 600) };
            controls
                .with_animation(
                    (
                        "video-viewer-controls",
                        self.photos_controls_seq() * 2 + u64::from(shown),
                    ),
                    Animation::new(crate::theme::anim_duration(duration)),
                    move |el, p| el.opacity(from + (to - from) * p),
                )
                .into_any_element()
        };

        let overlay = div()
            .id("video-media-viewer")
            .occlude()
            .track_focus(&self.video_viewer_focus)
            .key_context("PhoenixgramVideoViewer")
            .on_action(cx.listener(|app, _: &crate::CloseVideoViewer, window, cx| {
                app.close_video_viewer(window, cx);
            }))
            .on_action(cx.listener(|app, _: &crate::VideoTogglePlay, _, cx| {
                app.video_toggle_play(cx);
            }))
            .on_action(cx.listener(|app, _: &crate::VideoSeekBackward, _, cx| {
                app.video_seek_by(-SEEK_STEP, cx);
            }))
            .on_action(cx.listener(|app, _: &crate::VideoSeekForward, _, cx| {
                app.video_seek_by(SEEK_STEP, cx);
            }))
            .on_action(cx.listener(|app, _: &crate::VideoSeekBackwardLong, _, cx| {
                app.video_seek_by(-SEEK_STEP_LONG, cx);
            }))
            .on_action(cx.listener(|app, _: &crate::VideoSeekForwardLong, _, cx| {
                app.video_seek_by(SEEK_STEP_LONG, cx);
            }))
            .on_action(|_: &crate::VideoToggleFullscreen, window, _| {
                window.toggle_fullscreen();
            })
            .absolute()
            .inset_0()
            .bg(crate::theme::media_view_background())
            .text_color(crate::theme::media_view_foreground())
            .on_action(cx.listener(|app, _: &crate::ViewerZoomIn, _, cx| app.viewer_zoom_in(cx)))
            .on_action(cx.listener(|app, _: &crate::ViewerZoomOut, _, cx| app.viewer_zoom_out(cx)))
            .on_action(cx.listener(|app, _: &crate::ViewerZoomReset, _, cx| {
                app.viewer_zoom_reset(cx);
            }))
            .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, _, cx| {
                app.activate_viewer_controls(cx);
                app.viewer_drag(event, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, event: &MouseDownEvent, _, _| {
                    app.viewer_zoom
                        .borrow_mut()
                        .press(f32::from(event.position.x), f32::from(event.position.y));
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|app, _, _, cx| app.viewer_zoom_reset(cx)),
            )
            .on_scroll(cx.listener(move |app, event: &ScrollEvent, window, cx| {
                app.viewer_wheel(event, target, window, cx);
            }))
            // OverlayWidget::handleMouseRelease: a click on the video toggles playback
            // (a double click also toggles full screen); anywhere else closes.
            .on_click(cx.listener(|app, event: &ClickEvent, window, cx| {
                if !app.viewer_zoom.borrow_mut().release() {
                    return;
                }
                let position = event.position();
                let on_video = app
                    .viewer_zoom
                    .borrow()
                    .rect()
                    .contains(f32::from(position.x), f32::from(position.y));
                let playing = app
                    .video_view
                    .as_ref()
                    .is_some_and(|view| view.player.is_some());
                if on_video && playing {
                    app.video_toggle_play(cx);
                    if event.click_count() == 2 {
                        window.toggle_fullscreen();
                    }
                } else if !on_video {
                    app.close_video_viewer(window, cx);
                }
            }))
            .child({
                let menu_owner = owner.clone();
                let copy = snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.frame.is_some())
                    .then_some("Copy Frame");
                div()
                    .id("video-viewer-surface")
                    .absolute()
                    .inset_0()
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .pt(px(VIDEO_SKIP_TOP))
                            .pb(px(VIDEO_SKIP_BOTTOM))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(stage),
                    )
                    .context_menu(move |menu, _, cx| {
                        let Some(app) = menu_owner.upgrade() else {
                            return menu;
                        };
                        app.read(cx)
                            .viewer_context_menu(target, copy, menu, &menu_owner)
                    })
            })
            .children(self.adjacent_media(target, -1).map(|media| {
                self.render_viewer_nav(
                    "video-viewer-prev",
                    TgIcon::MediaPrev,
                    true,
                    cx.listener(move |app, _, window, cx| {
                        cx.stop_propagation();
                        app.show_viewer_media(media, window, cx);
                    }),
                )
            }))
            .children(self.adjacent_media(target, 1).map(|media| {
                self.render_viewer_nav(
                    "video-viewer-next",
                    TgIcon::MediaNext,
                    false,
                    cx.listener(move |app, _, window, cx| {
                        cx.stop_propagation();
                        app.show_viewer_media(media, window, cx);
                    }),
                )
            }))
            .child(controls);
        Some(if reduce_motion {
            overlay.into_any_element()
        } else {
            overlay
                .with_animation(
                    ("video-viewer-open", view.open_seq),
                    Animation::new(crate::theme::anim_duration(crate::theme::ANIM_BOX_MS))
                        .with_easing(crate::theme::ease_out_cubic),
                    |el, p| el.opacity(p),
                )
                .into_any_element()
        })
    }
}
