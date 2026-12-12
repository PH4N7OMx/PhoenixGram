use std::{collections::HashSet, ops::Range};

use crate::session::{
    Chats, GlobalSearchCursor, GlobalSearchPage, MessageKey, MessageSearchPage,
    MessageSearchResult, PageState, PeerSearchScope, Request, SearchMember, SearchMemberPage,
    is_channel_chat,
};

#[derive(Default)]
pub(crate) struct ChatSearch {
    query: String,
    generation: u64,
    remote: Option<Result<Vec<i64>, ()>>,
}

#[derive(Default)]
pub(crate) struct GlobalSearch {
    query: String,
    terms: Vec<String>,
    generation: u64,
    cursor: Option<GlobalSearchCursor>,
    pub results: Vec<MessageSearchResult>,
    pub state: PageState,
    seen: HashSet<MessageKey>,
    deleted: HashSet<(Option<i64>, i64)>,
}

impl GlobalSearch {
    pub(crate) fn reset(&mut self, query: &str) {
        *self = Self {
            query: query.trim().to_owned(),
            terms: search_terms(query),
            generation: self.generation + 1,
            ..Self::default()
        };
    }

    pub(crate) fn preview(&self, text: &str) -> (String, Vec<Range<usize>>) {
        message_preview(text, &self.terms)
    }

    pub(crate) fn begin(&mut self) -> Option<Request> {
        if self.query.is_empty() || matches!(self.state, PageState::Loading | PageState::Complete) {
            return None;
        }
        self.state = PageState::Loading;
        Some(Request::SearchGlobalMessages {
            generation: self.generation,
            query: self.query.clone(),
            cursor: self.cursor,
        })
    }

    pub(crate) fn remove_deleted(&mut self, chat: Option<i64>, ids: &[i64]) {
        if self.query.is_empty() {
            return;
        }
        self.deleted.extend(ids.iter().map(|&id| (chat, id)));
        self.results.retain(|hit| {
            let key = hit.key;
            !self.deleted.contains(&(deletion_scope(key), key.id))
        });
    }

    pub(crate) fn apply(
        &mut self,
        generation: u64,
        cursor: Option<GlobalSearchCursor>,
        page: Result<GlobalSearchPage, ()>,
    ) -> bool {
        if self.generation != generation
            || self.cursor != cursor
            || self.state != PageState::Loading
        {
            return false;
        }
        let Ok(page) = page else {
            self.state = PageState::Failed;
            return true;
        };
        self.results.extend(page.results.into_iter().filter(|hit| {
            let key = hit.key;
            !self.deleted.contains(&(deletion_scope(key), key.id)) && self.seen.insert(key)
        }));
        self.state = match page
            .next
            .filter(|next| cursor.is_none_or(|old| old.rate != next.rate))
        {
            Some(next) => {
                self.cursor = Some(next);
                PageState::Available
            }
            None => PageState::Complete,
        };
        true
    }
}

fn deletion_scope(key: MessageKey) -> Option<i64> {
    is_channel_chat(key.chat).then_some(key.chat)
}

impl ChatSearch {
    pub(crate) fn update_query(&mut self, query: &str) -> bool {
        let query = query.trim();
        if self.query == query {
            return false;
        }
        self.query = query.to_owned();
        self.generation += 1;
        self.remote = None;
        true
    }

    pub(crate) fn active(&self) -> bool {
        !self.query.is_empty()
    }

    pub(crate) fn matches_title(&self, title: &str) -> bool {
        title.to_lowercase().contains(&self.query().to_lowercase())
    }

    fn query(&self) -> &str {
        self.query
            .strip_prefix('@')
            .filter(|text| !text.is_empty())
            .unwrap_or(&self.query)
    }

    pub(crate) fn request(&self, scope: PeerSearchScope) -> Request {
        Request::Search {
            scope,
            generation: self.generation,
            query: self.query().into(),
        }
    }

    pub(crate) fn loading(&self) -> bool {
        self.remote.is_none()
    }

    pub(crate) fn failed(&self) -> bool {
        self.remote.as_ref().is_some_and(Result::is_err)
    }

    pub(crate) fn ids(&self, chats: &Chats) -> impl Iterator<Item = i64> + '_ {
        let mut seen = HashSet::new();
        chats
            .search(self.query())
            .into_iter()
            .chain(
                self.remote
                    .as_ref()
                    .and_then(|result| result.as_ref().ok())
                    .into_iter()
                    .flatten()
                    .copied(),
            )
            .filter(move |id| seen.insert(*id))
    }

    pub(crate) fn apply(&mut self, generation: u64, result: Result<Vec<i64>, ()>) -> bool {
        if !self.active() || generation != self.generation {
            return false;
        }
        self.remote = Some(result);
        true
    }
}

#[derive(Default)]
pub(crate) struct MessageSearch {
    chat: Option<i64>,
    generation: u64,
    query: String,
    sender: Option<SearchMember>,
    before: i32,
    terms: Vec<String>,
    state: PageState,
    results: Vec<MessageSearchResult>,
    deleted: HashSet<i64>,
    seen: HashSet<i64>,
    current: Option<MessageKey>,
    total: usize,
}

impl MessageSearch {
    pub(crate) fn set_chat(&mut self, chat: Option<i64>) {
        *self = Self {
            chat,
            generation: self.generation + 1,
            ..Self::default()
        };
    }

    pub(crate) fn is_open(&self) -> bool {
        self.chat.is_some()
    }

    pub(crate) fn update_query(&mut self, query: &str) -> bool {
        let query = query.trim();
        if !self.is_open() || self.query == query {
            return false;
        }
        self.reset_results();
        self.query = query.to_owned();
        self.terms = search_terms(query);
        true
    }

    pub(crate) fn has_query(&self) -> bool {
        !self.query.is_empty() || self.sender.is_some()
    }

    pub(crate) fn sender(&self) -> Option<&SearchMember> {
        self.sender.as_ref()
    }

    pub(crate) fn set_sender(&mut self, sender: Option<SearchMember>) -> bool {
        if !self.is_open() || self.sender == sender {
            return false;
        }
        self.sender = sender;
        self.reset_results();
        true
    }

    fn reset_results(&mut self) {
        let query = std::mem::take(&mut self.query);
        let terms = std::mem::take(&mut self.terms);
        let sender = self.sender.take();
        self.set_chat(self.chat);
        self.query = query;
        self.terms = terms;
        self.sender = sender;
    }

    pub(crate) fn begin(&mut self) -> Option<Request> {
        let chat = self.chat?;
        if !self.has_query() || matches!(self.state, PageState::Loading | PageState::Complete) {
            return None;
        }
        self.state = PageState::Loading;
        Some(Request::SearchMessages {
            generation: self.generation,
            chat,
            query: self.query.clone(),
            sender: self.sender.as_ref().map(|sender| sender.id),
            before: self.before,
        })
    }

    pub(crate) fn results(&self) -> &[MessageSearchResult] {
        &self.results
    }

    pub(crate) fn state(&self) -> PageState {
        self.state
    }

    pub(crate) fn total(&self) -> usize {
        if self.state == PageState::Complete {
            self.results.len()
        } else {
            self.total.max(self.results.len())
        }
    }

    pub(crate) fn current_index(&self) -> Option<usize> {
        self.current
            .and_then(|current| self.results.iter().position(|result| result.key == current))
    }

    pub(crate) fn is_current(&self, key: MessageKey) -> bool {
        self.current == Some(key)
    }

    pub(crate) fn preview(&self, text: &str) -> (String, Vec<Range<usize>>) {
        message_preview(text, &self.terms)
    }

    pub(crate) fn select(&mut self, index: usize) -> Option<MessageKey> {
        let key = self.results.get(index)?.key;
        self.current = Some(key);
        Some(key)
    }

    pub(crate) fn can_step(&self, forward: bool) -> bool {
        if forward {
            self.current_index()
                .map_or(!self.results.is_empty(), |index| {
                    index + 1 < self.results.len()
                        || matches!(self.state, PageState::Available | PageState::Failed)
                })
        } else {
            self.current_index().is_some_and(|index| index > 0)
        }
    }

    pub(crate) fn remove_deleted(&mut self, chat: Option<i64>, ids: &[i64]) {
        let Some(peer) = self.chat else { return };
        if !self.has_query()
            || !chat.map_or(!is_channel_chat(peer), |deleted_in| peer == deleted_in)
        {
            return;
        }
        self.deleted.extend(ids.iter().copied());
        self.results.retain(|hit| {
            let deleted = self.deleted.contains(&hit.key.id);
            self.total = self.total.saturating_sub(usize::from(deleted));
            !deleted
        });
    }

    pub(crate) fn apply(
        &mut self,
        generation: u64,
        before: i32,
        page: Result<MessageSearchPage, ()>,
    ) -> bool {
        if self.generation != generation
            || self.before != before
            || self.state != PageState::Loading
        {
            return false;
        }
        let Ok(page) = page else {
            self.state = PageState::Failed;
            return true;
        };
        self.total = page.total;
        self.results.extend(page.results.into_iter().filter(|hit| {
            Some(hit.key.chat) == self.chat
                && !self.deleted.contains(&hit.key.id)
                && self.seen.insert(hit.key.id)
        }));
        self.state = PageState::Complete;
        if let Some(next) = page
            .next_before
            .filter(|&next| next > 0 && (before == 0 || next < before))
        {
            self.before = next;
            self.state = PageState::Available;
        }
        true
    }
}

fn search_terms(query: &str) -> Vec<String> {
    query
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn message_preview(text: &str, terms: &[String]) -> (String, Vec<Range<usize>>) {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut ranges = Vec::new();
    let mut word_start = None;
    for (index, ch) in line
        .char_indices()
        .chain(std::iter::once((line.len(), ' ')))
    {
        if ch.is_alphanumeric() {
            word_start.get_or_insert(index);
        } else if let Some(start) = word_start.take() {
            let word = line[start..index].to_lowercase();
            if terms.iter().any(|term| word.starts_with(term)) {
                ranges.push(start..index);
            }
        }
    }
    let Some(first) = ranges.first() else {
        return (line, ranges);
    };
    let start = line[..first.start]
        .char_indices()
        .rev()
        .nth(14)
        .map_or(0, |(index, _)| index);
    if start == 0 {
        return (line, ranges);
    }
    let prefix = "…";
    for range in &mut ranges {
        range.start = range.start - start + prefix.len();
        range.end = range.end - start + prefix.len();
    }
    (format!("{prefix}{}", &line[start..]), ranges)
}

#[derive(Default)]
pub(crate) struct MemberSearch {
    pub chat: Option<i64>,
    generation: u64,
    query: String,
    offset: i32,
    pub members: Vec<SearchMember>,
    pub state: PageState,
}

impl MemberSearch {
    pub(crate) fn reset(&mut self, chat: Option<i64>, query: String) {
        *self = Self {
            chat,
            query,
            generation: self.generation + 1,
            ..Self::default()
        };
    }

    pub(crate) fn update_query(&mut self, query: &str) -> bool {
        let query = query.trim();
        if self.chat.is_none() || self.query == query {
            return false;
        }
        self.reset(self.chat, query.to_owned());
        true
    }

    pub(crate) fn begin(&mut self) -> Option<Request> {
        let chat = self.chat?;
        if matches!(self.state, PageState::Loading | PageState::Complete) {
            return None;
        }
        self.state = PageState::Loading;
        Some(Request::SearchMembers {
            generation: self.generation,
            chat,
            query: self.query.clone(),
            offset: self.offset,
        })
    }

    pub(crate) fn apply(
        &mut self,
        generation: u64,
        offset: i32,
        page: Result<SearchMemberPage, ()>,
    ) -> bool {
        if self.generation != generation
            || self.offset != offset
            || self.state != PageState::Loading
        {
            return false;
        }
        let Ok(page) = page else {
            self.state = PageState::Failed;
            return true;
        };
        let mut ids: HashSet<_> = self.members.iter().map(|member| member.id).collect();
        self.members.extend(
            page.members
                .into_iter()
                .filter(|member| ids.insert(member.id)),
        );
        self.state = match page.next_offset.filter(|&next| next > offset) {
            Some(next) => {
                self.offset = next;
                PageState::Available
            }
            None => PageState::Complete,
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_searches_are_ignored_and_remote_peers_are_deduplicated() {
        let mut search = ChatSearch::default();
        search.update_query("original");
        let stale = search.generation;
        search.update_query("current");
        assert!(!search.apply(stale, Ok(vec![99])));
        assert!(search.apply(search.generation, Ok(vec![1, 2, 1])));
        assert_eq!(search.ids(&Chats::default()).collect::<Vec<_>>(), [1, 2]);
    }

    fn message_page(chat: i64, ids: &[i64], next_before: Option<i32>) -> MessageSearchPage {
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
            total: 40,
            next_before,
        }
    }

    #[test]
    fn changing_queries_or_chats_discards_results_still_in_flight() {
        let mut search = MessageSearch::default();
        search.set_chat(Some(9));
        search.update_query("original");
        let original = search.generation;
        search.begin().unwrap();
        search.update_query("current");
        search.begin().unwrap();
        assert!(!search.apply(original, 0, Ok(message_page(9, &[15], None))));
        let current = search.generation;
        search.set_chat(Some(10));
        search.update_query("current");
        search.begin().unwrap();
        assert!(!search.apply(current, 0, Ok(message_page(9, &[17], None))));
        assert!(search.results().is_empty());
    }

    #[test]
    fn sender_filter_survives_text_edits_and_rejects_the_previous_senders_page() {
        let mut search = MessageSearch::default();
        search.set_chat(Some(-9));
        assert!(search.set_sender(Some(SearchMember {
            id: 21,
            name: "First".into()
        })));
        assert!(matches!(search.begin(), Some(Request::SearchMessages {
            sender: Some(21), query, ..
        }) if query.is_empty()));
        let stale = search.generation;
        search.update_query("hello");
        assert!(matches!(search.begin(), Some(Request::SearchMessages {
            sender: Some(21), query, ..
        }) if query == "hello"));
        assert!(!search.apply(stale, 0, Ok(message_page(-9, &[40], None))));
        assert!(search.set_sender(None));
        assert!(matches!(search.begin(), Some(Request::SearchMessages {
            sender: None, query, ..
        }) if query == "hello"));
    }

    #[test]
    fn global_search_deduplicates_by_peer_and_keeps_channel_deletions_scoped() {
        let channel = -1_000_000_000_123;
        let other_channel = channel - 1;
        let mut search = GlobalSearch::default();
        search.reset("before");
        let stale = search.generation;
        search.begin().unwrap();
        search.reset("after");
        search.begin().unwrap();
        assert!(!search.apply(stale, None, Err(())));
        let next = GlobalSearchCursor {
            rate: 200,
            last: MessageKey {
                chat: other_channel,
                id: 5,
            },
        };
        let mut results = message_page(channel, &[6, 5], None).results;
        results.extend(message_page(other_channel, &[5], None).results);
        search.remove_deleted(Some(channel), &[5]);
        assert!(search.apply(
            search.generation,
            None,
            Ok(GlobalSearchPage {
                results,
                next: Some(next)
            })
        ));
        assert!(
            matches!(search.begin(), Some(Request::SearchGlobalMessages {
            cursor: Some(cursor), ..
        }) if cursor == next)
        );
        assert!(search.apply(search.generation, Some(next), Err(())));
        assert!(
            matches!(search.begin(), Some(Request::SearchGlobalMessages {
            cursor: Some(cursor), ..
        }) if cursor == next)
        );
        let mut results = message_page(other_channel, &[5, 3], None).results;
        results.extend(message_page(channel, &[6, 5, 3], None).results);
        assert!(search.apply(
            search.generation,
            Some(next),
            Ok(GlobalSearchPage {
                results,
                next: Some(next)
            })
        ));
        assert_eq!(
            search
                .results
                .iter()
                .map(|hit| (hit.key.chat, hit.key.id))
                .collect::<Vec<_>>(),
            [
                (channel, 6),
                (other_channel, 5),
                (other_channel, 3),
                (channel, 3)
            ]
        );
        assert_eq!(search.state, PageState::Complete);
    }

    #[test]
    fn member_lookup_discards_stale_pages_and_retries_the_raw_offset() {
        let mut search = MemberSearch::default();
        search.reset(Some(-11), String::new());
        search.begin().unwrap();
        let stale = search.generation;
        search.update_query("test");
        search.begin().unwrap();
        assert!(!search.apply(stale, 0, Err(())));
        let member = SearchMember {
            id: 11,
            name: "Test".into(),
        };
        let page = SearchMemberPage {
            members: vec![member.clone()],
            next_offset: Some(50),
        };
        assert!(search.apply(search.generation, 0, Ok(page)));
        assert!(matches!(
            search.begin(),
            Some(Request::SearchMembers { offset: 50, .. })
        ));
        assert!(search.apply(search.generation, 50, Err(())));
        assert!(matches!(
            search.begin(),
            Some(Request::SearchMembers { offset: 50, .. })
        ));
        let page = SearchMemberPage {
            members: vec![member.clone()],
            next_offset: None,
        };
        assert!(search.apply(search.generation, 50, Ok(page)));
        assert!(search.members == [member]);
        assert_eq!(search.state, PageState::Complete);
    }

    #[test]
    fn message_search_retries_the_same_cursor_and_stops_when_it_cannot_advance() {
        let mut search = MessageSearch::default();
        search.set_chat(Some(9));
        search.update_query("current");
        search.begin().unwrap();
        let generation = search.generation;
        assert!(search.apply(generation, 0, Ok(message_page(9, &[26, 22], Some(20)))));
        assert!(matches!(
            search.begin(),
            Some(Request::SearchMessages { before: 20, .. })
        ));
        assert!(!search.apply(generation, 0, Ok(message_page(9, &[26], Some(19)))));
        assert!(search.apply(generation, 20, Err(())));
        assert!(matches!(
            search.begin(),
            Some(Request::SearchMessages { before: 20, .. })
        ));
        assert!(search.apply(generation, 20, Ok(message_page(9, &[22, 18], Some(20)))));
        assert_eq!(
            search
                .results()
                .iter()
                .map(|hit| hit.key.id)
                .collect::<Vec<_>>(),
            [26, 22, 18]
        );
        assert!(search.begin().is_none());
    }

    #[test]
    fn message_search_does_not_restore_deleted_results_or_apply_other_channel_deletes() {
        let mut search = MessageSearch::default();
        let channel = -1_000_000_000_123;
        search.set_chat(Some(channel));
        search.update_query("current");
        search.begin().unwrap();
        search.remove_deleted(None, &[27]);
        search.remove_deleted(Some(channel), &[26]);
        assert!(search.apply(
            search.generation,
            0,
            Ok(message_page(channel, &[27, 26, 25], None))
        ));
        assert_eq!(
            search
                .results()
                .iter()
                .map(|hit| hit.key.id)
                .collect::<Vec<_>>(),
            [27, 25]
        );
        search.remove_deleted(Some(channel), &[25]);
        assert_eq!(search.total(), 1);
    }

    #[test]
    fn preview_shows_matching_words_after_trimming_a_unicode_prefix() {
        let mut search = MessageSearch::default();
        search.set_chat(Some(9));
        search.update_query("ПРИВ мир");
        let (text, ranges) = search.preview("🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂🙂 Привет\nмир");
        assert!(text.starts_with('…'));
        assert!(text.ends_with("Привет мир"));
        assert_eq!(
            ranges
                .into_iter()
                .map(|range| &text[range])
                .collect::<Vec<_>>(),
            ["Привет", "мир"]
        );
    }
}
