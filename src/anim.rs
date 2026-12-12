//! Short, shared appearance animations. Durations follow Telegram Desktop's style
//! values (`fadeWrapDuration`, `dialogsOnlineBadgeDuration`, `historyComposeField`
//! bar animations) and stay at or below 200 ms. Every helper is a no-op when the
//! system asks for reduced motion.

use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, ElementId, Hsla, IntoElement, ParentElement as _,
    Styled as _, div, px,
};

static REDUCE_MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Mirrors `App::reduce_motion` for render helpers without an `App` handle. The
/// root view refreshes it every frame.
pub(crate) fn set_reduce_motion(reduce: bool) {
    REDUCE_MOTION.store(reduce, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn reduce_motion() -> bool {
    REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed)
}

/// Items that appeared within this window still play their entrance animation.
const FRESH_WINDOW: Duration = Duration::from_millis(400);
/// `st::fadeWrapDuration`.
pub(crate) const APPEAR_MS: u64 = 180;
/// `st::historyComposeField` reply/edit bar and online badge animations.
pub(crate) const FAST_MS: u64 = 150;

/// Remembers when keyed items appeared so their entrance animation plays once.
pub(crate) struct Fresh<K> {
    since: HashMap<K, Instant>,
}

impl<K> Default for Fresh<K> {
    fn default() -> Self {
        Self {
            since: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash + Copy> Fresh<K> {
    pub(crate) fn mark(&mut self, key: K) {
        let now = Instant::now();
        self.since
            .retain(|_, since| now.duration_since(*since) < FRESH_WINDOW * 4);
        self.since.insert(key, now);
    }

    pub(crate) fn since(&self, key: &K) -> Option<Instant> {
        self.since
            .get(key)
            .copied()
            .filter(|since| since.elapsed() < FRESH_WINDOW)
    }
}

/// Fades an element in (and lifts it by `rise` pixels) when it appeared recently.
pub(crate) fn appear(
    element: AnyElement,
    id: impl Into<ElementId>,
    since: Option<Instant>,
    rise: f32,
    duration_ms: u64,
    reduce_motion: bool,
) -> AnyElement {
    if reduce_motion || since.is_none() {
        return element;
    }
    div()
        .relative()
        .size_full()
        .child(element)
        .with_animation(
            id,
            Animation::new(crate::theme::anim_duration(duration_ms))
                .with_easing(crate::theme::ease_out_cubic),
            move |el, p| el.opacity(p).top(px(rise * (1. - p))),
        )
        .into_any_element()
}

/// Plays an entrance animation every time `id` changes (for example the selected
/// chat or an opened panel), fading in and sliding by (`dx`, `dy`) pixels.
pub(crate) fn enter(
    element: impl IntoElement,
    id: impl Into<ElementId>,
    dx: f32,
    dy: f32,
    duration_ms: u64,
    reduce_motion: bool,
) -> AnyElement {
    let element = element.into_any_element();
    if reduce_motion {
        return element;
    }
    div()
        .relative()
        .w_full()
        .child(element)
        .with_animation(
            id,
            Animation::new(crate::theme::anim_duration(duration_ms))
                .with_easing(crate::theme::ease_out_cubic),
            move |el, p| el.opacity(p).left(px(dx * (1. - p))).top(px(dy * (1. - p))),
        )
        .into_any_element()
}

/// Telegram Desktop's send action animation: the label followed by three dots
/// that pulse in sequence.
pub(crate) fn typing_label(
    label: &str,
    color: Hsla,
    id: impl Into<ElementId>,
    reduce_motion: bool,
) -> AnyElement {
    let text = label.trim_end_matches(['…', '.']).to_owned();
    if reduce_motion {
        return div()
            .text_color(color)
            .child(format!("{text}…"))
            .into_any_element();
    }
    div()
        .flex()
        .min_w_0()
        .text_color(color)
        .child(div().min_w_0().truncate().child(text))
        .child(div().flex().flex_shrink_0().with_animation(
            id,
            Animation::new(Duration::from_millis(1200)).repeat(),
            move |el, t| {
                el.children((0..3).map(|index| {
                    let phase = (t * 3. - index as f32).rem_euclid(3.);
                    let opacity = if phase < 1. {
                        0.35 + 0.65 * (1. - (phase * 2. - 1.).abs())
                    } else {
                        0.35
                    };
                    div().opacity(opacity).child(".")
                }))
            },
        ))
        .into_any_element()
}
