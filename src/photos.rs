use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Cursor,
    sync::Arc,
};

use gpui_kit::{
    assets::IconName,
    component::{
        Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem},
        spinner::Spinner,
    },
    prelude::FluentBuilder,
    *,
};

use crate::{
    ClosePhotoViewer, NextPhotoViewer, Phoenixgram, PreviousPhotoViewer,
    session::{Authorization, MessagePhoto, PhotoKey, PhotoPurpose, PhotoRequest, Request},
};

const PREVIEW_LIMIT: usize = 48;
const PREVIEW_CONCURRENCY: usize = 4;
const PHOTO_MAX_SIDE: f32 = 430.;
/// media/view/media_view.style geometry.
const MEDIAVIEW_CONTROL_SIZE: f32 = 90.;
const MEDIAVIEW_ICON_WIDTH: f32 = 46.;
const MEDIAVIEW_ICON_HEIGHT: f32 = 54.;
const MEDIAVIEW_ICON_OVER: f32 = 36.;
const MEDIAVIEW_TEXT_LEFT: f32 = 14.;
const MEDIAVIEW_TEXT_SKIP_HALF: f32 = 5.;
const MEDIAVIEW_HEADER_TOP: f32 = 47.;
const MEDIAVIEW_TEXT_TOP: f32 = 26.;
const MEDIAVIEW_CAPTION_MARGIN: f32 = 11.;
const MEDIAVIEW_GROUP_HEIGHT: f32 = 80.;
const MSG_LINE_HEIGHT: f32 = 18.;

/// platform_overlay_widget.h: controls and footer text are drawn at
/// kMaximizedIconOpacity and reach full opacity under the pointer; the hover
/// circle uses kOverBackgroundOpacity of black.
const MEDIAVIEW_ICON_OPACITY: f32 = 0.6;
const MEDIAVIEW_OVER_BACKGROUND: f32 = 0.2775;
/// mediaviewWaitHide, mediaviewHideDuration, and mediaviewShowDuration.
const MEDIAVIEW_WAIT_HIDE: std::time::Duration = std::time::Duration::from_millis(1100);
const MEDIAVIEW_HIDE_MS: u64 = 600;
const MEDIAVIEW_SHOW_MS: u64 = 200;

/// Two stacked copies of an icon, dim by default and bright while `group` is hovered.
fn viewer_fade_icon(group: &'static str, icon: crate::icons::TgIcon) -> Div {
    let (width, height) = icon.logical_size();
    div()
        .relative()
        .w(px(width))
        .h(px(height))
        .child(
            div()
                .absolute()
                .inset_0()
                .group_hover(group, |style| style.invisible())
                .child(crate::icons::render(
                    icon,
                    white().opacity(MEDIAVIEW_ICON_OPACITY),
                )),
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

pub(crate) fn viewer_title_button(id: &'static str, icon: crate::icons::TgIcon) -> Stateful<Div> {
    div()
        .id(id)
        .group(id)
        .w(px(44.))
        .h(px(32.))
        .child(viewer_fade_icon(id, icon))
}

/// A 46 x 54 media viewer control whose 36 px hover circle uses mediaviewControlBg.
fn viewer_icon_button(
    id: &'static str,
    icon: crate::icons::TgIcon,
    tooltip: &'static str,
) -> Button {
    Button::new(id)
        .ghost()
        .p_0()
        .w(px(MEDIAVIEW_ICON_WIDTH))
        .h(px(MEDIAVIEW_ICON_HEIGHT))
        .rounded_none()
        .child(
            div()
                .group(id)
                .size(px(MEDIAVIEW_ICON_OVER))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .hover(|style| style.bg(black().opacity(MEDIAVIEW_OVER_BACKGROUND)))
                .child(viewer_fade_icon(id, icon)),
        )
        .tooltip(tooltip)
        .accessibility_label(tooltip)
}

#[derive(Default)]
pub(crate) struct Photos {
    previews: HashMap<PhotoKey, Option<Arc<RenderImage>>>,
    preview_order: VecDeque<PhotoKey>,
    pending: HashSet<PhotoKey>,
    revealed: HashSet<PhotoKey>,
    view: Option<ViewedPhoto>,
    copy: Option<PhotoRequest>,
    generation: u64,
    open_seq: u64,
    /// "Photo N of M" positions from the chat's photo overview.
    positions: HashMap<crate::session::MessageKey, (i32, i32)>,
    position_pending: HashSet<crate::session::MessageKey>,
    /// OverlayWidget controls fade: shown state, animation sequence, the hide
    /// deadline after the last pointer movement, and the pending hide timer.
    /// Previews that just finished loading fade in once (`fadeWrapDuration`).
    fresh_previews: crate::anim::Fresh<PhotoKey>,
    controls_shown: bool,
    controls_seq: u64,
    controls_deadline: Option<std::time::Instant>,
    controls_timer: Option<Task<()>>,
}

struct ViewedPhoto {
    request: PhotoRequest,
    image: Option<Result<Arc<RenderImage>, String>>,
    /// Counter-clockwise quarter turns from the media viewer's rotate button.
    rotation: u8,
    rotated: Option<Arc<RenderImage>>,
}

/// Rotates a BGRA render image by `quarter_turns` counter-clockwise quarter turns.
fn rotate_render_image(image: &RenderImage, quarter_turns: u8) -> Option<Arc<RenderImage>> {
    let size = image.size(0);
    let (width, height) = (
        u32::try_from(size.width.0).ok()?,
        u32::try_from(size.height.0).ok()?,
    );
    let buffer = image::RgbaImage::from_raw(width, height, image.as_bytes(0)?.to_vec())?;
    let rotated = match quarter_turns % 4 {
        1 => image::imageops::rotate270(&buffer),
        2 => image::imageops::rotate180(&buffer),
        3 => image::imageops::rotate90(&buffer),
        _ => buffer,
    };
    Some(Arc::new(RenderImage::new([image::Frame::new(rotated)])))
}

impl Photos {
    pub(crate) fn preview_fresh_since(&self, key: PhotoKey) -> Option<std::time::Instant> {
        self.fresh_previews.since(&key)
    }

    pub(crate) fn preview_image(&self, key: PhotoKey) -> Option<Arc<RenderImage>> {
        self.previews.get(&key).and_then(Clone::clone)
    }

    pub(crate) fn is_revealed(&self, key: PhotoKey, photo: &MessagePhoto) -> bool {
        !photo.spoiler || self.revealed.contains(&key)
    }

    pub(crate) fn cancel_copy(&mut self) {
        self.copy = None;
    }

    fn request(&mut self, key: PhotoKey, purpose: PhotoPurpose) -> PhotoRequest {
        self.generation += 1;
        PhotoRequest {
            key,
            purpose,
            generation: self.generation,
        }
    }
}

pub(crate) fn decode_render_image(
    bytes: &[u8],
    max_side: Option<u32>,
) -> Result<Arc<RenderImage>, String> {
    use image::ImageDecoder as _;

    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let (width, height) = decoder.dimensions();
    if width.max(height) > 4096 {
        return Err("The photo dimensions are unsupported.".into());
    }
    let orientation = decoder.orientation().map_err(|error| error.to_string())?;
    let mut decoded =
        image::DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    decoded.apply_orientation(orientation);
    if let Some(limit) = max_side
        && decoded.width().max(decoded.height()) > limit
    {
        decoded = decoded.resize(limit, limit, image::imageops::FilterType::Lanczos3);
    }
    let mut rgba = decoded.into_rgba8();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new([image::Frame::new(rgba)])))
}

impl Phoenixgram {
    pub(crate) fn can_copy_photo_from_history(&self, key: PhotoKey) -> bool {
        self.chats
            .shareable_photo(key)
            .is_some_and(|photo| self.photos.is_revealed(key, photo))
            && self.photos.previews.get(&key).is_some_and(Option::is_some)
    }

    pub(crate) fn render_photo(
        &self,
        key: PhotoKey,
        photo: &MessagePhoto,
        owner: WeakEntity<Self>,
        round_top: bool,
        round_bottom: bool,
        cx: &App,
    ) -> impl IntoElement {
        self.render_photo_tile(key, photo, owner, false, None, round_top, round_bottom, cx)
    }

    /// Renders a multi-photo album (`grouped_id`) as a unified Telegram Desktop mosaic grid.
    pub(crate) fn render_album_grid(
        &self,
        items: &[(PhotoKey, &MessagePhoto)],
        owner: WeakEntity<Self>,
        round_top: bool,
        round_bottom: bool,
        cx: &App,
    ) -> AnyElement {
        const GRID_WIDTH: f32 = 426.;
        const GAP: f32 = 2.;
        let top_r = if round_top { 12. } else { 0. };
        let bot_r = if round_bottom { 12. } else { 0. };

        let tile = |idx: usize, w: f32, h: f32| {
            let (key, photo) = items[idx];
            self.render_photo_tile(
                key,
                photo,
                owner.clone(),
                false,
                Some((w, h)),
                false,
                false,
                cx,
            )
        };

        let content = match items.len() {
            2 => {
                let half = (GRID_WIDTH - GAP) * 0.5;
                div()
                    .flex()
                    .gap(px(GAP))
                    .child(tile(0, half, 220.))
                    .child(tile(1, half, 220.))
                    .into_any_element()
            }
            3 => {
                let left_w = 240.;
                let right_w = GRID_WIDTH - left_w - GAP;
                let right_h = (264. - GAP) * 0.5;
                div()
                    .flex()
                    .gap(px(GAP))
                    .child(tile(0, left_w, 264.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(GAP))
                            .child(tile(1, right_w, right_h))
                            .child(tile(2, right_w, right_h)),
                    )
                    .into_any_element()
            }
            4 => {
                let half = (GRID_WIDTH - GAP) * 0.5;
                div()
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .child(
                        div()
                            .flex()
                            .gap(px(GAP))
                            .child(tile(0, half, 156.))
                            .child(tile(1, half, 156.)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(GAP))
                            .child(tile(2, half, 156.))
                            .child(tile(3, half, 156.)),
                    )
                    .into_any_element()
            }
            n => {
                let half = (GRID_WIDTH - GAP) * 0.5;
                let third = (GRID_WIDTH - GAP * 2.0) / 3.0;
                let mut rows = div().flex().flex_col().gap(px(GAP));
                let mut cursor = 0usize;
                if n >= 2 {
                    rows = rows.child(
                        div()
                            .flex()
                            .gap(px(GAP))
                            .child(tile(0, half, 168.))
                            .child(tile(1, half, 168.)),
                    );
                    cursor = 2;
                }
                while cursor < n {
                    let rem = n - cursor;
                    let cols = if rem == 2 { 2 } else { 3.min(rem) };
                    let col_w = match cols {
                        1 => GRID_WIDTH,
                        2 => half,
                        _ => third,
                    };
                    let mut row = div().flex().gap(px(GAP));
                    for i in cursor..cursor + cols {
                        row = row.child(tile(i, col_w, 126.));
                    }
                    rows = rows.child(row);
                    cursor += cols;
                }
                rows.into_any_element()
            }
        };

        div()
            .w(px(GRID_WIDTH))
            .max_w_full()
            .rounded_tl(px(top_r))
            .rounded_tr(px(top_r))
            .rounded_bl(px(bot_r))
            .rounded_br(px(bot_r))
            .overflow_hidden()
            .child(content)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_photo_tile(
        &self,
        key: PhotoKey,
        photo: &MessagePhoto,
        owner: WeakEntity<Self>,
        in_album_strip: bool,
        fixed_size: Option<(f32, f32)>,
        round_top: bool,
        round_bottom: bool,
        _cx: &App,
    ) -> impl IntoElement {
        let revealed = self.photos.is_revealed(key, photo);
        let label = if revealed {
            "Open Photo"
        } else {
            "Reveal Photo"
        };
        let (width, height) = if let Some(exact) = fixed_size {
            exact
        } else if in_album_strip {
            (52., 42.)
        } else {
            // Preserve true aspect ratio so wide banners/screenshots are never cropped horizontally.
            let raw_w = photo.width.max(1) as f32;
            let raw_h = photo.height.max(1) as f32;
            let scale = (PHOTO_MAX_SIDE / raw_w.max(raw_h)).min(1.);
            let w = (raw_w * scale).clamp(120., PHOTO_MAX_SIDE);
            let h = (w * raw_h / raw_w).clamp(48., PHOTO_MAX_SIDE);
            (w.round(), h.round())
        };
        let top_radius = if in_album_strip {
            6.
        } else if round_top {
            12.
        } else {
            0.
        };
        let bottom_radius = if in_album_strip {
            6.
        } else if round_bottom {
            12.
        } else {
            0.
        };
        let current = in_album_strip
            && self
                .photos
                .view
                .as_ref()
                .is_some_and(|view| view.request.key == key);
        let preview = revealed
            .then(|| self.photos.previews.get(&key))
            .flatten()
            .and_then(Clone::clone);
        let should_request = revealed
            && photo.preview
            && !self.photos.previews.contains_key(&key)
            && !self.photos.pending.contains(&key);
        let loading = self.photos.pending.contains(&key);
        let click_owner = owner.clone();
        div()
            .w(px(width))
            .when(in_album_strip, |tile| tile.flex_shrink_0())
            .max_w_full()
            .when(should_request, |row| {
                row.on_children_prepainted(move |bounds, window, cx| {
                    if !bounds
                        .first()
                        .is_some_and(|bounds| bounds.intersects(&window.content_mask().bounds))
                    {
                        return;
                    }
                    let owner = owner.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |app, cx| app.request_photo_preview(key, cx));
                    });
                })
            })
            .child(
                div()
                    .id(("message-photo", key.message.id as u64))
                    .w_full()
                    .h(px(height))
                    .rounded_tl(px(top_radius))
                    .rounded_tr(px(top_radius))
                    .rounded_bl(px(bottom_radius))
                    .rounded_br(px(bottom_radius))
                    .overflow_hidden()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if preview.is_some() {
                        transparent_black()
                    } else if !revealed {
                        rgb(0x2b_343c).into()
                    } else {
                        rgba(0x00_00_00_18).into()
                    })
                    .when(current, |tile| tile.border_2().border_color(white()))
                    .when(!current && in_album_strip, |tile| tile.opacity(0.65))
                    .tooltip(move |_, cx| {
                        cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(label))
                            .into()
                    })
                    .child(if let Some(image) = preview {
                        crate::anim::appear(
                            img(image)
                                .size_full()
                                .rounded_tl(px(top_radius))
                                .rounded_tr(px(top_radius))
                                .rounded_bl(px(bottom_radius))
                                .rounded_br(px(bottom_radius))
                                .object_fit(ObjectFit::Cover)
                                .into_any_element(),
                            ("photo-appear", key.id as u64 ^ key.message.id as u64),
                            self.photos.preview_fresh_since(key),
                            0.,
                            crate::anim::APPEAR_MS,
                            crate::anim::reduce_motion(),
                        )
                    } else if loading {
                        Spinner::new().color(white()).into_any_element()
                    } else if in_album_strip {
                        Icon::new(IconName::Image)
                            .text_color(white())
                            .into_any_element()
                    } else if !revealed {
                        div()
                            .rounded_full()
                            .px(px(14.))
                            .py(px(6.))
                            .bg(rgba(0x00_00_00_66))
                            .text_color(white())
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Click to view spoiler")
                            .into_any_element()
                    } else {
                        div()
                            .text_size(px(12.))
                            .text_color(crate::theme::window_subtext())
                            .child("Photo")
                            .into_any_element()
                    })
                    .on_click(move |_, window, cx| {
                        let _ = click_owner.update(cx, |app, cx| {
                            if in_album_strip {
                                let Some(photo) = app.chats.photo_at(key) else {
                                    return;
                                };
                                if app.photos.is_revealed(key, photo) {
                                    if !current {
                                        app.select_viewed_photo(key, window);
                                    }
                                } else {
                                    app.photos.revealed.insert(key);
                                }
                                cx.notify();
                            } else {
                                app.open_photo(key, window, cx);
                            }
                        });
                    }),
            )
    }

    fn request_photo_preview(&mut self, key: PhotoKey, cx: &mut Context<Self>) {
        if self.authorization != Authorization::Ready
            || self.photos.pending.len() >= PREVIEW_CONCURRENCY
            || self.photos.previews.contains_key(&key)
            || !self
                .chats
                .photo_at(key)
                .is_some_and(|photo| photo.preview && self.photos.is_revealed(key, photo))
            || !self.photos.pending.insert(key)
        {
            return;
        }
        let request = self.photos.request(key, PhotoPurpose::Preview);
        self.send(Request::LoadPhoto(request));
        cx.notify();
    }

    pub(crate) fn open_photo(
        &mut self,
        key: PhotoKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(photo) = self.chats.photo_at(key) else {
            return;
        };
        if !self.photos.is_revealed(key, photo) {
            self.photos.revealed.insert(key);
            cx.notify();
            return;
        }
        if self.photos.view.is_none() {
            self.photos.open_seq = self.photos.open_seq.wrapping_add(1);
        }
        self.select_viewed_photo(key, window);
        self.activate_viewer_controls(cx);
        self.photo_viewer_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_photo_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_viewed_photo(window);
        self.viewer_zoom.borrow_mut().reset();
        self.photos.controls_shown = false;
        self.photos.controls_deadline = None;
        self.photos.controls_timer = None;
        if self.settings_page.is_some() {
            self.settings_focus.focus(window, cx);
        } else if self.chats.selected().is_some() && !self.pinned_list_open {
            self.focus_composer(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn render_photo_viewer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = self.photos.view.as_ref()?;
        let key = view.request.key;
        let available = self.authorization == Authorization::Ready
            && self
                .chats
                .photo_at(key)
                .is_some_and(|photo| self.photos.is_revealed(key, photo));
        let owner = cx.weak_entity();
        let album: Vec<_> = self
            .chats
            .album_members(key.message)
            .into_iter()
            .filter_map(|message| Some((message.key(), message.photo.as_deref()?)))
            .collect();
        let show_album = album.len() > 1;
        let prev_media = self.adjacent_media(key.message, -1);
        let next_media = self.adjacent_media(key.message, 1);
        let can_share = available
            && view.image.as_ref().is_some_and(Result::is_ok)
            && self.chats.shareable_photo(key).is_some();
        let caption = self
            .chats
            .message_at(key.message)
            .and_then(|msg| msg.copy_text.as_deref())
            .filter(|text| !text.is_empty())
            .map(str::to_owned);

        let viewed_message = self.chats.message_at(key.message);
        let header_text = self.photos.positions.get(&key.message).map_or_else(
            || "Photo".to_owned(),
            |(index, total)| format!("Photo {index} of {total}"),
        );
        let from_name = viewed_message.and_then(|message| {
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
        let date_text = viewed_message
            .map(|message| crate::theme::media_date_time(message.date))
            .unwrap_or_default();
        // resizeCenteredControls: the caption and album strip keep clear of the
        // bottom-left texts (estimated with Open Sans 13 px average advance).
        let text_chars = header_text.chars().count().max(
            from_name
                .as_deref()
                .map_or(0, |name| name.chars().count() + 3)
                + date_text.chars().count(),
        );
        let caption_skip = MEDIAVIEW_TEXT_LEFT + text_chars as f32 * 6.6 + MEDIAVIEW_CAPTION_MARGIN;
        let maximized = window.is_maximized();

        let reduce_motion = cx.reduce_motion();
        let zoomed_photo = match (&view.image, available) {
            (Some(Ok(image)), true) => {
                let image = view.rotated.as_ref().unwrap_or(image).clone();
                let zoom = std::rc::Rc::clone(&self.viewer_zoom);
                let zoom_key = (key.id as u64)
                    .wrapping_mul(31)
                    .wrapping_add(key.message.id as u64)
                    .wrapping_mul(4)
                    .wrapping_add(u64::from(view.rotation));
                let menu_owner = owner.clone();
                let target = key.message;
                let copy = self.chats.shareable_photo(key).is_some().then_some("Copy");
                let layer = div()
                    .id("photo-viewer-surface")
                    .absolute()
                    .inset_0()
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                let native = image.size(0);
                                let scale = window.scale_factor().max(1.);
                                let natural = (
                                    native.width.0 as f32 / scale,
                                    native.height.0 as f32 / scale,
                                );
                                // recountSkipTop: without playback controls a photo
                                // may use the whole viewer.
                                let outer = crate::video_viewer::rect_of(bounds);
                                let rect =
                                    zoom.borrow_mut().layout(zoom_key, natural, outer, outer);
                                let _ = window.paint_image(
                                    bounds,
                                    crate::video_viewer::bounds_of(rect),
                                    Corners::default(),
                                    image.clone(),
                                    0,
                                    false,
                                );
                            },
                        )
                        .size_full(),
                    )
                    .context_menu(move |menu, _, cx| {
                        let Some(app) = menu_owner.upgrade() else {
                            return menu;
                        };
                        app.read(cx)
                            .viewer_context_menu(target, copy, menu, &menu_owner)
                    });
                Some(if reduce_motion {
                    layer.into_any_element()
                } else {
                    div()
                        .absolute()
                        .inset_0()
                        .child(layer)
                        .with_animation(
                            ("photo-viewer-frame", key.message.id as u64),
                            Animation::new(crate::theme::anim_duration(crate::theme::ANIM_FAST_MS))
                                .with_easing(crate::theme::ease_out_cubic),
                            |el, p| el.opacity(0.35 + 0.65 * p),
                        )
                        .into_any_element()
                })
            }
            _ => None,
        };
        let content = if !available {
            Some(
                div()
                    .text_color(crate::theme::media_view_foreground())
                    .child("This photo is no longer available.")
                    .into_any_element(),
            )
        } else {
            match &view.image {
                Some(Ok(_)) => None,
                Some(Err(error)) => Some(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .text_color(crate::theme::media_view_foreground())
                        .child(error.clone())
                        .child({
                            let owner = owner.clone();
                            Button::new("retry-photo")
                                .primary()
                                .label("Retry")
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    let _ = owner.update(cx, |app, cx| {
                                        app.select_viewed_photo(key, window);
                                        cx.notify();
                                    });
                                })
                        })
                        .into_any_element(),
                ),
                None => Some(if let Some(Some(image)) = self.photos.previews.get(&key) {
                    img(image.clone())
                        .max_w_full()
                        .max_h_full()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element()
                } else {
                    Spinner::new().color(white()).into_any_element()
                }),
            }
        };

        let active_download = self
            .active_download
            .as_ref()
            .filter(|download| download.target == key.message);

        Some(
            div()
                .id("photo-media-viewer")
                .occlude()
                .track_focus(&self.photo_viewer_focus)
                .key_context("PhoenixgramPhotoViewer")
                .on_action(cx.listener(|app, _: &ClosePhotoViewer, window, cx| {
                    app.close_photo_viewer(window, cx);
                }))
                .on_action(
                    cx.listener(move |app, _: &PreviousPhotoViewer, window, cx| {
                        if let Some(prev) = app.adjacent_media(key.message, -1) {
                            app.show_viewer_media(prev, window, cx);
                        }
                    }),
                )
                .on_action(cx.listener(move |app, _: &NextPhotoViewer, window, cx| {
                    if let Some(next) = app.adjacent_media(key.message, 1) {
                        app.show_viewer_media(next, window, cx);
                    }
                }))
                .on_action(
                    cx.listener(|app, _: &crate::ViewerZoomIn, _, cx| app.viewer_zoom_in(cx)),
                )
                .on_action(cx.listener(|app, _: &crate::ViewerZoomOut, _, cx| {
                    app.viewer_zoom_out(cx);
                }))
                .on_action(cx.listener(|app, _: &crate::ViewerZoomReset, _, cx| {
                    app.viewer_zoom_reset(cx);
                }))
                .absolute()
                .inset_0()
                .bg(crate::theme::media_view_background())
                .text_color(crate::theme::media_view_foreground())
                // OverlayWidget::handleMouseRelease: a click anywhere that is not a
                // drag closes the viewer; dragging pans zoomed photos.
                .on_click(cx.listener(|app, _, window, cx| {
                    if app.viewer_zoom.borrow_mut().release() {
                        app.close_photo_viewer(window, cx);
                    }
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
                    app.viewer_wheel(event, key.message, window, cx);
                }))
                .child(zoomed_photo.unwrap_or_else(|| div().into_any_element()))
                // The photo fits the whole overlay; the controls float above it like
                // Telegram Desktop's OverlayWidget.
                .child(
                    div()
                        .id("photo-viewer-image-stage")
                        .absolute()
                        .inset_0()
                        .px(px(MEDIAVIEW_CONTROL_SIZE))
                        .pt(px(MEDIAVIEW_ICON_HEIGHT))
                        .pb(px(MEDIAVIEW_ICON_HEIGHT
                            + if show_album {
                                MEDIAVIEW_GROUP_HEIGHT
                            } else {
                                0.
                            }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id("photo-viewer-image")
                                .max_w_full()
                                .max_h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .children(content),
                        ),
                )
                .on_mouse_move(cx.listener(|app, event: &MouseMoveEvent, _, cx| {
                    app.activate_viewer_controls(cx);
                    app.viewer_drag(event, cx);
                }))
                .child({
                    let controls = div()
                        .id("photo-viewer-controls")
                        .absolute()
                        .inset_0()
                        .when_some(prev_media, |overlay, prev| {
                            overlay.child(self.render_viewer_nav(
                                "photo-viewer-prev",
                                crate::icons::TgIcon::MediaPrev,
                                true,
                                cx.listener(move |app, _, window, cx| {
                                    cx.stop_propagation();
                                    app.show_viewer_media(prev, window, cx);
                                }),
                            ))
                        })
                        .when_some(next_media, |overlay, next| {
                            overlay.child(self.render_viewer_nav(
                                "photo-viewer-next",
                                crate::icons::TgIcon::MediaNext,
                                false,
                                cx.listener(move |app, _, window, cx| {
                                    cx.stop_propagation();
                                    app.show_viewer_media(next, window, cx);
                                }),
                            ))
                        })
                        // mediaviewTitle: transparent 44 x 32 minimize, maximize or restore,
                        // and close buttons drawn over the viewer. Close dismisses the viewer.
                        .child(
                            div()
                                .id("photo-viewer-title")
                                .absolute()
                                .top_0()
                                .right_0()
                                .flex()
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(
                                    viewer_title_button(
                                        "photo-viewer-minimize",
                                        crate::icons::TgIcon::ViewerMinimize,
                                    )
                                    .window_control_area(WindowControlArea::Min),
                                )
                                .child(
                                    viewer_title_button(
                                        "photo-viewer-maximize",
                                        if maximized {
                                            crate::icons::TgIcon::ViewerRestore
                                        } else {
                                            crate::icons::TgIcon::ViewerMaximize
                                        },
                                    )
                                    .window_control_area(WindowControlArea::Max),
                                )
                                .child(
                                    viewer_title_button(
                                        "close-photo-viewer",
                                        crate::icons::TgIcon::ViewerClose,
                                    )
                                    .on_click(cx.listener(
                                        |app, _, window, cx| {
                                            cx.stop_propagation();
                                            app.close_photo_viewer(window, cx);
                                        },
                                    )),
                                ),
                        )
                        // mediaviewHeaderTop 47 / mediaviewTextTop 26 from the bottom edge,
                        // mediaviewTextLeft 14: "Photo" header, then "Name • date".
                        .child(
                            div()
                                .id("photo-viewer-header")
                                .absolute()
                                .text_color(white().opacity(MEDIAVIEW_ICON_OPACITY))
                                .left(px(MEDIAVIEW_TEXT_LEFT))
                                .bottom(px(MEDIAVIEW_TEXT_TOP - MSG_LINE_HEIGHT))
                                .flex()
                                .flex_col()
                                .gap(px(MEDIAVIEW_HEADER_TOP
                                    - MEDIAVIEW_TEXT_TOP
                                    - MSG_LINE_HEIGHT))
                                .line_height(px(MSG_LINE_HEIGHT))
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .id("photo-viewer-header-text")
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
                                                    .id("photo-viewer-name")
                                                    .max_w(px(320.))
                                                    .truncate()
                                                    .hover(|style| style.text_color(white()))
                                                    .child(name),
                                            )
                                            .child("\u{2022}")
                                        })
                                        .child(
                                            div()
                                                .id("photo-viewer-date")
                                                .hover(|style| style.text_color(white()))
                                                .child(date_text),
                                        ),
                                ),
                        )
                        .when_some(caption, |overlay, text| {
                            overlay.child(
                                div()
                                    .absolute()
                                    .left(px(caption_skip))
                                    .right(px(caption_skip))
                                    .bottom(px(MEDIAVIEW_CAPTION_MARGIN
                                        + if show_album {
                                            MEDIAVIEW_GROUP_HEIGHT
                                        } else {
                                            0.
                                        }))
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .id("photo-viewer-caption")
                                            .max_w_full()
                                            .rounded(px(6.))
                                            .bg(rgba(0x11_11_11_80))
                                            .px(px(11.))
                                            .py(px(6.))
                                            .line_height(px(MSG_LINE_HEIGHT))
                                            .text_color(white())
                                            .on_click(|_, _, cx| cx.stop_propagation())
                                            .child(text),
                                    ),
                            )
                        })
                        .when(show_album, |overlay| {
                            overlay.child(
                                div()
                                    .absolute()
                                    .left(px(caption_skip))
                                    .right(px(caption_skip))
                                    .bottom_0()
                                    .h(px(MEDIAVIEW_GROUP_HEIGHT))
                                    .flex()
                                    .justify_center()
                                    .items_center()
                                    .child(
                                        div()
                                            .id("photo-album-strip")
                                            .max_w_full()
                                            .flex()
                                            .items_center()
                                            .gap(px(3.))
                                            .overflow_x_scroll()
                                            .on_click(|_, _, cx| cx.stop_propagation())
                                            .children(album.into_iter().map(|(message, photo)| {
                                                self.render_photo_tile(
                                                    PhotoKey {
                                                        message,
                                                        id: photo.id,
                                                    },
                                                    photo,
                                                    owner.clone(),
                                                    true,
                                                    None,
                                                    true,
                                                    true,
                                                    cx,
                                                )
                                            })),
                                    ),
                            )
                        })
                        .when_some(active_download, |overlay, download| {
                            overlay.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .bottom(px(12.))
                                    .flex()
                                    .justify_center()
                                    .child(
                                        Button::new("cancel-photo-download")
                                            .ghost()
                                            .small()
                                            .text_color(white())
                                            .bg(rgba(0x00_00_00_3c))
                                            .label("Cancel Download")
                                            .disabled(download.cancelling)
                                            .on_click(cx.listener(move |app, _, _, cx| {
                                                cx.stop_propagation();
                                                app.cancel_download(key.message, cx)
                                            })),
                                    ),
                            )
                        })
                        // Bottom-right mediaviewIconSize (46 x 54) buttons: save, then more.
                        .when(can_share, |overlay| {
                            let menu_owner = owner.clone();
                            overlay.child(
                                div()
                                    .id("photo-viewer-actions")
                                    .absolute()
                                    .right_0()
                                    .bottom_0()
                                    .flex()
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .child(
                                        viewer_icon_button(
                                            "save-photo",
                                            crate::icons::TgIcon::MediaDownload,
                                            "Save As\u{2026}",
                                        )
                                        .disabled(
                                            self.file_picker_open || self.active_download.is_some(),
                                        )
                                        .on_click(
                                            cx.listener(move |app, _, _, cx| {
                                                cx.stop_propagation();
                                                app.save_media_as(key.message, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        viewer_icon_button(
                                            "rotate-photo",
                                            crate::icons::TgIcon::MediaRotate,
                                            "Rotate",
                                        )
                                        .on_click(
                                            cx.listener(|app, _, _, cx| {
                                                cx.stop_propagation();
                                                app.rotate_viewed_photo(cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        viewer_icon_button(
                                            "photo-viewer-more",
                                            crate::icons::TgIcon::More,
                                            "More",
                                        )
                                        .dropdown_menu_with_anchor(
                                            Anchor::BottomRight,
                                            move |menu, _, _| {
                                                let copy_owner = menu_owner.clone();
                                                let save_owner = menu_owner.clone();
                                                menu.item(
                                                    PopupMenuItem::new("Copy Image").on_click(
                                                        move |_, _, cx| {
                                                            let _ = copy_owner
                                                                .update(cx, |app, cx| {
                                                                    app.copy_photo(key, cx)
                                                                });
                                                        },
                                                    ),
                                                )
                                                .item(
                                                    PopupMenuItem::new("Save As\u{2026}").on_click(
                                                        move |_, _, cx| {
                                                            let _ =
                                                                save_owner.update(cx, |app, cx| {
                                                                    app.save_media_as(
                                                                        key.message,
                                                                        cx,
                                                                    )
                                                                });
                                                        },
                                                    ),
                                                )
                                            },
                                        ),
                                    ),
                            )
                        });
                    let shown = self.photos.controls_shown;
                    let (from, to, duration) = if shown {
                        (0., 1., MEDIAVIEW_SHOW_MS)
                    } else {
                        (1., 0., MEDIAVIEW_HIDE_MS)
                    };
                    if reduce_motion || self.photos.controls_seq == 0 {
                        controls.opacity(to).into_any_element()
                    } else {
                        controls
                            .with_animation(
                                ("photo-viewer-controls", self.photos.controls_seq),
                                Animation::new(crate::theme::anim_duration(duration)),
                                move |el, p| el.opacity(from + (to - from) * p),
                            )
                            .into_any_element()
                    }
                })
                .map(|overlay| {
                    if reduce_motion {
                        overlay.into_any_element()
                    } else {
                        overlay
                            .with_animation(
                                ("photo-viewer-open", self.photos.open_seq),
                                Animation::new(crate::theme::anim_duration(
                                    crate::theme::ANIM_BOX_MS,
                                ))
                                .with_easing(crate::theme::ease_out_cubic),
                                |el, p| el.opacity(p),
                            )
                            .into_any_element()
                    }
                }),
        )
    }

    /// mediaviewControlSize (90 px) side zones between mediaviewHeaderTop insets,
    /// with the arrow on a 36 px mediaviewControlBg circle.
    pub(crate) fn render_viewer_nav(
        &self,
        id: &'static str,
        icon: crate::icons::TgIcon,
        left: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .group(id)
            .absolute()
            .top(px(MEDIAVIEW_HEADER_TOP))
            .bottom(px(MEDIAVIEW_HEADER_TOP))
            .when(left, |zone| zone.left_0())
            .when(!left, |zone| zone.right_0())
            .w(px(MEDIAVIEW_CONTROL_SIZE))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .on_click(on_click)
            .child(
                div()
                    .size(px(MEDIAVIEW_ICON_OVER))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .group_hover(id, |style| {
                        style.bg(black().opacity(MEDIAVIEW_OVER_BACKGROUND))
                    })
                    .child(viewer_fade_icon(id, icon)),
            )
    }

    pub(crate) fn photo_is_revealed(&self, key: PhotoKey) -> bool {
        self.chats
            .photo_at(key)
            .is_some_and(|photo| self.photos.is_revealed(key, photo))
    }

    /// Closes the photo without moving focus, when the gallery moves to a video.
    pub(crate) fn leave_photo_viewer(&mut self, window: &mut Window) {
        self.clear_viewed_photo(window);
    }

    fn clear_viewed_photo(&mut self, window: &mut Window) {
        if let Some(view) = self.photos.view.take()
            && let Some(Ok(image)) = view.image
        {
            let _ = window.drop_image(image);
        }
    }

    fn select_viewed_photo(&mut self, key: PhotoKey, window: &mut Window) {
        if !self
            .chats
            .photo_at(key)
            .is_some_and(|photo| self.photos.is_revealed(key, photo))
        {
            return;
        }
        self.clear_viewed_photo(window);
        let request = self.photos.request(key, PhotoPurpose::View);
        self.photos.view = Some(ViewedPhoto {
            request,
            image: None,
            rotation: 0,
            rotated: None,
        });
        self.send(Request::LoadPhoto(request));
        if !self.photos.positions.contains_key(&key.message)
            && self.photos.position_pending.insert(key.message)
        {
            self.send(Request::PhotoIndex(key.message));
        }
        window.refresh();
    }

    pub(crate) fn photos_controls_shown(&self) -> bool {
        self.photos.controls_shown
    }

    pub(crate) fn photos_controls_seq(&self) -> u64 {
        self.photos.controls_seq
    }

    /// Hides the viewer controls and stops their timer when a viewer closes.
    pub(crate) fn photos_controls_reset(&mut self) {
        self.photos.controls_shown = false;
        self.photos.controls_deadline = None;
        self.photos.controls_timer = None;
    }

    /// `OverlayWidget::activateControls`: show the controls and hide them again
    /// after mediaviewWaitHide without pointer movement.
    pub(crate) fn activate_viewer_controls(&mut self, cx: &mut Context<Self>) {
        if self.photos.view.is_none() && self.video_view.is_none() {
            return;
        }
        self.photos.controls_deadline = Some(std::time::Instant::now() + MEDIAVIEW_WAIT_HIDE);
        if !self.photos.controls_shown {
            self.photos.controls_shown = true;
            self.photos.controls_seq = self.photos.controls_seq.wrapping_add(1);
            cx.notify();
        }
        if self.photos.controls_timer.is_none() {
            self.schedule_viewer_controls_hide(cx);
        }
    }

    fn schedule_viewer_controls_hide(&mut self, cx: &mut Context<Self>) {
        let Some(deadline) = self.photos.controls_deadline else {
            return;
        };
        self.photos.controls_timer = Some(cx.spawn(async move |entity, cx| {
            cx.background_executor()
                .timer(deadline.saturating_duration_since(std::time::Instant::now()))
                .await;
            let _ = entity.update(cx, |app, cx| {
                app.photos.controls_timer = None;
                if (app.photos.view.is_none() && app.video_view.is_none())
                    || !app.photos.controls_shown
                {
                    return;
                }
                if app
                    .photos
                    .controls_deadline
                    .is_some_and(|deadline| std::time::Instant::now() < deadline)
                {
                    app.schedule_viewer_controls_hide(cx);
                } else {
                    app.photos.controls_shown = false;
                    app.photos.controls_seq = app.photos.controls_seq.wrapping_add(1);
                    cx.notify();
                }
            });
        }));
    }

    pub(crate) fn photo_index_loaded(
        &mut self,
        target: crate::session::MessageKey,
        position: Option<(i32, i32)>,
    ) -> bool {
        self.photos.position_pending.remove(&target);
        let Some(position) = position else {
            return false;
        };
        self.photos.positions.insert(target, position);
        self.photos
            .view
            .as_ref()
            .is_some_and(|view| view.request.key.message == target)
    }

    fn rotate_viewed_photo(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.photos.view.as_mut() else {
            return;
        };
        let Some(Ok(image)) = &view.image else {
            return;
        };
        view.rotation = (view.rotation + 1) % 4;
        view.rotated = if view.rotation == 0 {
            None
        } else {
            rotate_render_image(image, view.rotation)
        };
        cx.notify();
    }

    pub(crate) fn copy_photo(&mut self, key: PhotoKey, cx: &mut Context<Self>) {
        if !self
            .chats
            .shareable_photo(key)
            .is_some_and(|photo| self.photos.is_revealed(key, photo))
        {
            return;
        }
        self.pending_private_copy = None;
        let request = self.photos.request(key, PhotoPurpose::Copy);
        self.photos.copy = Some(request);
        self.send(Request::LoadPhoto(request));
        cx.notify();
    }

    fn matches_photo_request(&self, request: PhotoRequest) -> bool {
        match request.purpose {
            PhotoPurpose::Preview => self.photos.pending.contains(&request.key),
            PhotoPurpose::View => self
                .photos
                .view
                .as_ref()
                .is_some_and(|view| view.request == request),
            PhotoPurpose::Copy => self.photos.copy == Some(request),
        }
    }

    pub(crate) fn photo_loaded(
        &mut self,
        request: PhotoRequest,
        bytes: Result<Vec<u8>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.matches_photo_request(request) {
            return;
        }
        let renderer = cx.svg_renderer();
        let scale = window.scale_factor().clamp(1.0, 4.0);
        let max_side = (request.purpose == PhotoPurpose::Preview)
            .then(|| (PHOTO_MAX_SIDE * scale).ceil() as u32);
        let decode = cx.background_spawn(async move {
            let bytes = bytes?;
            if request.purpose == PhotoPurpose::Copy {
                let image = Image::from_bytes(ImageFormat::Jpeg, bytes);
                let rendered = image
                    .to_image_data(renderer)
                    .map_err(|error| error.to_string())?;
                Ok((Some(image), rendered))
            } else {
                let rendered = decode_render_image(&bytes, max_side)?;
                Ok((None, rendered))
            }
        });
        cx.spawn_in(window, async move |owner, cx| {
            let image = decode.await;
            let _ = owner.update_in(cx, |app, window, cx| {
                if !app.matches_photo_request(request) {
                    return;
                }
                let key = request.key;
                let visible = app.authorization == Authorization::Ready
                    && app
                        .chats
                        .photo_at(key)
                        .is_some_and(|photo| app.photos.is_revealed(key, photo));
                match request.purpose {
                    PhotoPurpose::Preview => {
                        app.photos.pending.remove(&key);
                        if visible {
                            if app.photos.previews.len() == PREVIEW_LIMIT
                                && let Some(old) = app.photos.preview_order.pop_front()
                                && let Some(Some(image)) = app.photos.previews.remove(&old)
                            {
                                let _ = window.drop_image(image);
                            }
                            app.photos.preview_order.push_back(key);
                            if image.is_ok() {
                                app.photos.fresh_previews.mark(key);
                            }
                            app.photos
                                .previews
                                .insert(key, image.ok().map(|(_, image)| image));
                        }
                    }
                    PhotoPurpose::View => {
                        if let Some(view) = &mut app.photos.view {
                            view.image = Some(if visible {
                                image.map(|(_, image)| image)
                            } else {
                                Err("This photo is no longer available.".into())
                            });
                        }
                    }
                    PhotoPurpose::Copy => {
                        app.photos.cancel_copy();
                        match image {
                            Ok((Some(image), _))
                                if visible && app.chats.shareable_photo(key).is_some() =>
                            {
                                cx.write_to_clipboard(ClipboardItem::new_image(&image));
                            }
                            Err(error) if visible => {
                                app.error = Some(format!("Could not copy image. {error}"));
                            }
                            _ => {}
                        }
                    }
                }
                cx.notify();
                window.refresh();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_render_image, rotate_render_image};

    #[test]
    fn media_viewer_rotation_turns_counter_clockwise_and_swaps_dimensions() {
        let source = image::RgbaImage::from_fn(4, 2, |x, _| {
            if x == 0 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 0, 255])
            }
        });
        let render = gpui_kit::RenderImage::new([image::Frame::new(source)]);
        let turned = rotate_render_image(&render, 1).unwrap();
        assert_eq!(
            turned.size(0),
            gpui_kit::size(gpui_kit::DevicePixels(2), gpui_kit::DevicePixels(4))
        );
        // The left column becomes the bottom row after a counter-clockwise turn.
        let bytes = turned.as_bytes(0).unwrap();
        let bottom_left = (3 * 2) * 4;
        assert_eq!(bytes[bottom_left], 255);
        let back = rotate_render_image(&render, 4).unwrap();
        assert_eq!(back.size(0), render.size(0));
    }

    #[test]
    fn decode_render_image_uses_smooth_lanczos_downscale() {
        let checkerboard = image::RgbaImage::from_fn(200, 200, |x, y| {
            if (x / 10 + y / 10) % 2 == 0 {
                image::Rgba([0, 0, 0, 255])
            } else {
                image::Rgba([255, 255, 255, 255])
            }
        });
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(checkerboard)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let rendered = decode_render_image(&png, Some(46)).unwrap();
        assert_eq!(
            rendered.size(0),
            gpui_kit::size(gpui_kit::DevicePixels(46), gpui_kit::DevicePixels(46))
        );
    }
}
