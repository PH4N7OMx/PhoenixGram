//! The Emoji tab of Telegram Desktop's tabbed panel (`chat_helpers/emoji_list_widget.cpp`,
//! `chat_helpers/chat_helpers.style`): recent emoji, seven category sections with
//! semibold headers, the category footer, and the skin tone picker.

use std::collections::HashMap;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, WeakEntity, Window, div, px, uniform_list,
};

use crate::{
    Phoenixgram,
    emoji::{self, EmojiIndex},
    icons::{self, TgIcon},
    theme::RecentEmoji,
};

/// `defaultEmojiPan.desiredSize`: 37 px cells, `verticalSizeSub` trims 1 px top and bottom.
const CELL_WIDTH: f32 = 37.;
const CELL_HEIGHT: f32 = 35.;
/// `emojiPanArea`, the hover rectangle centered in each cell.
const AREA_WIDTH: f32 = 34.;
const AREA_HEIGHT: f32 = 32.;
const AREA_RADIUS: f32 = 6.;
const COLUMNS: usize = 9;
/// `defaultEmojiPan.padding.left` minus `margin.left` plus the centering remainder.
const ROWS_LEFT: f32 = 4.;
/// `defaultEmojiPan.headerLeft - margin.left` and `headerTop`.
const HEADER_LEFT: f32 = 7.;
const HEADER_TOP: f32 = 10.;
/// `defaultEmojiPan.footer`, `iconWidth`, and `iconArea`.
const FOOTER_HEIGHT: f32 = 36.;
const FOOTER_ICON_WIDTH: f32 = 30.;
const FOOTER_ICON_AREA: f32 = 28.;
/// `emojiColorsPadding`.
const TONES_PADDING: f32 = 8.;

/// `Ui::Emoji::GetDefaultRecent()`.
const DEFAULT_RECENT: [&str; 34] = [
    "😂", "😘", "❤", "😍", "😊", "😁", "👍", "☺", "😔", "😄", "😭", "💋", "😒", "😳", "😜", "🙈",
    "😉", "😃", "😢", "😝", "😱", "😡", "😏", "😞", "😅", "😚", "🙊", "😌", "😀", "😋", "😆", "👌",
    "😐", "😕",
];

/// `lng_emoji_category1` ... `lng_emoji_category7`; the recent section has no header.
const SECTION_TITLES: [&str; 7] = [
    "Emoji & People",
    "Nature",
    "Food & Drink",
    "Activity",
    "Travel & Places",
    "Objects",
    "Symbols & Flags",
];
const SECTION_ICONS: [TgIcon; 8] = [
    TgIcon::EmojiRecent,
    TgIcon::EmojiPeople,
    TgIcon::EmojiNature,
    TgIcon::EmojiFood,
    TgIcon::EmojiActivity,
    TgIcon::EmojiTravel,
    TgIcon::EmojiObjects,
    TgIcon::EmojiSymbols,
];

#[derive(Default)]
pub(crate) struct EmojiPanel {
    pub scroll: UniformListScrollHandle,
    pub recent: Vec<RecentEmoji>,
    pub variants: HashMap<String, String>,
    /// The base emoji whose skin tone picker is open.
    pub tones_for: Option<EmojiIndex>,
}

#[derive(Clone)]
enum Row {
    Header(usize),
    Cells(Vec<(EmojiIndex, EmojiIndex)>),
}

impl EmojiPanel {
    pub(crate) fn new(recent: Vec<RecentEmoji>, variants: HashMap<String, String>) -> Self {
        Self {
            recent,
            variants,
            ..Self::default()
        }
    }

    /// `Core::Settings::incrementRecentEmoji`: bump the rating, keep the list sorted by
    /// rating, halve all ratings past 0x8000, and cap the list at the recent limit.
    pub(crate) fn increment_recent(&mut self, text: &str) {
        if self.recent.is_empty() {
            self.recent = DEFAULT_RECENT
                .iter()
                .map(|emoji| RecentEmoji {
                    emoji: (*emoji).to_owned(),
                    rating: 1,
                })
                .collect();
        }
        let key = emoji::find_index(text);
        let position = self.recent.iter().position(|entry| {
            entry.emoji == text || (key.is_some() && emoji::find_index(&entry.emoji) == key)
        });
        let mut index = match position {
            Some(index) => {
                self.recent[index].rating += 1;
                if self.recent[index].rating > 0x8000 {
                    for entry in &mut self.recent {
                        entry.rating = (entry.rating / 2).max(1);
                    }
                }
                index
            }
            None => {
                self.recent.push(RecentEmoji {
                    emoji: text.to_owned(),
                    rating: 1,
                });
                self.recent.len() - 1
            }
        };
        while index > 0 && self.recent[index - 1].rating <= self.recent[index].rating {
            self.recent.swap(index - 1, index);
            index -= 1;
        }
        self.recent.truncate(emoji::RECENT_EMOJI_LIMIT);
    }

    /// `Core::Settings::recentEmoji()`, which falls back to the default list.
    pub(crate) fn recent_texts(&self) -> Vec<&str> {
        if self.recent.is_empty() {
            DEFAULT_RECENT.to_vec()
        } else {
            self.recent
                .iter()
                .map(|entry| entry.emoji.as_str())
                .collect()
        }
    }

    pub(crate) fn recent_indices(&self) -> Vec<EmojiIndex> {
        let mut seen = std::collections::HashSet::new();
        self.recent_texts()
            .into_iter()
            .filter_map(emoji::find_index)
            .filter(|index| seen.insert(*index))
            .collect()
    }

    /// The tile shown for a base emoji: its remembered skin tone, if any.
    fn shown(&self, base: EmojiIndex) -> EmojiIndex {
        if !emoji::has_skin_tones(base) {
            return base;
        }
        self.variants
            .get(emoji::text(base))
            .and_then(|variant| emoji::find_index(variant))
            .unwrap_or(base)
    }

    fn rows(&self) -> (Vec<Row>, [usize; 8]) {
        let mut rows = Vec::new();
        let mut starts = [0; 8];
        let push_cells = |rows: &mut Vec<Row>, list: Vec<(EmojiIndex, EmojiIndex)>| {
            for chunk in list.chunks(COLUMNS) {
                rows.push(Row::Cells(chunk.to_vec()));
            }
        };
        starts[0] = 0;
        push_cells(
            &mut rows,
            self.recent_indices()
                .into_iter()
                .map(|index| (index, index))
                .collect(),
        );
        for (section, category) in emoji::categories().iter().enumerate().take(7) {
            starts[section + 1] = rows.len();
            rows.push(Row::Header(section));
            push_cells(
                &mut rows,
                category
                    .emoji
                    .iter()
                    .map(|&base| (base, self.shown(base)))
                    .collect(),
            );
        }
        (rows, starts)
    }
}

impl Phoenixgram {
    pub(crate) fn pick_emoji(
        &mut self,
        base: EmojiIndex,
        shown: EmojiIndex,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if shown != base && emoji::has_skin_tones(base) {
            self.emoji_panel
                .variants
                .insert(emoji::text(base).to_owned(), emoji::text(shown).to_owned());
        }
        self.emoji_panel.tones_for = None;
        self.insert_emoji(emoji::text(shown), window, cx);
    }

    pub(crate) fn render_emoji_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let (rows, starts) = self.emoji_panel.rows();
        let scroll = self.emoji_panel.scroll.clone();
        let top_row = {
            let state = scroll.0.borrow();
            state.deferred_scroll_to_item.as_ref().map_or_else(
                || (-f32::from(state.base_handle.offset().y) / CELL_HEIGHT + 0.5) as usize,
                |deferred| deferred.item_index,
            )
        };
        let active = starts
            .iter()
            .rposition(|&start| start <= top_row)
            .unwrap_or(0);
        let owner = cx.weak_entity();
        let list_owner = owner.clone();
        let list = uniform_list("emoji-panel-list", rows.len(), move |range, _, _| {
            rows[range]
                .iter()
                .map(|row| render_row(row, &list_owner))
                .collect()
        })
        .track_scroll(&scroll)
        .flex_1()
        .min_h_0();

        let footer = div()
            .h(px(FOOTER_HEIGHT))
            .flex_shrink_0()
            .bg(crate::theme::emoji_pan_categories())
            .flex()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .children(SECTION_ICONS.iter().enumerate().map(|(section, icon)| {
                let selected = section == active;
                let scroll = scroll.clone();
                let start = starts[section];
                div()
                    .id(("emoji-category", section))
                    .w(px(FOOTER_ICON_WIDTH))
                    .h(px(FOOTER_ICON_AREA))
                    .rounded(px(FOOTER_ICON_AREA / 2.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |icon| icon.bg(crate::theme::window_hover()))
                    .child(icons::render(
                        *icon,
                        if selected {
                            crate::theme::emoji_icon_fg_active()
                        } else {
                            crate::theme::emoji_icon_fg()
                        },
                    ))
                    .on_click(move |_, window, _| {
                        scroll.scroll_to_item_strict(start, ScrollStrategy::Top);
                        window.refresh();
                    })
            }));

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(list)
            .child(footer)
            .when_some(self.emoji_panel.tones_for, |panel, base| {
                panel.child(render_tones(base, &owner))
            })
            .into_any_element()
    }
}

fn render_row(row: &Row, owner: &WeakEntity<Phoenixgram>) -> AnyElement {
    match row {
        Row::Header(section) => div()
            .h(px(CELL_HEIGHT))
            .pl(px(HEADER_LEFT))
            .pt(px(HEADER_TOP))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(crate::theme::window_subtext())
            .child(SECTION_TITLES[*section])
            .into_any_element(),
        Row::Cells(cells) => div()
            .h(px(CELL_HEIGHT))
            .pl(px(ROWS_LEFT))
            .flex()
            .children(cells.iter().map(|&(base, shown)| {
                let click_owner = owner.clone();
                let tones_owner = owner.clone();
                div()
                    .id(SharedString::from(format!("emoji-cell-{base}-{shown}")))
                    .w(px(CELL_WIDTH))
                    .h(px(CELL_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(AREA_WIDTH))
                            .h(px(AREA_HEIGHT))
                            .rounded(px(AREA_RADIUS))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|area| area.bg(crate::theme::window_hover()))
                            .child(emoji::image(shown, emoji::PANEL_EMOJI_SIZE)),
                    )
                    .on_click(move |_, window, cx| {
                        let _ = click_owner.update(cx, |app, cx| {
                            app.pick_emoji(base, shown, window, cx);
                        });
                    })
                    .when(emoji::has_skin_tones(base), |cell| {
                        cell.on_mouse_down(MouseButton::Right, move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = tones_owner.update(cx, |app, cx| {
                                app.emoji_panel.tones_for = Some(base);
                                cx.notify();
                            });
                        })
                    })
            }))
            .into_any_element(),
    }
}

/// `EmojiColorPicker`: the base emoji, a separator, and five skin tones.
fn render_tones(base: EmojiIndex, owner: &WeakEntity<Phoenixgram>) -> AnyElement {
    let dismiss_owner = owner.clone();
    let cell = |shown: EmojiIndex, owner: WeakEntity<Phoenixgram>| {
        div()
            .id(("emoji-tone", usize::from(shown)))
            .w(px(CELL_WIDTH))
            .h(px(CELL_HEIGHT))
            .rounded(px(AREA_RADIUS))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .hover(|area| area.bg(crate::theme::window_hover()))
            .child(emoji::image(shown, emoji::PANEL_EMOJI_SIZE))
            .on_click(move |_, window, cx: &mut App| {
                let _ = owner.update(cx, |app, cx| app.pick_emoji(base, shown, window, cx));
            })
    };
    div()
        .id("emoji-tones-scrim")
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .justify_center()
        .pt(px(40.))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            let _ = dismiss_owner.update(cx, |app, cx| {
                app.emoji_panel.tones_for = None;
                cx.notify();
            });
        })
        .child(
            div()
                .id("emoji-tones")
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .h(px(CELL_HEIGHT + 2. * TONES_PADDING))
                .p(px(TONES_PADDING))
                .rounded(px(8.))
                .bg(crate::theme::window_bg())
                .shadow_md()
                .flex()
                .items_center()
                .child(cell(base, owner.clone()))
                .child(
                    div()
                        .w(px(1.))
                        .h_full()
                        .mx(px(TONES_PADDING / 2.))
                        .bg(crate::theme::border_color()),
                )
                .children((1..=5).map(|tone| cell(base + tone, owner.clone()))),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::EmojiPanel;

    #[test]
    fn recent_emoji_follow_telegram_rating_order() {
        let mut panel = EmojiPanel::default();
        panel.increment_recent("🔥");
        assert_eq!(panel.recent[0].emoji, "🔥");
        assert_eq!(panel.recent.len(), 35);
        panel.increment_recent("😂");
        panel.increment_recent("😂");
        assert_eq!(panel.recent[0].emoji, "😂");
        assert_eq!(panel.recent[0].rating, 3);
        for _ in 0..100 {
            panel.increment_recent("x");
        }
        assert!(panel.recent.len() <= crate::emoji::RECENT_EMOJI_LIMIT);
        assert_eq!(panel.recent[0].emoji, "x");
    }

    #[test]
    fn panel_has_recent_and_seven_sections() {
        let panel = EmojiPanel::default();
        let (rows, starts) = panel.rows();
        assert_eq!(starts[0], 0);
        assert!(starts.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(rows.len() > starts[7]);
    }
}
