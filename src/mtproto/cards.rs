//! Telegram layer 233 message media and service actions.
use super::{PeerId, tl};
use crate::session::{ChecklistItem, MessageCard as Card};
use tl::enums::{
    Message, MessageAction as Action, MessageMedia as Media, PhoneCallDiscardReason as Reason,
};

fn location(geo: &tl::enums::GeoPoint, title: &str, address: &str) -> Card {
    let coordinates = match geo {
        tl::enums::GeoPoint::Point(p)
            if (-90.0..=90.0).contains(&p.lat) && (-180.0..=180.0).contains(&p.long) =>
        {
            Some(format!("{:.6},{:.6}", p.lat, p.long))
        }
        _ => None,
    };
    Card::Location {
        title: if title.is_empty() { "Location" } else { title }.into(),
        address: address.to_owned(),
        coordinates,
    }
}

fn call_title(call: &tl::types::MessageActionPhoneCall, outgoing: bool) -> String {
    let state = match (outgoing, &call.reason) {
        (true, Some(Reason::Missed)) => "Canceled",
        (true, _) => "Outgoing",
        (false, Some(Reason::Missed)) => "Missed",
        (false, Some(Reason::Busy)) => "Declined",
        _ => "Incoming",
    };
    format!("{state} {}", if call.video { "video call" } else { "call" })
}

pub(super) fn project(raw: &Message) -> Option<Card> {
    match raw {
        Message::Service(m) => match &m.action {
            Action::PhoneCall(c) => Some(Card::Call {
                title: call_title(c, m.out),
                duration: c.duration,
                video: c.video,
            }),
            _ => None,
        },
        Message::Message(m) => media(m.media.as_ref()?),
        _ => None,
    }
}

fn media(media: &Media) -> Option<Card> {
    let preview = |title: &str, description: &str, label: &str| Card::Preview {
        title: title.into(),
        description: description.into(),
        label: label.into(),
    };
    Some(match media {
        Media::Contact(c) => {
            let name = format!("{} {}", c.first_name.trim(), c.last_name.trim());
            let number = c.phone_number.trim();
            let phone = if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
                format!("+{number}")
            } else {
                number.into()
            };
            Card::Contact {
                name: if name.trim().is_empty() {
                    "Contact".into()
                } else {
                    name.trim().into()
                },
                phone,
                user: c.user_id,
            }
        }
        Media::Geo(g) => location(&g.geo, "Location", ""),
        Media::GeoLive(g) => location(&g.geo, "Live Location", ""),
        Media::Venue(v) => location(&v.geo, &v.title, &v.address),
        Media::Dice(d) => Card::Dice {
            emoji: d.emoticon.clone(),
            value: d.value,
        },
        Media::Game(g) => {
            let tl::enums::Game::Game(game) = &g.game;
            preview(&game.title, &game.description, "Game")
        }
        Media::Invoice(i) => {
            let kind = match (i.receipt_msg_id.is_some(), i.test) {
                (true, true) => "Test receipt",
                (true, false) => "Receipt",
                (false, true) => "Test invoice",
                (false, false) => "Invoice",
            };
            preview(
                &i.title,
                &i.description,
                &format!("{}  {kind}", amount(i.total_amount, &i.currency)),
            )
        }
        Media::ToDo(t) => {
            let tl::enums::TodoList::List(list) = &t.todo;
            let tl::enums::TextWithEntities::Entities(title) = &list.title;
            let done: std::collections::HashSet<_> = t
                .completions
                .iter()
                .flatten()
                .map(|tl::enums::TodoCompletion::Completion(c)| c.id)
                .collect();
            let items = list
                .list
                .iter()
                .map(|tl::enums::TodoItem::Item(i)| {
                    let tl::enums::TextWithEntities::Entities(text) = &i.title;
                    ChecklistItem {
                        id: i.id,
                        title: text.text.clone(),
                        done: done.contains(&i.id),
                    }
                })
                .collect();
            Card::Checklist {
                title: title.text.clone(),
                items,
                shared: list.others_can_complete,
            }
        }
        Media::Giveaway(g) => preview(
            "Giveaway",
            g.prize_description.as_deref().unwrap_or_default(),
            &format!("{} prizes", g.quantity),
        ),
        Media::GiveawayResults(g) => preview(
            "Giveaway Results",
            g.prize_description.as_deref().unwrap_or_default(),
            &format!("{} winners", g.winners_count),
        ),
        Media::PaidMedia(p) => preview("Paid Media", "", &amount(p.stars_amount, "XTR")),
        Media::Story(_) => preview("Story", "", ""),
        Media::VideoStream(_) => preview("Live Stream", "", ""),
        Media::Widget(_) | Media::Unsupported => preview(
            "Unsupported Message",
            "Update Telegram to view this message",
            "",
        ),
        Media::Photo(_)
        | Media::Document(_)
        | Media::WebPage(_)
        | Media::Poll(_)
        | Media::Empty => return None,
    })
}

pub(super) fn preview(card: Option<&Card>) -> String {
    match card {
        Some(Card::Contact { .. }) => "Contact".into(),
        Some(
            Card::Location { title, .. } | Card::Call { title, .. } | Card::Preview { title, .. },
        ) => title.clone(),
        Some(Card::Checklist { title, .. }) => format!("Checklist · {title}"),
        Some(Card::Dice { emoji, .. }) => emoji.clone(),
        None => "Unsupported Message".into(),
    }
}

// Keep minor units exact, including currencies that use zero or three decimals.
fn amount(value: i64, currency: &str) -> String {
    let n = value.unsigned_abs();
    if currency == "XTR" {
        return format!("⭐{n}");
    }
    let digits = match currency {
        "JPY" | "KRW" | "VND" | "ISK" | "CLP" | "PYG" | "UGX" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "OMR" | "TND" => 3,
        _ => 2,
    };
    let scale = 10u64.pow(digits as u32);
    let decimal = if matches!(currency, "EUR" | "RUB") {
        ','
    } else {
        '.'
    };
    let separator = if decimal == ',' { ' ' } else { ',' };
    let integer = (n / scale).to_string();
    let mut formatted = String::new();
    for (i, c) in integer.chars().enumerate() {
        if i > 0 && (integer.len() - i).is_multiple_of(3) {
            formatted.push(separator);
        }
        formatted.push(c);
    }
    if digits > 0 {
        formatted.push_str(&format!("{decimal}{:0digits$}", n % scale));
    }
    let sign = if value < 0 { "−" } else { "" };
    match currency {
        "USD" => format!("{sign}${formatted}"),
        "EUR" => format!("{sign}{formatted} €"),
        "GBP" => format!("{sign}£{formatted}"),
        "JPY" => format!("{sign}¥{formatted}"),
        _ => format!("{sign}{formatted} {currency}"),
    }
}

pub(super) async fn toggle_task(
    client: &super::Telegram,
    session: &super::MemorySession,
    target: super::MessageKey,
    task: i32,
    done: bool,
) -> super::Result<bool> {
    let peer = super::peer_ref(session, target.chat).await?;
    let result = client
        .invoke(&tl::functions::messages::ToggleTodoCompleted {
            peer: peer.into(),
            msg_id: target.id.try_into()?,
            completed: if done { vec![task] } else { Vec::new() },
            incompleted: if done { Vec::new() } else { vec![task] },
        })
        .await?;
    let updates = match result {
        tl::enums::Updates::Updates(u) => u.updates,
        tl::enums::Updates::Combined(u) => u.updates,
        _ => Vec::new(),
    };
    for update in updates {
        let raw = match update {
            tl::enums::Update::EditMessage(u) => u.message,
            tl::enums::Update::EditChannelMessage(u) => u.message,
            _ => continue,
        };
        if let Some((_, message)) = super::project_message(&raw)
            && message.key() == target
            && let Some(Card::Checklist { items, .. }) = message.card.as_deref()
            && let Some(item) = items.iter().find(|i| i.id == task)
        {
            return Ok(item.done);
        }
    }
    Ok(done)
}

fn duration(period: i32) -> String {
    if period == 0 {
        return "0 seconds".into();
    }
    for (seconds, unit) in [
        (604800, "week"),
        (86400, "day"),
        (3600, "hour"),
        (60, "minute"),
        (1, "second"),
    ] {
        if period % seconds == 0 {
            let n = period / seconds;
            return format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
        }
    }
    unreachable!()
}

pub(super) fn service_text(
    m: &tl::types::MessageService,
    name: impl Fn(i64) -> Option<String>,
) -> String {
    let peer = |p: &tl::enums::Peer| PeerId::from(p).bot_api_dialog_id_unchecked();
    let sender = m
        .from_id
        .as_ref()
        .map(peer)
        .unwrap_or_else(|| peer(&m.peer_id));
    let channel = m.post && sender < 0;
    let from = if m.out {
        "You".into()
    } else {
        name(sender).unwrap_or_else(|| "Someone".into())
    };
    let user = |id| name(id).unwrap_or_else(|| "a member".into());
    match &m.action {
        Action::PhoneCall(c) => call_title(c, m.out),
        Action::ChatCreate(a) => format!("{from} created the group «{}»", a.title),
        Action::ChannelCreate(_) => "Channel created".into(),
        Action::ChatEditTitle(t) if channel => format!("Channel name was changed to «{}»", t.title),
        Action::ChatEditTitle(t) => format!("{from} changed group name to «{}»", t.title),
        Action::ChatEditPhoto(_) if channel => "Channel photo updated".into(),
        Action::ChatEditPhoto(_) => format!("{from} updated group photo"),
        Action::ChatDeletePhoto if channel => "Channel photo removed".into(),
        Action::ChatDeletePhoto => format!("{from} removed group photo"),
        Action::ChatAddUser(a) if a.users == [sender] => format!("{from} joined the group"),
        Action::ChatAddUser(a) => {
            let mut names: Vec<_> = a.users.iter().copied().map(user).collect();
            let last = names.pop().unwrap_or_else(|| "a member".into());
            if names.is_empty() {
                format!("{from} added {last}")
            } else {
                format!("{from} added {} and {last}", names.join(", "))
            }
        }
        Action::ChatDeleteUser(d) if d.user_id == sender => format!("{from} left the group"),
        Action::ChatDeleteUser(d) => format!("{from} removed {}", user(d.user_id)),
        Action::ChatJoinedByLink(_) => format!("{from} joined the group via invite link"),
        Action::ChatJoinedByRequest if m.out => {
            "Your request to join the group was approved".into()
        }
        Action::ChatJoinedByRequest => format!("{from} was accepted to the group"),
        Action::ChatJoinedViaCommunity(_) => format!("{from} joined the group via a community"),
        Action::ContactSignUp => format!("{from} joined Telegram"),
        Action::CustomAction(a) => a.message.clone(),
        Action::PinMessage => format!("{from} pinned a message"),
        Action::HistoryClear => "History cleared".into(),
        Action::ScreenshotTaken => format!("{from} took a screenshot!"),
        Action::ChatMigrateTo(_) | Action::ChannelMigrateFrom(_) => {
            "Group upgraded to a supergroup".into()
        }
        Action::TopicCreate(t) => format!("The topic \"{}\" was created", t.title),
        Action::TopicEdit(t) if t.closed == Some(true) => format!("{from} closed the topic"),
        Action::TopicEdit(t) if t.closed == Some(false) => format!("{from} reopened the topic"),
        Action::TopicEdit(t) => t.title.as_ref().map_or_else(
            || "Topic updated".into(),
            |title| format!("{from} renamed the topic to \"{title}\""),
        ),
        Action::SetChatTheme(t) => match &t.theme {
            tl::enums::ChatTheme::Theme(theme) if theme.emoticon.is_empty() => {
                format!("{from} disabled the chat theme")
            }
            tl::enums::ChatTheme::Theme(theme) => {
                format!("{from} changed the chat theme to {}", theme.emoticon)
            }
            tl::enums::ChatTheme::UniqueGift(theme) => match &theme.gift {
                tl::enums::StarGift::Unique(gift) => format!(
                    "{from} set {} #{} as a new theme for this chat.",
                    gift.title, gift.num
                ),
                tl::enums::StarGift::Gift(_) => "Service message".into(),
            },
        },
        Action::SetMessagesTtl(t) if t.period == 0 => {
            format!("{from} disabled the auto-delete timer")
        }
        Action::SetMessagesTtl(t) => format!(
            "{from} set messages to auto-delete in {}",
            duration(t.period)
        ),
        Action::GameScore(s) => format!("{from} scored {} points", s.score),
        Action::GroupCall(c) => match (channel, c.duration) {
            (true, None) => "Live stream started".into(),
            (true, Some(t)) => format!("Live stream finished ({})", duration(t)),
            (false, None) => format!("{from} started a video chat"),
            (false, Some(t)) => format!("{from} ended the video chat ({})", duration(t)),
        },
        Action::GroupCallScheduled(c) => format!(
            "{from} scheduled a video chat for {}",
            crate::theme::media_date_time(c.schedule_date)
        ),
        Action::GiftPremium(_) => "Telegram Premium gift".into(),
        Action::PaymentSent(p) => format!("Payment sent · {}", amount(p.total_amount, &p.currency)),
        Action::PaymentSentMe(p) => {
            format!("Payment received · {}", amount(p.total_amount, &p.currency))
        }
        Action::WebViewDataSent(a) => a.text.clone(),
        Action::WebViewDataSentMe(a) => a.text.clone(),
        Action::TodoCompletions(_) => format!("{from} updated the checklist"),
        Action::TodoAppendTasks(a) => format!("{from} added {} tasks", a.list.len()),
        _ => "Service message".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minor_units_are_not_rounded_through_floats() {
        assert_eq!(amount(123456, "USD"), "$1,234.56");
        assert_eq!(amount(42, "JPY"), "¥42");
        assert_eq!(amount(123, "BHD"), "0.123 BHD");
        assert_eq!(amount(21, "XTR"), "⭐21");
        assert_eq!(amount(i64::MAX, "USD"), "$92,233,720,368,547,758.07");
    }
    #[test]
    fn contact_preserves_telegram_identity_and_normalizes_number() {
        let contact = Media::Contact(tl::types::MessageMediaContact {
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
            phone_number: "12345".into(),
            user_id: 89,
            vcard: String::new(),
        });
        let Some(Card::Contact { name, phone, user }) = media(&contact) else {
            panic!()
        };
        assert_eq!(
            (name, phone, user),
            ("Ada Lovelace".into(), "+12345".into(), 89)
        );
    }

    fn service_event(action: Action) -> tl::types::MessageService {
        tl::types::MessageService {
            out: false,
            mentioned: false,
            media_unread: false,
            reactions_are_possible: false,
            silent: false,
            post: false,
            legacy: false,
            id: 1,
            from_id: Some(tl::enums::Peer::User(tl::types::PeerUser { user_id: 11 })),
            peer_id: tl::enums::Peer::Chat(tl::types::PeerChat { chat_id: 12 }),
            saved_peer_id: None,
            reply_to: None,
            date: 1,
            action,
            reactions: None,
            ttl_period: None,
        }
    }

    #[test]
    fn service_text_distinguishes_chat_theme_changes_and_resets() {
        let set_theme = |emoji: &str| {
            Action::SetChatTheme(tl::types::MessageActionSetChatTheme {
                theme: tl::enums::ChatTheme::Theme(tl::types::ChatTheme {
                    emoticon: emoji.into(),
                }),
            })
        };
        let mut service = service_event(set_theme("\u{1f319}"));
        let name = |id| (id == 11).then(|| "Lee".to_string());
        assert_eq!(
            service_text(&service, name),
            "Lee changed the chat theme to \u{1f319}"
        );
        service.action = set_theme("");
        assert_eq!(service_text(&service, name), "Lee disabled the chat theme");
        service.out = true;
        assert_eq!(
            service_text(&service, |_| None),
            "You disabled the chat theme"
        );
    }

    #[test]
    fn service_text_uses_peer_names_and_distinguishes_leaving() {
        let mut service = service_event(Action::ChatDeleteUser(
            tl::types::MessageActionChatDeleteUser { user_id: 11 },
        ));
        let name = |id| {
            Some(if id == 11 {
                "Lee".to_string()
            } else {
                "Ana".to_string()
            })
        };
        assert_eq!(service_text(&service, name), "Lee left the group");
        service.action =
            Action::ChatDeleteUser(tl::types::MessageActionChatDeleteUser { user_id: 22 });
        assert_eq!(service_text(&service, name), "Lee removed Ana");
    }
}
