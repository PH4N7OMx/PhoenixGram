use std::collections::HashSet;

use crate::session::{MessageKey, MessageSearchPage, MessageSearchResult, PageState, Request};

#[derive(Default)]
pub(crate) struct PinnedMessages {
    chat: Option<i64>,
    generation: u64,
    before: i32,
    items: Vec<MessageSearchResult>,
    removed: HashSet<i64>,
    deleted: HashSet<i64>,
    total: usize,
    state: PageState,
}

impl PinnedMessages {
    pub(crate) fn select(&mut self, chat: i64) {
        *self = Self {
            chat: Some(chat),
            generation: self.generation + 1,
            ..Self::default()
        };
    }

    pub(crate) fn refresh(&mut self) {
        self.generation += 1;
        self.before = 0;
        self.state = PageState::Available;
    }

    pub(crate) fn remove(&mut self, ids: &[i64]) -> bool {
        self.removed.extend(ids.iter().copied());
        let previous = self.items.len();
        self.items.retain(|item| !ids.contains(&item.key.id));
        self.total = self.total.saturating_sub(previous - self.items.len());
        previous != self.items.len()
    }

    pub(crate) fn restore(&mut self, ids: &[i64]) {
        for id in ids {
            self.removed.remove(id);
        }
    }

    pub(crate) fn delete(&mut self, ids: &[i64]) -> bool {
        self.deleted.extend(ids.iter().copied());
        self.remove(ids)
    }

    pub(crate) fn clear(&mut self) {
        self.removed
            .extend(self.items.iter().map(|item| item.key.id));
        self.items.clear();
        self.total = 0;
    }

    pub(crate) fn begin(&mut self) -> Option<Request> {
        let chat = self.chat?;
        if matches!(self.state, PageState::Complete | PageState::Loading) {
            return None;
        }
        self.state = PageState::Loading;
        Some(Request::PinnedMessages {
            generation: self.generation,
            chat,
            before: self.before,
        })
    }

    pub(crate) fn items(&self) -> &[MessageSearchResult] {
        &self.items
    }

    pub(crate) fn by_key(&self, target: MessageKey) -> Option<&MessageSearchResult> {
        self.items
            .binary_search_by_key(&std::cmp::Reverse(target.id), |item| {
                std::cmp::Reverse(item.key.id)
            })
            .ok()
            .and_then(|index| self.items.get(index))
            .filter(|item| item.key == target)
    }

    pub(crate) fn total(&self) -> usize {
        if self.state == PageState::Complete {
            self.items.len()
        } else {
            self.total.max(self.items.len())
        }
    }

    pub(crate) fn state(&self) -> PageState {
        self.state
    }

    pub(crate) fn apply(
        &mut self,
        generation: u64,
        before: i32,
        page: Result<MessageSearchPage, ()>,
    ) -> bool {
        if generation != self.generation
            || before != self.before
            || self.state != PageState::Loading
        {
            return false;
        }
        let Ok(page) = page else {
            self.state = PageState::Failed;
            return true;
        };
        if before == 0 {
            self.items.clear();
        }
        self.total = page.total;
        self.items.extend(page.results.into_iter().filter(|item| {
            Some(item.key.chat) == self.chat
                && !self.removed.contains(&item.key.id)
                && !self.deleted.contains(&item.key.id)
                && (before == 0 || item.key.id < i64::from(before))
        }));
        self.items
            .sort_unstable_by_key(|item| std::cmp::Reverse(item.key.id));
        self.items.dedup_by_key(|item| item.key);
        if let Some(next) = page
            .next_before
            .filter(|&next| next > 0 && (before == 0 || next < before))
        {
            self.before = next;
            self.state = PageState::Available;
        } else {
            self.state = PageState::Complete;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(chat: i64, ids: &[i64], next_before: Option<i32>) -> MessageSearchPage {
        MessageSearchPage {
            results: ids
                .iter()
                .map(|&id| MessageSearchResult {
                    key: MessageKey { chat, id },
                    preview: String::new(),
                    sender: None,
                    date: 0,
                })
                .collect(),
            total: ids.len(),
            next_before,
        }
    }

    #[test]
    fn refreshing_pins_rejects_an_old_page_and_replaces_the_banner() {
        let mut pins = PinnedMessages::default();
        pins.select(4);
        assert!(pins.begin().is_some());
        let first = pins.generation;
        assert!(pins.apply(first, 0, Ok(page(4, &[4, 9], Some(4)))));
        assert_eq!(pins.items()[0].key.id, 9);
        assert!(matches!(
            pins.begin(),
            Some(Request::PinnedMessages { before: 4, .. })
        ));
        assert!(pins.remove(&[9]));
        pins.refresh();
        assert!(pins.begin().is_some());
        assert!(!pins.apply(first, 4, Ok(page(4, &[3], None))));
        assert!(pins.apply(pins.generation, 0, Ok(page(4, &[9, 5, 4], None))));
        assert_eq!(
            pins.items()
                .iter()
                .map(|item| item.key.id)
                .collect::<Vec<_>>(),
            [5, 4]
        );
    }

    #[test]
    fn a_late_pin_event_cannot_restore_a_deleted_message() {
        let mut pins = PinnedMessages::default();
        pins.select(4);
        pins.begin().unwrap();
        pins.delete(&[9]);
        pins.restore(&[9]);
        let mut response = page(4, &[9, 8], None);
        response.results.push(MessageSearchResult {
            key: MessageKey { chat: 5, id: 8 },
            preview: String::new(),
            sender: None,
            date: 0,
        });
        assert!(pins.apply(pins.generation, 0, Ok(response)));
        assert_eq!(pins.items().len(), 1);
        assert!(pins.by_key(MessageKey { chat: 4, id: 8 }).is_some());
        assert!(pins.by_key(MessageKey { chat: 5, id: 8 }).is_none());
    }
}
