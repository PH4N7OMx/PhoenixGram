//! Emoji suggestions while typing, after Telegram Desktop's
//! `chat_helpers/emoji_keywords.cpp` (server keyword packs from
//! `messages.getEmojiKeywords`) and `chat_helpers/emoji_suggestions_widget.cpp`
//! (`:query` and exact first-word queries), with the legacy `:shortcode` list from
//! `lib_ui/emoji_suggestions/emoji_autocomplete.json`.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    emoji::{self, EmojiIndex},
    session::EmojiKeywordChange,
};

const SHORTCODES: &str = include_str!("../assets/emoji/shortcodes.txt");
/// `kRefreshEach`.
const REFRESH_EACH: Duration = Duration::from_secs(60 * 60);
/// `GetSuggestionMaxLength()` for legacy shortcodes.
const LEGACY_MAX_LENGTH: usize = 36;
/// Suggestions shown in the strip (`kMaxNonScrolledEmoji` keeps the strip unscrolled).
pub(crate) const SUGGESTION_LIMIT: usize = 32;

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct LangPack {
    pub version: i32,
    pub emoji: BTreeMap<String, Vec<String>>,
}

impl LangPack {
    fn max_key_chars(&self) -> usize {
        self.emoji
            .keys()
            .map(|key| key.chars().count())
            .max()
            .unwrap_or(0)
    }

    /// `LangPack::query`: keys equal to (exact) or starting with the normalized query.
    fn query(&self, normalized: &str, exact: bool, result: &mut Vec<EmojiIndex>) {
        for (key, list) in self.emoji.range(normalized.to_owned()..) {
            if exact && key != normalized || !key.starts_with(normalized) {
                break;
            }
            for text in list {
                if let Some(index) = emoji::find_index(text)
                    && !result.contains(&index)
                {
                    result.push(index);
                }
            }
        }
    }

    /// `ApplyDifference`: keys are lowercased and trimmed; deletions remove emoticons.
    fn apply(&mut self, version: i32, keywords: Vec<EmojiKeywordChange>) {
        self.version = version;
        for change in keywords {
            let word = change.keyword.trim().to_lowercase();
            if word.is_empty() {
                continue;
            }
            if change.deleted {
                if let Some(list) = self.emoji.get_mut(&word) {
                    list.retain(|text| !change.emoticons.contains(text));
                    if list.is_empty() {
                        self.emoji.remove(&word);
                    }
                }
            } else {
                let list = self.emoji.entry(word).or_default();
                for text in change.emoticons {
                    if emoji::find_index(&text).is_some() && !list.contains(&text) {
                        list.push(text);
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct EmojiKeywords {
    packs: BTreeMap<String, LangPack>,
    requested: HashSet<String>,
    refreshed: HashMap<String, Instant>,
}

fn keywords_dir() -> Option<PathBuf> {
    let test_dc = std::env::var("PHOENIXGRAM_TEST_API").as_deref() == Ok("1");
    let dirs = directories::ProjectDirs::from("", "", "Phoenixgram")?;
    Some(
        dirs.data_local_dir()
            .join("mtproto")
            .join(if test_dc { "test" } else { "production" })
            .join("emoji_keywords"),
    )
}

fn valid_lang(lang: &str) -> bool {
    !lang.is_empty()
        && lang.len() <= 16
        && lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// English, the Windows user language, and the keyboard layout languages, like
/// Telegram's interface and input languages.
pub(crate) fn languages() -> Vec<String> {
    static LIST: OnceLock<Vec<String>> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut list = vec!["en".to_owned()];
        let candidates = crate::theme::system_language()
            .into_iter()
            .chain(crate::theme::input_languages());
        for lang in candidates {
            if valid_lang(&lang) && !list.contains(&lang) {
                list.push(lang);
            }
        }
        list
    })
    .clone()
}

impl EmojiKeywords {
    pub(crate) fn load() -> Self {
        let mut keywords = Self::default();
        let Some(dir) = keywords_dir() else {
            return keywords;
        };
        for lang in languages() {
            let pack = std::fs::read_to_string(dir.join(format!("{lang}.json")))
                .ok()
                .and_then(|text| serde_json::from_str::<LangPack>(&text).ok());
            if let Some(pack) = pack {
                keywords.packs.insert(lang, pack);
            }
        }
        keywords
    }

    /// Languages to request now with the version to diff from (`0` loads the full pack).
    pub(crate) fn take_refresh_requests(&mut self) -> Vec<(String, i32)> {
        let now = Instant::now();
        let mut requests = Vec::new();
        for lang in languages() {
            let due = self
                .refreshed
                .get(&lang)
                .is_none_or(|at| now.duration_since(*at) >= REFRESH_EACH);
            if due && self.requested.insert(lang.clone()) {
                let version = self.packs.get(&lang).map_or(0, |pack| pack.version);
                requests.push((lang, version));
            }
        }
        requests
    }

    /// Applies `emojiKeywordsDifference`. A difference from another version resets
    /// the pack so the next refresh loads it in full. Returns whether it changed.
    pub(crate) fn apply(
        &mut self,
        lang: String,
        from_version: i32,
        version: i32,
        keywords: Vec<EmojiKeywordChange>,
    ) -> bool {
        self.requested.remove(&lang);
        self.refreshed.insert(lang.clone(), Instant::now());
        let pack = self.packs.entry(lang.clone()).or_default();
        if from_version != 0 && from_version != pack.version {
            *pack = LangPack::default();
            self.refreshed.remove(&lang);
            return false;
        }
        if from_version == 0 {
            *pack = LangPack::default();
        }
        if keywords.is_empty() && version == pack.version {
            return false;
        }
        pack.apply(version, keywords);
        if let Some(dir) = keywords_dir()
            && std::fs::create_dir_all(&dir).is_ok()
            && let Ok(json) = serde_json::to_string(pack)
        {
            let path = dir.join(format!("{lang}.json"));
            let temp = dir.join(format!("{lang}.json.tmp"));
            if std::fs::write(&temp, json).is_ok() {
                let _ = std::fs::rename(&temp, &path);
            }
        }
        true
    }

    pub(crate) fn request_failed(&mut self, lang: &str) {
        self.requested.remove(lang);
        self.refreshed.insert(lang.to_owned(), Instant::now());
    }

    fn max_query_chars(&self) -> usize {
        self.packs
            .values()
            .map(LangPack::max_key_chars)
            .max()
            .unwrap_or(0)
    }

    /// `EmojiKeywords::query`: every pack in order without duplicates, then legacy
    /// shortcodes for non-exact queries.
    pub(crate) fn query(&self, query: &str, exact: bool) -> Vec<EmojiIndex> {
        let normalized = query.to_lowercase();
        if normalized.is_empty() {
            return Vec::new();
        }
        let mut result = Vec::new();
        for pack in self.packs.values() {
            pack.query(&normalized, exact, &mut result);
        }
        if !exact {
            append_legacy(&mut result, &normalized);
        }
        result
    }
}

fn shortcodes() -> &'static [(EmojiIndex, Vec<&'static str>)] {
    static LIST: OnceLock<Vec<(EmojiIndex, Vec<&'static str>)>> = OnceLock::new();
    LIST.get_or_init(|| {
        SHORTCODES
            .lines()
            .filter_map(|line| {
                let mut parts = line.split(' ');
                (parts.next() == Some("S")).then_some(())?;
                let text: String = parts
                    .next()?
                    .split('-')
                    .filter_map(|hex| u32::from_str_radix(hex, 16).ok().and_then(char::from_u32))
                    .collect();
                Some((emoji::find_index(&text)?, parts.collect()))
            })
            .collect()
    })
}

/// `AppendLegacySuggestions`: `[a-z0-9_+-]` queries match a shortcode or one of its
/// underscore-separated words by prefix; exact codes come first.
fn append_legacy(result: &mut Vec<EmojiIndex>, query: &str) {
    if !query
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
    {
        return;
    }
    let mut ranked: Vec<(u8, usize, EmojiIndex)> = Vec::new();
    for (order, (index, codes)) in shortcodes().iter().enumerate() {
        let rank = codes
            .iter()
            .filter_map(|code| {
                if *code == query {
                    Some(0)
                } else if code.starts_with(query) {
                    Some(1)
                } else if code.split('_').any(|word| word.starts_with(query)) {
                    Some(2)
                } else {
                    None
                }
            })
            .min();
        if let Some(rank) = rank {
            ranked.push((rank, order, *index));
        }
    }
    ranked.sort_unstable();
    for (_, _, index) in ranked {
        if !result.contains(&index) {
            result.push(index);
        }
    }
}

/// The text being completed: its byte range in the field (including the `:`) and
/// whether only exact keyword matches apply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Query {
    pub range: Range<usize>,
    pub text: String,
    pub exact: bool,
}

/// `SuggestionsController::getEmojiQuery` for a plain-text field with the caret at
/// byte offset `cursor` and no selection.
pub(crate) fn find_query(keywords: &EmojiKeywords, text: &str, cursor: usize) -> Option<Query> {
    let before = text.get(..cursor)?;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let fragment = &before[line_start..];
    let limit = LEGACY_MAX_LENGTH.max(keywords.max_query_chars());
    let chars: Vec<(usize, char)> = fragment.char_indices().collect();
    for i in (0..chars.len()).rev() {
        let (offset, c) = chars[i];
        if c == ':' {
            let previous = i.checked_sub(1).map(|p| chars[p].1);
            if previous.is_some_and(char::is_alphanumeric) {
                return None;
            }
            let next = chars.get(i + 1).map(|&(_, c)| c);
            if next.is_none_or(char::is_whitespace) {
                return None;
            }
            let query = &fragment[offset + 1..];
            return Some(Query {
                range: line_start + offset..cursor,
                text: query.to_owned(),
                exact: false,
            });
        }
        if chars.len() - i > limit {
            return None;
        }
    }
    // An exact query must be the whole field: one word with the caret at its end.
    let max_exact = keywords.max_query_chars();
    if line_start != 0
        || cursor != text.len()
        || fragment.is_empty()
        || fragment.starts_with(char::is_whitespace)
        || fragment.chars().count() > max_exact
    {
        return None;
    }
    Some(Query {
        range: 0..cursor,
        text: fragment.to_owned(),
        exact: true,
    })
}

#[cfg(test)]
mod tests {
    use super::{EmojiKeywords, Query, find_query};
    use crate::{emoji, session::EmojiKeywordChange};

    fn keywords() -> EmojiKeywords {
        let mut keywords = EmojiKeywords::default();
        keywords.packs.entry("ru".into()).or_default().apply(
            3,
            vec![
                EmojiKeywordChange {
                    keyword: " Смех ".into(),
                    emoticons: vec!["😂".into(), "🤣".into()],
                    deleted: false,
                },
                EmojiKeywordChange {
                    keyword: "смешно".into(),
                    emoticons: vec!["😂".into(), "😆".into()],
                    deleted: false,
                },
            ],
        );
        keywords
    }

    #[test]
    fn queries_follow_telegram_suggestion_rules() {
        let keywords = keywords();
        assert_eq!(
            find_query(&keywords, "hi :sm", 6),
            Some(Query {
                range: 3..6,
                text: "sm".into(),
                exact: false
            })
        );
        assert_eq!(find_query(&keywords, "a:sm", 4), None);
        assert_eq!(find_query(&keywords, "hi : x", 4), None);
        let exact = find_query(&keywords, "смех", "смех".len()).expect("exact");
        assert!(exact.exact);
        assert_eq!(find_query(&keywords, "два смех", "два смех".len()), None);
    }

    #[test]
    fn keyword_packs_dedupe_and_legacy_codes_rank_exact_first() {
        let keywords = keywords();
        let joy = emoji::find_index("😂").unwrap();
        assert_eq!(
            keywords.query("смех", true),
            vec![joy, emoji::find_index("🤣").unwrap()]
        );
        assert_eq!(keywords.query("сме", false).len(), 3);
        assert_eq!(keywords.query("joy", false).first(), Some(&joy));
        assert!(
            keywords
                .query("smile", false)
                .contains(&emoji::find_index("😄").unwrap())
        );
    }

    #[test]
    fn differences_from_other_versions_reset_the_pack() {
        let mut keywords = keywords();
        assert!(!keywords.apply("ru".into(), 2, 4, Vec::new()));
        assert!(keywords.query("смех", true).is_empty());
    }
}
