use std::{
    collections::HashMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use async_channel::Sender;
use grammers_client::{
    Client,
    peer::{Peer, User},
    session::{
        Session,
        storages::MemorySession,
        types::{PeerId, PeerInfo, PeerRef},
    },
    tl,
};

use super::notifications::{self, Scope, Settings};
use crate::session::{
    ChatKind, ChatList, Dialog, Event, FolderIcon, ForwardedFrom, MediaThumb, Message,
    MessageDocument, MessageKey, MessagePinPeer, MessagePoll, MessageReaction, MessageReply,
    MessageWebPage, PINNED_ORDER, PageState, PeerStatus, PollOption, PollOptionResult, ReactionId,
    RevokePeer, TextEntity, TextEntityKind,
};

const PAGE_SIZE: i32 = 50;

#[derive(Default)]
pub(super) struct Dialogs {
    pub records: HashMap<PeerId, Record>,
    folders: Vec<tl::enums::DialogFilter>,
    notification_defaults: [Option<Settings>; 3],
    notification_default_expiry: [Option<i32>; 3],
    pub notification_default_revisions: [u64; 3],
    pub notification_revision: u64,
    mute_expiries: HashMap<PeerId, i32>,
    next_mute_expiry: Option<i32>,
    main: Cursor,
    archive: Cursor,
}

#[derive(Default)]
struct Cursor {
    position: Option<(i32, i32, PeerRef)>,
    complete: bool,
    pins_loaded: bool,
}

pub(super) struct Record {
    peer: Peer,
    dialog: Option<tl::types::Dialog>,
    pub top_id: i32,
    preview: String,
    date: i32,
    top_outgoing: bool,
    top_sender: Option<String>,
    pin_order: Option<i64>,
    notifications: Option<Settings>,
    notification_revision: u64,
}

pub(super) struct UnreadState {
    pub top: i32,
    pub has_messages: bool,
    pub marked: bool,
}

type WireDialogs = (
    Vec<tl::enums::Dialog>,
    Vec<tl::enums::Message>,
    Vec<tl::enums::User>,
    Vec<tl::enums::Chat>,
);

#[derive(Clone, Copy)]
enum DialogSource {
    Peer,
    Page(ChatList),
    Pinned(ChatList),
}

fn id(peer: PeerId) -> i64 {
    peer.bot_api_dialog_id_unchecked()
}

pub(super) fn stamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(super) fn project_message(raw: &tl::enums::Message) -> Option<(i32, Message)> {
    use tl::enums::{Message as Wire, MessageMedia};
    let card = super::cards::project(raw);
    let (
        date,
        chat,
        id,
        outgoing,
        text,
        entity_prefix_bytes,
        raw_message,
        raw_entities,
        raw_reactions,
        reply,
        edited,
        editable,
        regular,
        post,
        dice,
    ) = match raw {
        Wire::Message(message) => {
            let kind: Option<std::borrow::Cow<'_, str>> = match &message.media {
                Some(MessageMedia::Photo(_)) => Some("Photo".into()),
                Some(MessageMedia::Document(document)) => Some(document_label(document).into()),
                Some(MessageMedia::Poll(poll)) => {
                    let tl::enums::Poll::Poll(inner) = &poll.poll;
                    let tl::enums::TextWithEntities::Entities(question) = &inner.question;
                    let q = question.text.trim();
                    if q.is_empty() {
                        Some("📊 Poll".into())
                    } else {
                        Some(format!("📊 {q}").into())
                    }
                }
                Some(MessageMedia::Empty | MessageMedia::WebPage(_)) | None => None,
                Some(_) => Some(super::cards::preview(card.as_ref()).into()),
            };
            let is_photo = matches!(&message.media, Some(MessageMedia::Photo(_)));
            let (text, entity_prefix_bytes) = match kind {
                Some(kind) if !message.message.is_empty() => {
                    let full = format!("{kind} · {}", message.message);
                    let prefix_bytes = if is_photo || card.is_some() {
                        0
                    } else {
                        full.len() - message.message.len()
                    };
                    (full, prefix_bytes)
                }
                Some(kind) => (kind.into_owned(), 0),
                None => (message.message.clone(), 0),
            };
            (
                message.date,
                &message.peer_id,
                message.id,
                message.out,
                text,
                entity_prefix_bytes,
                message.message.as_str(),
                message.entities.as_deref(),
                message.reactions.as_ref(),
                message.reply_to.as_ref(),
                message.edit_date.is_some() && !message.edit_hide,
                message.out
                    && matches!(message.media, None | Some(MessageMedia::Empty))
                    && !message.message.trim().is_empty()
                    && message.entities.as_ref().is_none_or(Vec::is_empty)
                    && !message.legacy
                    && message.fwd_from.is_none()
                    && message.via_bot_id.is_none()
                    && message.via_business_bot_id.is_none()
                    && message.rich_message.is_none(),
                true,
                message.post,
                matches!(message.media, Some(MessageMedia::Dice(_))),
            )
        }
        Wire::Service(message) => {
            let text = super::cards::service_text(message, |_| None);
            (
                message.date,
                &message.peer_id,
                message.id,
                message.out,
                text,
                0,
                "",
                None,
                None,
                message.reply_to.as_ref(),
                false,
                false,
                false,
                false,
                false,
            )
        }
        Wire::Empty(_) => return None,
    };
    let chat = self::id(PeerId::from(chat));
    let (sender, forwarded, media_caption, preserve_forward_sender) = match raw {
        Wire::Message(message) => (
            message
                .from_id
                .as_ref()
                .map(|peer| self::id(PeerId::from(peer))),
            message.fwd_from.as_ref().map(|header| {
                let tl::enums::MessageFwdHeader::Header(header) = header;
                Box::new(ForwardedFrom {
                    peer: header
                        .from_id
                        .as_ref()
                        .map(|peer| self::id(PeerId::from(peer))),
                    name: header.from_name.clone(),
                })
            }),
            !message.message.trim().is_empty()
                && matches!(
                    &message.media,
                    Some(MessageMedia::Photo(_) | MessageMedia::Document(_))
                ),
            dice || message.rich_message.is_some(),
        ),
        Wire::Service(service) => (
            service.from_id.as_ref().map(|p| self::id(PeerId::from(p))),
            None,
            false,
            false,
        ),
        _ => (None, None, false, false),
    };
    let (document, media_thumb) = match raw {
        Wire::Message(message) => match &message.media {
            Some(MessageMedia::Document(document)) => (
                project_document(document),
                document
                    .document
                    .as_ref()
                    .and_then(project_document_thumb)
                    .map(Box::new),
            ),
            _ => (None, None),
        },
        _ => (None, None),
    };
    let (sharing_restricted, ephemeral_media, copy_text) = if let Wire::Message(message) = raw {
        let ephemeral_media = match &message.media {
            Some(MessageMedia::Photo(photo)) => photo.ttl_seconds.is_some_and(|ttl| ttl != 0),
            Some(MessageMedia::Document(file)) => file.ttl_seconds.is_some_and(|ttl| ttl != 0),
            _ => false,
        };
        (
            message.noforwards,
            ephemeral_media,
            (!message.message.is_empty()).then(|| message.message.clone()),
        )
    } else {
        (false, false, None)
    };
    let reply = match reply {
        Some(tl::enums::MessageReplyHeader::Header(header)) => {
            header.reply_to_msg_id.map(|id| MessageReply {
                target: MessageKey {
                    chat: header
                        .reply_to_peer_id
                        .as_ref()
                        .map_or(chat, |peer| self::id(PeerId::from(peer))),
                    id: i64::from(id),
                },
                quote: header.quote_text.clone(),
            })
        }
        _ => None,
    };
    Some((
        date,
        Message {
            id: i64::from(id),
            chat,
            text,
            outgoing,
            reply,
            edited,
            editable,
            regular,
            pinned: matches!(raw, Wire::Message(message) if message.pinned),
            date,
            post,
            dice,
            card: card.map(Box::new),
            keyboard: match raw {
                Wire::Message(m) => m
                    .reply_markup
                    .as_ref()
                    .and_then(|markup| super::bots::keyboard(markup, m.mentioned))
                    .map(Box::new),
                _ => None,
            },
            sharing_restricted,
            ephemeral_media,
            copy_text,
            document,
            photo: match raw {
                Wire::Message(message) => match &message.media {
                    Some(MessageMedia::Photo(photo)) => super::photos::project(photo),
                    _ => None,
                },
                _ => None,
            },
            media_thumb,
            poll: match raw {
                Wire::Message(message) => match &message.media {
                    Some(MessageMedia::Poll(poll)) => Some(Box::new(project_poll(poll))),
                    _ => None,
                },
                _ => None,
            },
            web_page: match raw {
                Wire::Message(message) => match &message.media {
                    Some(MessageMedia::WebPage(media)) => {
                        project_web_page(&media.webpage).map(Box::new)
                    }
                    _ => None,
                },
                _ => None,
            },
            forwarded,
            sender,
            sender_name: None,
            sender_photo_id: None,
            sender_color: None,
            sender_premium: false,
            sender_emoji_status: None,
            mentioned: match raw {
                Wire::Message(message) => message.mentioned,
                Wire::Service(message) => message.mentioned,
                Wire::Empty(_) => false,
            },
            silent: match raw {
                Wire::Message(message) => message.silent,
                Wire::Service(message) => message.silent,
                Wire::Empty(_) => false,
            },
            album: match raw {
                Wire::Message(message) => message.grouped_id,
                _ => None,
            },
            signature: match raw {
                Wire::Message(message) => message.post_author.clone(),
                _ => None,
            },
            views: match raw {
                Wire::Message(message) => message.views.filter(|&v| v > 0),
                _ => None,
            },
            media_caption,
            preserve_forward_sender,
            entities: project_entities(raw_message, raw_entities, entity_prefix_bytes),
            reactions: project_reactions(raw_reactions),
        },
    ))
}

pub(super) fn utf16_range_to_utf8(text: &str, offset: i32, length: i32) -> Option<(usize, usize)> {
    if offset < 0 || length <= 0 {
        return None;
    }
    let start_units = offset as usize;
    let end_units = start_units.checked_add(length as usize)?;
    let mut utf16_pos = 0usize;
    let mut start_byte = None;
    let mut end_byte = None;
    for (byte_idx, ch) in text.char_indices() {
        if utf16_pos == start_units {
            start_byte = Some(byte_idx);
        }
        utf16_pos += ch.len_utf16();
        if utf16_pos == end_units {
            end_byte = Some(byte_idx + ch.len_utf8());
            break;
        }
        if utf16_pos > end_units {
            end_byte = Some(byte_idx);
            break;
        }
    }
    if start_byte.is_none() && start_units == utf16_pos {
        start_byte = Some(text.len());
    }
    if end_byte.is_none() && end_units >= utf16_pos {
        end_byte = Some(text.len());
    }
    let start = start_byte?;
    let end = end_byte?;
    (start < end).then_some((start, end))
}

fn project_entities(
    text: &str,
    entities: Option<&[tl::enums::MessageEntity]>,
    prefix_bytes: usize,
) -> Vec<TextEntity> {
    use tl::enums::MessageEntity as RawEntity;
    let Some(entities) = entities else {
        return Vec::new();
    };
    let mut projected = Vec::new();
    for entity in entities {
        let (offset, length, kind) = match entity {
            RawEntity::Bold(e) => (e.offset, e.length, TextEntityKind::Bold),
            RawEntity::Italic(e) => (e.offset, e.length, TextEntityKind::Italic),
            RawEntity::Code(e) => (e.offset, e.length, TextEntityKind::Code),
            RawEntity::Pre(e) => (e.offset, e.length, TextEntityKind::Pre),
            RawEntity::Underline(e) => (e.offset, e.length, TextEntityKind::Underline),
            RawEntity::Strike(e) => (e.offset, e.length, TextEntityKind::Strike),
            RawEntity::Spoiler(e) => (e.offset, e.length, TextEntityKind::Spoiler),
            RawEntity::TextUrl(e) => (e.offset, e.length, TextEntityKind::Link(e.url.clone())),
            RawEntity::CustomEmoji(e) => (
                e.offset,
                e.length,
                TextEntityKind::CustomEmoji(e.document_id),
            ),
            RawEntity::BotCommand(e) => {
                let Some((start, end)) = utf16_range_to_utf8(text, e.offset, e.length) else {
                    continue;
                };
                let command = &text[start..end];
                if !super::bots::valid_command(command) {
                    continue;
                }
                (
                    e.offset,
                    e.length,
                    TextEntityKind::BotCommand(command.to_owned()),
                )
            }
            RawEntity::Url(e) => {
                let Some((start, end)) = utf16_range_to_utf8(text, e.offset, e.length) else {
                    continue;
                };
                let slice = &text[start..end];
                let url = if slice.contains("://") {
                    slice.to_owned()
                } else {
                    format!("https://{slice}")
                };
                projected.push(TextEntity {
                    start: start + prefix_bytes,
                    end: end + prefix_bytes,
                    kind: TextEntityKind::Link(url),
                });
                continue;
            }
            RawEntity::MentionName(e) if e.user_id > 0 => {
                let Some((start, end)) = utf16_range_to_utf8(text, e.offset, e.length) else {
                    continue;
                };
                (
                    e.offset,
                    e.length,
                    TextEntityKind::NamedPeer(e.user_id, text[start..end].to_owned()),
                )
            }
            RawEntity::Mention(e) => {
                let Some((start, end)) = utf16_range_to_utf8(text, e.offset, e.length) else {
                    continue;
                };
                let handle = text[start..end].trim_start_matches('@');
                if handle.is_empty() {
                    continue;
                }
                projected.push(TextEntity {
                    start: start + prefix_bytes,
                    end: end + prefix_bytes,
                    kind: TextEntityKind::Mention(handle.to_owned()),
                });
                continue;
            }
            _ => continue,
        };
        if let Some((start, end)) = utf16_range_to_utf8(text, offset, length) {
            projected.push(TextEntity {
                start: start + prefix_bytes,
                end: end + prefix_bytes,
                kind,
            });
        }
    }
    projected.sort_unstable_by_key(|entity| (entity.start, entity.end));
    projected
}

pub(super) fn project_reactions(
    reactions: Option<&tl::enums::MessageReactions>,
) -> Vec<MessageReaction> {
    let Some(tl::enums::MessageReactions::Reactions(reactions)) = reactions else {
        return Vec::new();
    };
    reactions
        .results
        .iter()
        .filter_map(|item| {
            let tl::enums::ReactionCount::Count(item) = item;
            if item.count <= 0 {
                return None;
            }
            let id = match &item.reaction {
                tl::enums::Reaction::Emoji(emoji) => ReactionId::Emoji(emoji.emoticon.clone()),
                tl::enums::Reaction::Paid => ReactionId::Paid,
                tl::enums::Reaction::CustomEmoji(custom) => {
                    ReactionId::CustomEmoji(custom.document_id)
                }
                tl::enums::Reaction::Empty => return None,
            };
            Some(MessageReaction {
                id,
                count: item.count as u32,
                chosen: item.chosen_order.is_some(),
            })
        })
        .collect()
}

pub(super) fn project_user_status(status: Option<&tl::enums::UserStatus>) -> PeerStatus {
    match status {
        Some(tl::enums::UserStatus::Online(online)) => PeerStatus::Online(online.expires),
        Some(tl::enums::UserStatus::Offline(offline)) => PeerStatus::Offline(offline.was_online),
        Some(tl::enums::UserStatus::Recently(_)) => PeerStatus::Recently,
        Some(tl::enums::UserStatus::LastWeek(_)) => PeerStatus::LastWeek,
        Some(tl::enums::UserStatus::LastMonth(_)) => PeerStatus::LastMonth,
        Some(tl::enums::UserStatus::Empty) | None => PeerStatus::Unknown,
    }
}

pub(super) fn project_document_thumb(raw: &tl::enums::Document) -> Option<MediaThumb> {
    use tl::enums::{Document, DocumentAttribute as Attr, PhotoSize};
    let Document::Document(file) = raw else {
        return None;
    };
    let mut is_sticker = false;
    let mut is_custom_emoji = false;
    let mut text_color = false;
    let mut is_gif = false;
    let mut is_video = false;
    let mut round_video = false;
    let mut duration = 0i32;
    let mut emoji = String::new();
    let mut width = 0i32;
    let mut height = 0i32;
    for attr in &file.attributes {
        match attr {
            Attr::Sticker(sticker) => {
                is_sticker = true;
                emoji = sticker.alt.clone();
            }
            Attr::CustomEmoji(custom) => {
                is_sticker = true;
                is_custom_emoji = true;
                text_color = custom.text_color;
                emoji = custom.alt.clone();
            }
            Attr::Animated => {
                is_gif = true;
            }
            Attr::ImageSize(size) => {
                width = size.w;
                height = size.h;
            }
            Attr::Video(video) => {
                is_video = true;
                round_video = video.round_message;
                duration = video.duration.round() as i32;
                if width == 0 {
                    width = video.w;
                    height = video.h;
                }
            }
            _ => {}
        }
    }
    // Animated stickers and GIFs carry a video attribute too; only plain videos
    // get Telegram Desktop's play button and duration badge.
    let is_video = is_video && !is_sticker && !is_gif;
    if !is_sticker && !is_gif && !is_video {
        return None;
    }
    let mime = file.mime_type.as_str();
    let is_static_image = matches!(mime, "image/webp" | "image/png" | "image/jpeg");
    let is_animated = !is_static_image;
    let outline = file
        .thumbs
        .as_deref()
        .into_iter()
        .flatten()
        .find_map(|t| match t {
            PhotoSize::PhotoPathSize(path) => Some(path.bytes.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let raster_thumb = || {
        file.thumbs
            .as_deref()
            .into_iter()
            .flatten()
            .filter_map(|t| match t {
                PhotoSize::Size(s) => Some((s.w.max(s.h), s.r#type.clone())),
                PhotoSize::Progressive(s) => Some((s.w.max(s.h), s.r#type.clone())),
                _ => None,
            })
            .max_by_key(|(side, _)| *side)
            .map(|(_, kind)| kind)
    };
    let thumb_size = if is_sticker && is_static_image && file.size <= 512 * 1024 {
        String::new()
    } else if is_custom_emoji {
        // Custom emoji often carry only the vector outline; the file itself plays.
        raster_thumb().unwrap_or_default()
    } else {
        // Pick the highest-resolution raster thumbnail Telegram provides for TGS/WebM stickers and GIFs.
        file.thumbs
            .as_deref()
            .into_iter()
            .flatten()
            .filter_map(|t| match t {
                PhotoSize::Size(s) => Some((s.w.max(s.h), s.r#type.clone())),
                PhotoSize::Progressive(s) => Some((s.w.max(s.h), s.r#type.clone())),
                _ => None,
            })
            .max_by_key(|(side, _)| *side)
            .map(|(_, kind)| kind)?
    };
    if width <= 0 || height <= 0 {
        width = 200;
        height = 200;
    }
    Some(MediaThumb {
        doc_id: file.id,
        access_hash: file.access_hash,
        file_reference: file.file_reference.clone(),
        dc_id: file.dc_id,
        thumb_size,
        width,
        height,
        emoji,
        is_sticker,
        is_gif,
        is_animated,
        is_video,
        round_video: round_video && is_video,
        duration,
        mime: file.mime_type.clone(),
        size: file.size,
        is_custom_emoji,
        text_color,
        outline,
    })
}

fn project_web_page(raw: &tl::enums::WebPage) -> Option<MessageWebPage> {
    let tl::enums::WebPage::Page(page) = raw else {
        return None;
    };
    let site_name = page
        .site_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let title = page
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let description = page
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if site_name.is_none() && title.is_none() && description.is_none() {
        return None;
    }
    Some(MessageWebPage {
        url: page.url.clone(),
        site_name,
        title,
        description,
    })
}

pub(super) fn project_poll_update(
    update: &tl::types::UpdateMessagePoll,
) -> crate::session::PollUpdate {
    let mut result = project_poll_results(update.poll_id, &update.results);
    result.revoting_disabled = update
        .poll
        .as_ref()
        .map(|tl::enums::Poll::Poll(p)| p.revoting_disabled);
    result.closed = update
        .poll
        .as_ref()
        .map(|tl::enums::Poll::Poll(p)| p.closed);
    result
}

fn project_poll_results(id: i64, results: &tl::enums::PollResults) -> crate::session::PollUpdate {
    let tl::enums::PollResults::Results(res) = results;
    let items = res
        .results
        .as_deref()
        .into_iter()
        .flatten()
        .map(|entry| {
            let tl::enums::PollAnswerVoters::Voters(v) = entry;
            PollOptionResult {
                bytes: v.option.clone(),
                voters: v.voters,
                chosen: v.chosen,
                correct: v.correct,
            }
        })
        .collect();
    crate::session::PollUpdate {
        id,
        retracted: false,
        revoting_disabled: None,
        total: res.total_voters,
        closed: None,
        minimal: res.min,
        results: items,
    }
}

fn project_poll(media: &tl::types::MessageMediaPoll) -> MessagePoll {
    let tl::enums::Poll::Poll(poll) = &media.poll;
    let tl::enums::TextWithEntities::Entities(question) = &poll.question;
    let update = project_poll_results(poll.id, &media.results);
    let options = poll
        .answers
        .iter()
        .filter_map(|answer| {
            let tl::enums::PollAnswer::Answer(ans) = answer else {
                return None;
            };
            let tl::enums::TextWithEntities::Entities(text) = &ans.text;
            let found = update.results.iter().find(|r| r.bytes == ans.option);
            Some(PollOption {
                text: text.text.clone(),
                bytes: ans.option.clone(),
                voters: found.and_then(|r| r.voters).unwrap_or(0),
                chosen: found.is_some_and(|r| r.chosen),
                correct: found.is_some_and(|r| r.correct),
            })
        })
        .collect();
    MessagePoll {
        id: poll.id,
        revoting_disabled: poll.revoting_disabled,
        question: question.text.clone(),
        options,
        total_voters: update.total.unwrap_or(0),
        multiple: poll.multiple_choice,
        public: poll.public_voters,
        hide_results: poll.hide_results_until_close && !poll.creator,
        closed: poll.closed,
        quiz: poll.quiz,
    }
}

/// Telegram packs successive 5-bit amplitudes into a little-endian bitstream.
fn voice_samples(bytes: &[u8]) -> std::sync::Arc<[u8]> {
    (0..bytes.len() * 8 / 5)
        .map(|i| {
            let start = 5 * i;
            let offset = start / 8;
            let bits =
                u16::from_le_bytes([bytes[offset], bytes.get(offset + 1).copied().unwrap_or(0)]);
            ((bits >> (start % 8)) & 31) as u8
        })
        .collect()
}

fn project_document(media: &tl::types::MessageMediaDocument) -> Option<MessageDocument> {
    let tl::enums::Document::Document(file) = media.document.as_ref()? else {
        return None;
    };
    let is_audio = media.voice
        || file
            .attributes
            .iter()
            .any(|attr| matches!(attr, tl::enums::DocumentAttribute::Audio(_)));
    let is_video = media.video
        || media.round
        || file
            .attributes
            .iter()
            .any(|attr| matches!(attr, tl::enums::DocumentAttribute::Video(_)));
    let name = file
        .attributes
        .iter()
        .find_map(|attribute| match attribute {
            tl::enums::DocumentAttribute::Filename(name) if !name.file_name.is_empty() => {
                Some(name.file_name.as_str())
            }
            _ => None,
        })
        .unwrap_or(match file.mime_type.as_str() {
            "audio/ogg" => "Voice message.ogg",
            "audio/mpeg" => "Audio.mp3",
            "video/mp4" => "Video.mp4",
            "application/pdf" => "File.pdf",
            _ => "File",
        });
    let audio = file.attributes.iter().find_map(|attr| {
        let tl::enums::DocumentAttribute::Audio(a) = attr else {
            return None;
        };
        let voice = media.voice || a.voice;
        let title = a.title.as_deref().filter(|s| !s.is_empty()).map(|title| {
            a.performer
                .as_deref()
                .filter(|s| !s.is_empty())
                .map_or_else(|| title.to_owned(), |artist| format!("{artist} – {title}"))
        });
        Some(Box::new(crate::session::AudioInfo {
            title,
            duration: a.duration,
            waveform: voice.then(|| voice_samples(a.waveform.as_deref().unwrap_or_default())),
        }))
    });
    Some(MessageDocument {
        audio,
        id: file.id,
        name: name.to_owned(),
        size: u64::try_from(file.size).ok()?,
        is_audio,
        is_video,
    })
}

fn document_label(document: &tl::types::MessageMediaDocument) -> &str {
    use tl::enums::{Document, DocumentAttribute as Attr};
    if document.voice {
        return "Voice message";
    }
    if document.round {
        return "Video message";
    }
    let Some(Document::Document(file)) = document.document.as_ref() else {
        return "File";
    };
    let mut filename = "File";
    for attribute in &file.attributes {
        match attribute {
            Attr::Sticker(_) => return "Sticker",
            Attr::Animated => return "GIF",
            Attr::Audio(audio) => {
                return if audio.voice {
                    "Voice message"
                } else {
                    "Audio"
                };
            }
            Attr::Filename(name) if !name.file_name.is_empty() => filename = &name.file_name,
            _ => {}
        }
    }
    if document.video { "Video" } else { filename }
}

pub(super) fn project_message_with_peers(
    raw: &tl::enums::Message,
    peers: &HashMap<PeerId, Peer>,
) -> Option<(i32, Message)> {
    let (date, mut message) = project_message(raw)?;
    let name = |id| {
        let peer = peers.get(&PeerId::from_bot_api_dialog_id(id)?)?;
        peer_name(peer)
    };
    let sender_peer = message
        .sender
        .and_then(|id| peers.get(&PeerId::from_bot_api_dialog_id(id)?));
    if let tl::enums::Message::Service(service) = raw {
        message.text = super::cards::service_text(service, name);
    }
    message.sender_name = sender_peer.and_then(peer_name);
    message.sender_photo_id = sender_peer.and_then(peer_photo_id);
    message.sender_color = sender_peer.and_then(peer_color);
    message.sender_premium = sender_peer.is_some_and(peer_premium);
    message.sender_emoji_status = sender_peer.and_then(peer_emoji_status);
    if let Some(forwarded) = &mut message.forwarded
        && forwarded.name.is_none()
    {
        forwarded.name = forwarded.peer.and_then(name);
    }
    Some((date, message))
}

pub(super) fn peer_name(peer: &Peer) -> Option<String> {
    match peer {
        Peer::User(user) => Some(user.full_name()),
        peer => peer.name().map(str::to_owned),
    }
    .filter(|name| !name.is_empty())
}

pub(super) fn peer_photo_id(peer: &Peer) -> Option<i64> {
    match peer {
        Peer::User(user) => user.photo().map(|photo| photo.photo_id),
        Peer::Group(group) => group.photo().map(|photo| photo.photo_id),
        Peer::Channel(channel) => channel.photo().map(|photo| photo.photo_id),
        Peer::Community(community) => community.photo().map(|photo| photo.photo_id),
    }
}

pub(super) fn peer_color(peer: &Peer) -> Option<i32> {
    let color = match peer {
        Peer::User(user) => match &user.raw {
            tl::enums::User::User(raw) => raw.color.as_ref(),
            _ => None,
        },
        Peer::Channel(channel) => channel.raw.color.as_ref(),
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Channel(channel) => channel.color.as_ref(),
            _ => None,
        },
        Peer::Community(_) => None,
    };
    match color {
        Some(tl::enums::PeerColor::Color(color)) => color.color,
        _ => None,
    }
}

pub(super) fn peer_premium(peer: &Peer) -> bool {
    matches!(peer, Peer::User(user) if matches!(&user.raw, tl::enums::User::User(raw) if raw.premium))
}

/// Telegram Desktop shows the emoji status of Premium users and channels until it expires.
pub(super) fn peer_emoji_status(peer: &Peer) -> Option<i64> {
    let status = match peer {
        Peer::User(user) => match &user.raw {
            tl::enums::User::User(raw) => raw.emoji_status.as_ref(),
            _ => None,
        },
        Peer::Channel(channel) => channel.raw.emoji_status.as_ref(),
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Channel(channel) => channel.emoji_status.as_ref(),
            _ => None,
        },
        Peer::Community(_) => None,
    }?;
    emoji_status_document(status, stamp())
}

pub(super) fn emoji_status_document(status: &tl::enums::EmojiStatus, now: i64) -> Option<i64> {
    let (document_id, until) = match status {
        tl::enums::EmojiStatus::Empty => return None,
        tl::enums::EmojiStatus::Status(status) => (status.document_id, status.until),
        tl::enums::EmojiStatus::Collectible(status) => (status.document_id, status.until),
        _ => return None,
    };
    until
        .is_none_or(|until| i64::from(until) > now)
        .then_some(document_id)
}

pub(super) fn peer_text_badge(peer: &Peer) -> Option<crate::session::PeerTextBadge> {
    use crate::session::PeerTextBadge;
    let (scam, fake) = match peer {
        Peer::User(user) => match &user.raw {
            tl::enums::User::User(raw) => (raw.scam, raw.fake),
            _ => (false, false),
        },
        Peer::Channel(channel) => (channel.raw.scam, channel.raw.fake),
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Channel(channel) => (channel.scam, channel.fake),
            _ => (false, false),
        },
        Peer::Community(_) => (false, false),
    };
    if scam {
        Some(PeerTextBadge::Scam)
    } else if fake {
        Some(PeerTextBadge::Fake)
    } else {
        None
    }
}

pub(super) fn peer_verified(peer: &Peer) -> bool {
    match peer {
        Peer::User(user) => matches!(&user.raw, tl::enums::User::User(raw) if raw.verified),
        Peer::Channel(channel) => channel.raw.verified,
        Peer::Group(group) => {
            matches!(&group.raw, tl::enums::Chat::Channel(channel) if channel.verified)
        }
        Peer::Community(_) => false,
    }
}

pub(super) fn project_folder_icon_from_emoticon(emoticon: Option<&str>) -> FolderIcon {
    match emoticon.map(str::trim) {
        Some("💬" | "All") => FolderIcon::All,
        Some("👤" | "Private") => FolderIcon::Private,
        Some("👥" | "Groups") => FolderIcon::Group,
        Some("📢" | "Channels") => FolderIcon::Channels,
        Some("🤖" | "Bots") => FolderIcon::Bots,
        Some("✅" | "Unread") => FolderIcon::Unread,
        Some("🔔" | "Unmuted") => FolderIcon::Unmuted,
        Some("🐱" | "Cat") => FolderIcon::Cat,
        Some("⭐" | "Star") => FolderIcon::Favorite,
        Some("❤️" | "❤" | "Love") => FolderIcon::Love,
        Some("💼" | "Work") => FolderIcon::Work,
        Some("🎓" | "Study") => FolderIcon::Study,
        Some("🎮" | "Game") => FolderIcon::Game,
        Some("👑" | "Crown") => FolderIcon::Crown,
        _ => FolderIcon::Custom,
    }
}

fn project_folder_icon(filter: &tl::types::DialogFilter) -> FolderIcon {
    let explicit = project_folder_icon_from_emoticon(filter.emoticon.as_deref());
    if explicit != FolderIcon::Custom {
        return explicit;
    }
    let only_private = (filter.contacts || filter.non_contacts)
        && !filter.groups
        && !filter.broadcasts
        && !filter.bots;
    if only_private {
        return FolderIcon::Private;
    }
    if filter.groups
        && !filter.contacts
        && !filter.non_contacts
        && !filter.broadcasts
        && !filter.bots
    {
        return FolderIcon::Group;
    }
    if filter.broadcasts
        && !filter.contacts
        && !filter.non_contacts
        && !filter.groups
        && !filter.bots
    {
        return FolderIcon::Channels;
    }
    if filter.bots
        && !filter.contacts
        && !filter.non_contacts
        && !filter.groups
        && !filter.broadcasts
    {
        return FolderIcon::Bots;
    }
    if filter.exclude_read {
        return FolderIcon::Unread;
    }
    if filter.exclude_muted {
        return FolderIcon::Unmuted;
    }
    FolderIcon::Custom
}

pub(super) fn peer_status(peer: &Peer) -> PeerStatus {
    match peer {
        Peer::User(user) => match &user.raw {
            tl::enums::User::User(raw) => project_user_status(raw.status.as_ref()),
            _ => PeerStatus::Unknown,
        },
        _ => PeerStatus::Unknown,
    }
}

pub(super) fn peer_participants_count(peer: &Peer) -> Option<i32> {
    match peer {
        Peer::Channel(channel) => channel.raw.participants_count,
        Peer::Group(group) => match &group.raw {
            tl::enums::Chat::Chat(chat) => Some(chat.participants_count),
            tl::enums::Chat::Channel(channel) => channel.participants_count,
            _ => None,
        },
        _ => None,
    }
}

pub(super) async fn cache_peers(
    client: &Client,
    session: &MemorySession,
    users: Vec<tl::enums::User>,
    chats: Vec<tl::enums::Chat>,
) -> Result<HashMap<PeerId, Peer>> {
    let mut peers = HashMap::with_capacity(users.len() + chats.len());
    for user in users {
        session.cache_peer(PeerInfo::from(&user)).await?;
        let peer = Peer::User(User::from_raw(client, user));
        peers.insert(peer.id(), peer);
    }
    for chat in chats {
        session.cache_peer(PeerInfo::from(&chat)).await?;
        let peer = Peer::from_raw(client, chat);
        peers.insert(peer.id(), peer);
    }
    Ok(peers)
}

impl Record {
    fn new(peer: Peer) -> Self {
        Self {
            peer,
            dialog: None,
            top_id: 0,
            preview: String::new(),
            date: 0,
            top_outgoing: false,
            top_sender: None,
            pin_order: None,
            notifications: None,
            notification_revision: 0,
        }
    }

    pub(super) fn archived(&self) -> bool {
        self.dialog.as_ref().and_then(|dialog| dialog.folder_id) == Some(1)
    }

    pub(super) fn unread_state(&self) -> Option<UnreadState> {
        let dialog = self.dialog.as_ref()?;
        Some(UnreadState {
            top: dialog.top_message,
            has_messages: dialog.unread_count > 0,
            marked: dialog.unread_mark,
        })
    }

    pub(super) fn is_self(&self) -> bool {
        matches!(&self.peer, Peer::User(user) if user.is_self())
    }

    fn notification_scope(&self) -> Scope {
        match self.peer {
            Peer::User(_) => Scope::Users,
            Peer::Group(ref group)
                if matches!(
                    group.raw,
                    tl::enums::Chat::Chat(_)
                        | tl::enums::Chat::Forbidden(_)
                        | tl::enums::Chat::Empty(_)
                ) || group.is_megagroup() =>
            {
                Scope::Groups
            }
            _ => Scope::Broadcasts,
        }
    }

    fn project(
        &self,
        folders: &[tl::enums::DialogFilter],
        defaults: Option<&Settings>,
        now: i64,
    ) -> Dialog {
        let (muted_until, notification_sound) =
            notifications::effective(self.notifications.as_ref(), defaults, now);
        let muted_until = if self.is_self() { None } else { muted_until };
        let title = match &self.peer {
            Peer::User(user) if user.is_self() => "Saved Messages".into(),
            Peer::User(user) if user.deleted() => "Deleted Account".into(),
            Peer::User(user) => user.full_name(),
            peer => peer.name().unwrap_or_default().into(),
        };
        let usernames = self
            .peer
            .usernames()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut positions = HashMap::new();
        let archived = self.archived();
        let order = (i64::from(self.date.max(0)) << 31) + i64::from(self.top_id.max(0));
        if self.dialog.is_some() {
            positions.insert(
                if archived {
                    ChatList::Archive
                } else {
                    ChatList::Main
                },
                self.pin_order.unwrap_or_else(|| {
                    if self.dialog.as_ref().is_some_and(|dialog| dialog.pinned) {
                        PINNED_ORDER - i64::from(i32::MAX)
                    } else {
                        order
                    }
                }),
            );
        }
        let unread = self
            .dialog
            .as_ref()
            .map_or(0, |dialog| dialog.unread_count.max(0) as u64);
        for filter in folders {
            if let Some((folder, rank)) = self.filter_position(filter, muted_until.is_some()) {
                positions.insert(ChatList::Folder(folder), rank.unwrap_or(order));
            }
        }
        let revoke = match &self.peer {
            Peer::User(user) => match &user.raw {
                tl::enums::User::User(raw)
                    if !raw.is_self && !raw.deleted && (!raw.bot || raw.support) =>
                {
                    Some(RevokePeer::User {
                        first_name: user.first_name().unwrap_or(&title).to_owned(),
                    })
                }
                _ => None,
            },
            Peer::Group(group) => match &group.raw {
                tl::enums::Chat::Chat(chat) => Some(RevokePeer::Group {
                    can_delete_incoming: chat.creator
                        || chat.admin_rights.as_ref().is_some_and(|rights| {
                            let tl::enums::ChatAdminRights::Rights(rights) = rights;
                            rights.delete_messages
                        }),
                }),
                _ => None,
            },
            _ => None,
        };
        let channel = match &self.peer {
            Peer::Channel(channel) => Some(&channel.raw),
            Peer::Group(group) => match &group.raw {
                tl::enums::Chat::Channel(channel) => Some(channel),
                _ => None,
            },
            _ => None,
        };
        let notification_peer_available = match &self.peer {
            Peer::User(user) => !user.deleted() && matches!(user.raw, tl::enums::User::User(_)),
            Peer::Group(group) => match &group.raw {
                tl::enums::Chat::Chat(chat) => !chat.deactivated,
                tl::enums::Chat::Channel(_) => true,
                _ => false,
            },
            Peer::Channel(_) => true,
            Peer::Community(_) => false,
        };
        let link_username = channel.and_then(|channel| {
            channel.username.clone().or_else(|| {
                channel.usernames.as_ref()?.iter().find_map(|username| {
                    let tl::enums::Username::Username(username) = username;
                    username.active.then(|| username.username.clone())
                })
            })
        });
        let sharing_restricted = match (&self.peer, channel) {
            (_, Some(channel)) => channel.noforwards,
            (Peer::Group(group), None) => match &group.raw {
                tl::enums::Chat::Chat(chat) => chat.noforwards,
                _ => true,
            },
            (Peer::User(_), None) => false,
            _ => true,
        };
        let community = matches!(self.peer, Peer::Community(_));
        let reserved = matches!(&self.peer, Peer::User(user) if user.is_self())
            || self.peer.id() == PeerId::user_unchecked(777000);
        let outgoing_always_read = self.is_self()
            || matches!(&self.peer, Peer::User(user) if user.is_bot())
            || matches!(&self.peer, Peer::Group(group)
                if matches!(&group.raw, tl::enums::Chat::Chat(chat) if chat.migrated_to.is_some()))
            || channel.is_some_and(|channel| !channel.megagroup);
        let can_receive_forwards = match (&self.peer, channel) {
            (Peer::User(user), _) => !user.deleted(),
            (_, Some(channel)) if !channel.forum && !channel.monoforum && !channel.left => {
                let admin = channel.admin_rights.as_ref().map(|rights| {
                    let tl::enums::ChatAdminRights::Rights(rights) = rights;
                    rights
                });
                channel.creator
                    || if channel.broadcast {
                        admin.is_some_and(|rights| rights.post_messages)
                    } else {
                        !send_restricted(channel.banned_rights.as_ref())
                            && (admin.is_some()
                                || !send_restricted(channel.default_banned_rights.as_ref()))
                    }
            }
            (Peer::Group(group), None) => matches!(&group.raw, tl::enums::Chat::Chat(chat)
                if !chat.left && !chat.deactivated && chat.migrated_to.is_none()
                    && (chat.creator || chat.admin_rights.is_some()
                        || !send_restricted(chat.default_banned_rights.as_ref()))),
            _ => false,
        };
        // Same rules as forwarding targets, but forum and direct-message channels
        // still accept messages in their topics.
        let can_send = match (&self.peer, channel) {
            (Peer::User(user), _) => !user.deleted(),
            (_, Some(channel)) if !channel.left => {
                let admin = channel.admin_rights.as_ref().map(|rights| {
                    let tl::enums::ChatAdminRights::Rights(rights) = rights;
                    rights
                });
                channel.creator
                    || if channel.broadcast {
                        admin.is_some_and(|rights| rights.post_messages)
                    } else {
                        !send_restricted(channel.banned_rights.as_ref())
                            && (admin.is_some()
                                || !send_restricted(channel.default_banned_rights.as_ref()))
                    }
            }
            _ => can_receive_forwards,
        };
        let left = channel.is_some_and(|channel| channel.left);
        let message_pin_peer = match (&self.peer, channel) {
            (Peer::User(user), _) if !user.deleted() => {
                if user.is_self() {
                    Some(MessagePinPeer::Shared)
                } else {
                    Some(MessagePinPeer::Private(
                        user.first_name().unwrap_or(&title).to_owned(),
                    ))
                }
            }
            (_, Some(channel)) if !channel.left && !channel.monoforum => {
                let admin = channel.admin_rights.as_ref().map(|rights| {
                    let tl::enums::ChatAdminRights::Rights(rights) = rights;
                    rights
                });
                if channel.megagroup {
                    let can_pin = channel.creator
                        || admin.is_some_and(|rights| rights.pin_messages)
                        || (link_username.is_none()
                            && !pin_restricted(channel.banned_rights.as_ref())
                            && !pin_restricted(channel.default_banned_rights.as_ref()));
                    can_pin.then_some(MessagePinPeer::Group)
                } else {
                    (channel.creator || admin.is_some_and(|rights| rights.edit_messages))
                        .then_some(MessagePinPeer::Shared)
                }
            }
            (Peer::Group(group), None) => match &group.raw {
                tl::enums::Chat::Chat(chat)
                    if !chat.left && !chat.deactivated && chat.migrated_to.is_none() =>
                {
                    let can_pin = chat.creator
                        || !pin_restricted(chat.default_banned_rights.as_ref())
                        || chat.admin_rights.as_ref().is_some_and(|rights| {
                            let tl::enums::ChatAdminRights::Rights(rights) = rights;
                            rights.pin_messages
                        });
                    can_pin.then_some(MessagePinPeer::Group)
                }
                _ => None,
            },
            _ => None,
        };
        let kind = match &self.peer {
            Peer::User(user) if user.is_bot() => ChatKind::Bot,
            Peer::User(_) => ChatKind::User,
            Peer::Group(_) => ChatKind::Group,
            Peer::Channel(ch) if ch.raw.broadcast => ChatKind::Channel,
            Peer::Channel(_) | Peer::Community(_) => ChatKind::Group,
        };
        Dialog {
            title,
            positions,
            unread,
            unread_mark: self
                .dialog
                .as_ref()
                .is_some_and(|dialog| dialog.unread_mark),
            can_archive: !community && (!reserved || archived),
            can_pin: !community,
            can_unpin_all_messages: message_pin_peer.is_some()
                && !channel.is_some_and(|channel| channel.forum),
            message_pin_peer,
            can_change_unread: !community && !channel.is_some_and(|channel| channel.forum),
            can_change_notifications: notification_peer_available
                && !community
                && !self.is_self()
                && !channel.is_some_and(|channel| channel.forum),
            muted_until,
            notification_sound,
            notification_override: self
                .notifications
                .as_ref()
                .and_then(|settings| settings.mute_until),
            read_outbox_through: self
                .dialog
                .as_ref()
                .map_or(0, |dialog| dialog.read_outbox_max_id),
            read_inbox_through: self
                .dialog
                .as_ref()
                .map_or(0, |dialog| dialog.read_inbox_max_id),
            top_message: self.top_id,
            top_message_date: self.date,
            top_message_outgoing: self.top_outgoing,
            top_message_sender: self.top_sender.clone(),
            kind,
            outgoing_always_read,
            preview: self.preview.clone(),
            usernames,
            revoke,
            sharing_restricted,
            broadcast: channel.is_some_and(|channel| channel.broadcast),
            is_self: self.is_self(),
            can_receive_forwards,
            link_username,
            avatar_photo_id: peer_photo_id(&self.peer),
            verified: peer_verified(&self.peer),
            premium: peer_premium(&self.peer),
            emoji_status: peer_emoji_status(&self.peer),
            badge: peer_text_badge(&self.peer),
            color: peer_color(&self.peer),
            status: peer_status(&self.peer),
            participants_count: peer_participants_count(&self.peer),
            can_send,
            left,
        }
    }

    fn filter_position(
        &self,
        filter: &tl::enums::DialogFilter,
        muted: bool,
    ) -> Option<(i32, Option<i64>)> {
        use tl::enums::DialogFilter as Filter;
        let peer = self.peer.id();
        let is_match = |input: &tl::enums::InputPeer| match input {
            tl::enums::InputPeer::Empty => false,
            tl::enums::InputPeer::PeerSelf => {
                matches!(&self.peer, Peer::User(user) if user.is_self())
            }
            input => PeerRef::from(input).id == peer,
        };
        let includes = |peers: &[tl::enums::InputPeer]| peers.iter().any(is_match);
        let pinned = |peers: &[tl::enums::InputPeer]| {
            peers
                .iter()
                .position(is_match)
                .map(|index| PINNED_ORDER - index as i64)
        };
        match filter {
            Filter::Default => None,
            Filter::Chatlist(filter) => {
                let rank = pinned(&filter.pinned_peers);
                (rank.is_some() || includes(&filter.include_peers)).then_some((filter.id, rank))
            }
            Filter::Filter(filter) => {
                if includes(&filter.exclude_peers) {
                    return None;
                }
                let rank = pinned(&filter.pinned_peers);
                if rank.is_some() || includes(&filter.include_peers) {
                    return Some((filter.id, rank));
                }
                let dialog = self.dialog.as_ref()?;
                let kind = match &self.peer {
                    Peer::User(user) if user.is_bot() => filter.bots,
                    Peer::User(user) if user.contact() => filter.contacts,
                    Peer::User(_) => filter.non_contacts,
                    Peer::Group(_) => filter.groups,
                    Peer::Channel(_) => filter.broadcasts,
                    Peer::Community(_) => false,
                };
                let mention = dialog.unread_mentions_count > 0;
                let unread = dialog.unread_count > 0 || dialog.unread_mark || mention;
                let archived = self.archived();
                (kind
                    && (!filter.exclude_archived || !archived)
                    && (!filter.exclude_read || unread)
                    && (!filter.exclude_muted || !muted || (mention && !archived)))
                    .then_some((filter.id, rank))
            }
        }
    }
}

fn pin_restricted(rights: Option<&tl::enums::ChatBannedRights>) -> bool {
    rights.is_some_and(|rights| {
        let tl::enums::ChatBannedRights::Rights(rights) = rights;
        rights.pin_messages
    })
}

fn send_restricted(rights: Option<&tl::enums::ChatBannedRights>) -> bool {
    rights.is_some_and(|rights| {
        let tl::enums::ChatBannedRights::Rights(rights) = rights;
        rights.send_messages
    })
}

impl Dialogs {
    pub(super) async fn register_saved_messages(
        &mut self,
        user: User,
        session: &MemorySession,
        events: &Sender<Event>,
    ) -> Result<i64> {
        let peer = user.id();
        session.cache_peer(PeerInfo::from(&user.raw)).await?;
        self.records
            .entry(peer)
            .or_insert_with(|| Record::new(Peer::User(user)));
        self.emit(peer, events).await?;
        Ok(id(peer))
    }

    pub async fn read_inbox(
        &mut self,
        peer: PeerId,
        max_id: i32,
        still_unread: Option<i32>,
        events: &Sender<Event>,
    ) -> Result<bool> {
        let Some(dialog) = self
            .records
            .get_mut(&peer)
            .and_then(|row| row.dialog.as_mut())
        else {
            return Ok(false);
        };
        if max_id < dialog.read_inbox_max_id
            || (max_id == dialog.read_inbox_max_id && still_unread.is_none())
        {
            return Ok(true);
        }
        let unread = still_unread.unwrap_or({
            if max_id >= dialog.top_message {
                0
            } else {
                dialog.unread_count
            }
        });
        if max_id != dialog.read_inbox_max_id || unread != dialog.unread_count {
            dialog.read_inbox_max_id = max_id;
            dialog.unread_count = unread;
            self.emit(peer, events).await?;
        }
        Ok(true)
    }

    pub async fn read_outbox(
        &mut self,
        peer: PeerId,
        max_id: i32,
        events: &Sender<Event>,
    ) -> Result<bool> {
        let Some(dialog) = self
            .records
            .get_mut(&peer)
            .and_then(|row| row.dialog.as_mut())
        else {
            return Ok(false);
        };
        if max_id > dialog.read_outbox_max_id {
            dialog.read_outbox_max_id = max_id;
            self.emit(peer, events).await?;
        }
        Ok(true)
    }

    pub async fn emit(&mut self, peer: PeerId, events: &Sender<Event>) -> Result<()> {
        if let Some(record) = self.records.get(&peer) {
            let defaults =
                self.notification_defaults[record.notification_scope() as usize].as_ref();
            let dialog = record.project(&self.folders, defaults, stamp());
            if let Some(until) = dialog.muted_until.filter(|&until| until != i32::MAX) {
                self.mute_expiries.insert(peer, until);
                self.next_mute_expiry = Some(
                    self.next_mute_expiry
                        .map_or(until, |current| current.min(until)),
                );
            } else {
                self.mute_expiries.remove(&peer);
            }
            events
                .send(Event::Dialog {
                    id: id(peer),
                    dialog,
                })
                .await?;
        }
        Ok(())
    }

    pub async fn expire_mutes(&mut self, events: &Sender<Event>) -> Result<()> {
        let now = stamp();
        for scope in Scope::ALL {
            let index = scope as usize;
            if self.notification_default_expiry[index].is_some_and(|until| i64::from(until) <= now)
            {
                self.notification_default_expiry[index] = None;
                if let Some(settings) = &self.notification_defaults[index] {
                    events
                        .send(Event::NotificationDefaults(
                            scope,
                            Some(notifications::project_defaults(settings)),
                        ))
                        .await?;
                }
            }
        }
        if self
            .next_mute_expiry
            .is_none_or(|until| i64::from(until) > now)
        {
            return Ok(());
        }
        let mut expired = Vec::new();
        self.mute_expiries.retain(|&peer, &mut until| {
            if i64::from(until) <= now {
                expired.push(peer);
                false
            } else {
                true
            }
        });
        self.next_mute_expiry = self.mute_expiries.values().copied().min();
        for peer in expired {
            self.emit(peer, events).await?;
        }
        Ok(())
    }

    pub fn mute_expiry_delay(&self) -> Option<Duration> {
        self.notification_default_expiry
            .iter()
            .copied()
            .flatten()
            .chain(self.next_mute_expiry)
            .min()
            .map(|until| {
                let seconds = (i64::from(until) - stamp()).clamp(0, 86400) as u64;
                Duration::from_secs(seconds)
            })
    }

    pub async fn set_notification_defaults(
        &mut self,
        scope: Scope,
        settings: Settings,
        initial: bool,
        events: &Sender<Event>,
    ) -> Result<()> {
        let entry = &mut self.notification_defaults[scope as usize];
        if initial && entry.is_some() {
            return Ok(());
        }
        let defaults = notifications::project_defaults(&settings);
        self.notification_default_expiry[scope as usize] = defaults
            .muted_until
            .filter(|&until| until != i32::MAX && i64::from(until) > stamp());
        events
            .send(Event::NotificationDefaults(scope, Some(defaults)))
            .await?;
        *entry = Some(settings);
        self.notification_default_revisions[scope as usize] += 1;
        let peers: Vec<_> = self
            .records
            .iter()
            .filter(|(_, row)| row.notification_scope() == scope)
            .map(|(&peer, _)| peer)
            .collect();
        for peer in peers {
            self.emit(peer, events).await?;
        }
        Ok(())
    }

    pub async fn set_notifications(
        &mut self,
        peer: PeerId,
        settings: Settings,
        events: &Sender<Event>,
    ) -> Result<()> {
        if let Some(row) = self.records.get_mut(&peer) {
            self.notification_revision += 1;
            row.notifications = Some(settings);
            row.notification_revision = self.notification_revision;
            self.emit(peer, events).await?;
        }
        Ok(())
    }

    pub async fn apply_notification_exceptions(
        &mut self,
        client: &Client,
        session: &MemorySession,
        scope: Scope,
        revision: u64,
        updates: tl::enums::Updates,
        events: &Sender<Event>,
    ) -> Result<()> {
        use tl::enums::{NotifyPeer, Update, Updates};
        let (updates, users, chats) = match updates {
            Updates::Updates(updates) => (updates.updates, updates.users, updates.chats),
            Updates::Combined(updates) => (updates.updates, updates.users, updates.chats),
            Updates::UpdateShort(update) => (vec![update.update], Vec::new(), Vec::new()),
            _ => bail!("Telegram returned an unsupported notification exception response"),
        };
        let mut peers = cache_peers(client, session, users, chats).await?;
        for update in updates {
            let Update::NotifySettings(update) = update else {
                continue;
            };
            let NotifyPeer::Peer(peer) = update.peer else {
                continue;
            };
            let peer = PeerId::from(&peer.peer);
            if !self.records.contains_key(&peer)
                && let Some(value) = peers.remove(&peer)
            {
                self.records.insert(peer, Record::new(value));
            }
            if self.records.get(&peer).is_some_and(|record| {
                record.notification_scope() == scope && record.notification_revision <= revision
            }) {
                let tl::enums::PeerNotifySettings::Settings(settings) = update.notify_settings;
                self.set_notifications(peer, settings, events).await?;
            }
        }
        Ok(())
    }

    pub async fn load_filters(
        &mut self,
        client: &Client,
        session: &MemorySession,
        events: &Sender<Event>,
    ) -> Result<()> {
        let tl::enums::messages::DialogFilters::Filters(filters) = client
            .invoke(&tl::functions::messages::GetDialogFilters {})
            .await?;
        self.folders = filters.filters;
        events
            .send(Event::FolderDefinitions(
                self.folders
                    .iter()
                    .filter_map(super::folders::project)
                    .collect(),
            ))
            .await?;
        let mut entries = Vec::new();
        let mut main = 0;
        let mut explicit = Vec::new();
        for filter in &self.folders {
            use tl::enums::DialogFilter as Filter;
            let (id, title, icon, pinned, include) = match filter {
                Filter::Default => {
                    main = entries.len();
                    continue;
                }
                Filter::Filter(filter) => (
                    filter.id,
                    &filter.title,
                    project_folder_icon(filter),
                    &filter.pinned_peers,
                    &filter.include_peers,
                ),
                Filter::Chatlist(filter) => (
                    filter.id,
                    &filter.title,
                    project_folder_icon_from_emoticon(filter.emoticon.as_deref()),
                    &filter.pinned_peers,
                    &filter.include_peers,
                ),
            };
            let tl::enums::TextWithEntities::Entities(title) = title;
            entries.push((ChatList::Folder(id), title.text.clone(), icon));
            explicit.extend(
                pinned
                    .iter()
                    .chain(include)
                    .filter(|input| {
                        !matches!(
                            input,
                            tl::enums::InputPeer::Empty | tl::enums::InputPeer::PeerSelf
                        )
                    })
                    .map(PeerRef::from)
                    .filter(|peer| !self.records.contains_key(&peer.id)),
            );
        }
        events.send(Event::Folders(entries, main)).await?;
        let peers: Vec<_> = self.records.keys().copied().collect();
        for peer in peers {
            self.emit(peer, events).await?;
        }
        explicit.sort_unstable_by_key(|peer| id(peer.id));
        explicit.dedup_by_key(|peer| peer.id);
        for batch in explicit.chunks(50) {
            self.refresh(
                client,
                session,
                &batch.iter().map(|peer| peer.id).collect::<Vec<_>>(),
                events,
                Some(batch),
            )
            .await?;
        }
        Ok(())
    }

    async fn ingest(
        &mut self,
        client: &Client,
        session: &MemorySession,
        wire: WireDialogs,
        source: DialogSource,
        events: &Sender<Event>,
    ) -> Result<Option<(i32, i32, PeerRef)>> {
        let (dialogs, messages, users, chats) = wire;
        let mut peers = cache_peers(client, session, users, chats).await?;
        let mut previews: HashMap<_, _> = messages
            .iter()
            .filter_map(|raw| project_message_with_peers(raw, &peers))
            .map(|(date, message)| {
                (
                    (message.chat, message.id),
                    (
                        date,
                        message.text,
                        message.outgoing,
                        if message.regular && !message.outgoing && !message.post {
                            message.sender_name
                        } else {
                            None
                        },
                    ),
                )
            })
            .collect();
        let mut tail = None;
        let mut seen = Vec::with_capacity(dialogs.len());
        for (index, dialog) in dialogs.into_iter().enumerate() {
            let tl::enums::Dialog::Dialog(mut dialog) = dialog else {
                continue;
            };
            let peer_id = PeerId::from(&dialog.peer);
            if let DialogSource::Page(list) | DialogSource::Pinned(list) = source {
                dialog.folder_id = Some(if list == ChatList::Archive { 1 } else { 0 });
            }
            if let Some(peer) = peers.remove(&peer_id) {
                self.records
                    .entry(peer_id)
                    .and_modify(|record| record.peer = peer.clone())
                    .or_insert_with(|| Record::new(peer));
            }
            let Some(record) = self.records.get_mut(&peer_id) else {
                continue;
            };
            let top = dialog.top_message;
            if let Some(previous) = &record.dialog {
                dialog.read_outbox_max_id =
                    dialog.read_outbox_max_id.max(previous.read_outbox_max_id);
                if dialog.read_inbox_max_id < previous.read_inbox_max_id {
                    dialog.read_inbox_max_id = previous.read_inbox_max_id;
                    if top <= dialog.read_inbox_max_id {
                        dialog.unread_count = 0;
                    } else if top == previous.top_message {
                        dialog.unread_count = previous.unread_count;
                    }
                }
            }
            let preview = previews.remove(&(id(peer_id), i64::from(top)));
            if let Some((date, text, outgoing, sender_name)) = preview {
                record.date = date;
                record.preview = text;
                record.top_outgoing = outgoing;
                record.top_sender = sender_name;
                if let Some(reference) = session.peer_ref(peer_id).await? {
                    tail = Some((date, top, reference));
                }
            } else if record.top_id != top {
                record.date = 0;
                record.preview.clear();
                record.top_outgoing = false;
                record.top_sender = None;
            }
            if matches!(source, DialogSource::Pinned(_)) {
                record.pin_order = Some(PINNED_ORDER - index as i64);
            } else if !dialog.pinned || record.archived() != (dialog.folder_id == Some(1)) {
                record.pin_order = None;
            }
            record.top_id = top;
            let tl::enums::PeerNotifySettings::Settings(settings) = &dialog.notify_settings;
            self.notification_revision += 1;
            record.notifications = Some(settings.clone());
            record.notification_revision = self.notification_revision;
            record.dialog = Some(dialog);
            seen.push(peer_id);
        }
        for peer_id in peers.into_keys().chain(seen) {
            if self.records.contains_key(&peer_id) {
                self.emit(peer_id, events).await?;
            }
        }
        Ok(tail)
    }

    pub async fn load_list(
        &mut self,
        client: &Client,
        session: &MemorySession,
        list: ChatList,
        events: &Sender<Event>,
    ) -> Result<PageState> {
        let physical = match list {
            ChatList::Folder(_) if self.main.complete => ChatList::Archive,
            ChatList::Folder(_) => ChatList::Main,
            list => list,
        };
        let archive = physical == ChatList::Archive;
        if !self.cursor(physical).pins_loaded {
            self.load_pins(client, session, physical, events).await?;
        }
        let cursor = self.cursor(physical);
        if !cursor.complete {
            let (offset_date, offset_id, offset_peer) = cursor
                .position
                .map_or((0, 0, tl::enums::InputPeer::Empty), |(date, id, peer)| {
                    (date, id, peer.into())
                });
            let response = client
                .invoke(&tl::functions::messages::GetDialogs {
                    exclude_pinned: true,
                    folder_id: Some(i32::from(archive)),
                    offset_date,
                    offset_id,
                    offset_peer,
                    limit: PAGE_SIZE,
                    hash: 0,
                })
                .await?;
            use tl::enums::messages::Dialogs as Wire;
            let (complete, wire) = match response {
                Wire::Dialogs(data) => {
                    (true, (data.dialogs, data.messages, data.users, data.chats))
                }
                Wire::Slice(data) => (false, (data.dialogs, data.messages, data.users, data.chats)),
                Wire::NotModified(_) => bail!("Telegram returned a cached dialog response."),
            };
            let previous = self.cursor(physical).position;
            let next = self
                .ingest(client, session, wire, DialogSource::Page(physical), events)
                .await?;
            let cursor = self.cursor(physical);
            cursor.complete = complete || next.is_none();
            if !cursor.complete && previous == next {
                bail!("The Telegram dialog cursor did not advance.");
            }
            cursor.position = next;
        }
        let complete = match list {
            ChatList::Folder(_) => self.main.complete && self.archive.complete,
            _ => self.cursor(physical).complete,
        };
        Ok(if complete {
            PageState::Complete
        } else {
            PageState::Available
        })
    }

    fn cursor(&mut self, list: ChatList) -> &mut Cursor {
        if list == ChatList::Archive {
            &mut self.archive
        } else {
            &mut self.main
        }
    }

    pub async fn load_pins(
        &mut self,
        client: &Client,
        session: &MemorySession,
        list: ChatList,
        events: &Sender<Event>,
    ) -> Result<()> {
        let tl::enums::messages::PeerDialogs::Dialogs(data) = client
            .invoke(&tl::functions::messages::GetPinnedDialogs {
                folder_id: i32::from(list == ChatList::Archive),
            })
            .await?;
        let cleared: Vec<_> = self
            .records
            .iter_mut()
            .filter(|(_, row)| row.archived() == (list == ChatList::Archive))
            .filter_map(|(&peer, row)| {
                let was_pinned = row.pin_order.take().is_some();
                let server_pin = row
                    .dialog
                    .as_mut()
                    .is_some_and(|dialog| std::mem::replace(&mut dialog.pinned, false));
                (was_pinned || server_pin).then_some(peer)
            })
            .collect();
        self.ingest(
            client,
            session,
            (data.dialogs, data.messages, data.users, data.chats),
            DialogSource::Pinned(list),
            events,
        )
        .await?;
        self.cursor(list).pins_loaded = true;
        for peer in cleared {
            self.emit(peer, events).await?;
        }
        Ok(())
    }

    pub async fn refresh(
        &mut self,
        client: &Client,
        session: &MemorySession,
        peers: &[PeerId],
        events: &Sender<Event>,
        explicit: Option<&[PeerRef]>,
    ) -> Result<()> {
        let mut inputs = Vec::new();
        for (index, &peer) in peers.iter().enumerate() {
            let reference = match explicit {
                Some(refs) => Some(refs[index]),
                None => session.peer_ref(peer).await?,
            };
            if let Some(reference) = reference {
                inputs.push(
                    tl::types::InputDialogPeer {
                        peer: reference.into(),
                    }
                    .into(),
                );
            }
        }
        if inputs.is_empty() {
            return Ok(());
        }
        let tl::enums::messages::PeerDialogs::Dialogs(data) = client
            .invoke(&tl::functions::messages::GetPeerDialogs { peers: inputs })
            .await?;
        let removed: Vec<_> = peers
            .iter()
            .copied()
            .filter(|peer| {
                !data.dialogs.iter().any(|dialog| {
                    matches!(dialog,
                tl::enums::Dialog::Dialog(dialog) if PeerId::from(&dialog.peer) == *peer)
                })
            })
            .collect();
        let wire = (data.dialogs, data.messages, data.users, data.chats);
        let missing_peers = if explicit.is_some() {
            cache_peers(client, session, wire.2.clone(), wire.3.clone()).await?
        } else {
            HashMap::new()
        };
        self.ingest(client, session, wire, DialogSource::Peer, events)
            .await?;
        for peer in removed {
            if let Some(record) = self.records.get_mut(&peer) {
                let notifications = record.notifications.take();
                let notification_revision = record.notification_revision;
                *record = Record::new(missing_peers.get(&peer).unwrap_or(&record.peer).clone());
                record.notifications = notifications;
                record.notification_revision = notification_revision;
            } else if let Some(value) = missing_peers.get(&peer) {
                self.records.insert(peer, Record::new(value.clone()));
            }
            self.emit(peer, events).await?;
        }
        Ok(())
    }

    pub async fn search_results(
        &mut self,
        client: &Client,
        session: &MemorySession,
        found: tl::types::contacts::Found,
        events: &Sender<Event>,
    ) -> Result<Vec<i64>> {
        let mut peers = cache_peers(client, session, found.users, found.chats).await?;
        let mut results = Vec::new();
        for peer in found
            .my_results
            .iter()
            .chain(&found.results)
            .map(PeerId::from)
        {
            if let Some(value) = peers.remove(&peer) {
                self.records
                    .entry(peer)
                    .and_modify(|record| record.peer = value.clone())
                    .or_insert_with(|| Record::new(value));
            }
            if self.records.contains_key(&peer) {
                self.emit(peer, events).await?;
                results.push(id(peer));
            }
        }
        Ok(results)
    }

    /// A profile opened from a group can have no dialog or sidebar position yet.
    pub(super) async fn register_profile_peer(
        &mut self,
        peer: Peer,
        events: &Sender<Event>,
    ) -> Result<()> {
        let id = peer.id();
        if let std::collections::hash_map::Entry::Vacant(slot) = self.records.entry(id) {
            slot.insert(Record::new(peer));
            self.emit(id, events).await?;
        }
        Ok(())
    }

    pub(super) async fn register_message_search_chats(
        &mut self,
        results: &[crate::session::MessageSearchResult],
        mut peers: HashMap<PeerId, Peer>,
        events: &Sender<Event>,
    ) -> Result<()> {
        for result in results {
            let Some(peer) = PeerId::from_bot_api_dialog_id(result.key.chat) else {
                continue;
            };
            if !self.records.contains_key(&peer)
                && let Some(value) = peers.remove(&peer)
            {
                self.records.insert(peer, Record::new(value));
                self.emit(peer, events).await?;
            }
        }
        Ok(())
    }
}

pub(super) async fn peer_ref(session: &MemorySession, chat: i64) -> Result<PeerRef> {
    let peer = PeerId::from_bot_api_dialog_id(chat).context("Invalid Telegram chat ID")?;
    let reference = match session.peer(peer).await? {
        Some(PeerInfo::User {
            is_self: Some(true),
            auth: None,
            ..
        }) => {
            // Grammers correlates messages against the numeric dialog ID.
            Some(peer.to_ambient_ref())
        }
        Some(info) => info.auth().map(|auth| PeerRef { id: peer, auth }),
        None => None,
    };
    reference.context("This Telegram chat is unavailable.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_amplitudes_cross_byte_boundaries() {
        let values = [31u8, 0, 17, 7, 30, 2, 1, 25];
        let packed = values
            .iter()
            .enumerate()
            .fold(0u64, |acc, (i, &v)| acc | (u64::from(v) << (5 * i)));
        assert_eq!(&*voice_samples(&packed.to_le_bytes()[..5]), &values);
        assert!(voice_samples(&[]).is_empty());
        assert_eq!(&*voice_samples(&[255]), &[31]);
    }

    #[test]
    fn commands_keep_utf16_offsets_and_original_spelling() {
        let raw = tl::enums::MessageEntity::BotCommand(tl::types::MessageEntityBotCommand {
            offset: 3,
            length: 10,
        });
        let result = project_entities("🙌 /Help@Name", Some(&[raw]), 0);
        assert_eq!(result.len(), 1);
        assert_eq!((result[0].start, result[0].end), (5, 15));
        assert_eq!(
            result[0].kind,
            TextEntityKind::BotCommand("/Help@Name".into())
        );
    }

    #[test]
    fn custom_emoji_entities_and_statuses_project_document_ids() {
        // "a😀b": the custom emoji covers the surrogate pair at UTF-16 offset 1.
        let projected = project_entities(
            "a😀b",
            Some(&[tl::enums::MessageEntity::CustomEmoji(
                tl::types::MessageEntityCustomEmoji {
                    offset: 1,
                    length: 2,
                    document_id: 77,
                },
            )]),
            0,
        );
        assert_eq!(projected.len(), 1);
        assert_eq!((projected[0].start, projected[0].end), (1, 5));
        assert_eq!(projected[0].kind, TextEntityKind::CustomEmoji(77));

        let status = |until| {
            tl::enums::EmojiStatus::Status(tl::types::EmojiStatus {
                document_id: 9,
                until,
            })
        };
        assert_eq!(emoji_status_document(&status(None), 100), Some(9));
        assert_eq!(emoji_status_document(&status(Some(101)), 100), Some(9));
        assert_eq!(emoji_status_document(&status(Some(100)), 100), None);
        assert_eq!(
            emoji_status_document(&tl::enums::EmojiStatus::Empty, 100),
            None
        );
    }

    #[tokio::test]
    async fn saved_messages_keeps_its_dialog_id_without_an_access_hash() {
        let session = MemorySession::default();
        for (id, is_self) in [(42, true), (43, false)] {
            session
                .cache_peer(PeerInfo::User {
                    id,
                    auth: None,
                    bot: Some(false),
                    is_self: Some(is_self),
                })
                .await
                .unwrap();
        }
        let saved = peer_ref(&session, 42).await.unwrap();
        assert_eq!(saved.id, PeerId::user_unchecked(42));
        assert!(peer_ref(&session, 43).await.is_err());
    }

    #[test]
    fn converts_utf16_entity_offsets_around_emojis_into_utf8_byte_ranges() {
        let text = "👍 hello @tg_user";
        assert_eq!(utf16_range_to_utf8(text, 3, 5), Some((5, 10)));
        assert_eq!(&text[5..10], "hello");

        let entities = [
            tl::enums::MessageEntity::Bold(tl::types::MessageEntityBold {
                offset: 3,
                length: 5,
            }),
            tl::enums::MessageEntity::Mention(tl::types::MessageEntityMention {
                offset: 9,
                length: 8,
            }),
        ];
        let projected = project_entities(text, Some(&entities), 0);
        assert_eq!(projected.len(), 2);
        assert_eq!(projected[0].kind, TextEntityKind::Bold);
        assert_eq!(&text[projected[0].start..projected[0].end], "hello");
        assert_eq!(projected[1].kind, TextEntityKind::Mention("tg_user".into()));
    }

    #[test]
    fn projects_message_reactions_and_user_status() {
        let reactions = tl::enums::MessageReactions::Reactions(tl::types::MessageReactions {
            min: false,
            can_see_list: false,
            reactions_as_tags: false,
            results: vec![
                tl::enums::ReactionCount::Count(tl::types::ReactionCount {
                    chosen_order: Some(0),
                    reaction: tl::enums::Reaction::Emoji(tl::types::ReactionEmoji {
                        emoticon: "🔥".into(),
                    }),
                    count: 4,
                }),
                tl::enums::ReactionCount::Count(tl::types::ReactionCount {
                    chosen_order: None,
                    reaction: tl::enums::Reaction::CustomEmoji(tl::types::ReactionCustomEmoji {
                        document_id: 5,
                    }),
                    count: 2,
                }),
            ],
            recent_reactions: None,
            top_reactors: None,
        });
        let mapped = project_reactions(Some(&reactions));
        assert_eq!(mapped.len(), 2);
        assert_eq!(mapped[0].id, ReactionId::Emoji("🔥".into()));
        assert_eq!(mapped[1].id, ReactionId::CustomEmoji(5));
        assert_eq!(mapped[0].count, 4);
        assert!(mapped[0].chosen);
        assert_eq!(
            project_user_status(Some(&tl::enums::UserStatus::Recently(
                tl::types::UserStatusRecently { by_me: false }
            ))),
            PeerStatus::Recently
        );
    }
}
