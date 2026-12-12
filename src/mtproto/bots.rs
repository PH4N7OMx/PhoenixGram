use super::{MemorySession, MessageKey, Result, Telegram, peer_ref, tl};
use crate::session::{BotAction, BotAnswer, BotButton, BotKeyboard, BotProfile};

pub(super) fn valid_command(text: &str) -> bool {
    let Some(command) = text.strip_prefix('/') else {
        return false;
    };
    let valid = |word: &str| {
        !word.is_empty()
            && word.len() <= 32
            && word.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    };
    command
        .split_once('@')
        .map_or_else(|| valid(command), |(name, bot)| valid(name) && valid(bot))
}

pub(super) fn profile(info: tl::enums::BotInfo) -> BotProfile {
    let tl::enums::BotInfo::Info(info) = info;
    BotProfile {
        description: info.description.unwrap_or_default(),
        commands: info
            .commands
            .unwrap_or_default()
            .into_iter()
            .filter_map(|tl::enums::BotCommand::Command(item)| {
                let command = format!("/{}", item.command);
                (!item.ephemeral && valid_command(&command) && !command.contains('@'))
                    .then_some((command, item.description))
            })
            .collect(),
        privacy_url: info.privacy_policy_url.filter(|s| !s.is_empty()),
    }
}

pub(super) fn group_commands(
    infos: Vec<tl::enums::BotInfo>,
    peers: &super::HashMap<super::PeerId, grammers_client::peer::Peer>,
) -> Vec<crate::session::GroupBot> {
    infos
        .into_iter()
        .filter_map(|info| {
            let tl::enums::BotInfo::Info(raw) = &info;
            let id = raw.user_id.filter(|id| *id > 0)?;
            let peer = peers.get(&super::PeerId::user_unchecked(id))?;
            let grammers_client::peer::Peer::User(user) = peer else {
                return None;
            };
            if !user.is_bot() || user.deleted() {
                return None;
            }
            let username = user.usernames().into_iter().next()?;
            let commands = profile(info)
                .commands
                .into_iter()
                .filter_map(|(name, description)| {
                    let qualified = format!("{name}@{username}");
                    valid_command(&qualified).then_some((qualified, description))
                })
                .collect::<Vec<_>>();
            (!commands.is_empty()).then(|| crate::session::GroupBot {
                id,
                name: super::peer_name(peer).unwrap_or_else(|| username.to_owned()),
                photo_id: super::peer_photo_id(peer),
                commands,
            })
        })
        .collect()
}

fn button(
    text: &str,
    style: Option<&tl::enums::KeyboardButtonStyle>,
    action: BotAction,
) -> BotButton {
    use crate::session::BotColor;
    let (color, icon) = match style {
        Some(tl::enums::KeyboardButtonStyle::Style(s)) => (
            if s.bg_primary {
                BotColor::Primary
            } else if s.bg_danger {
                BotColor::Danger
            } else if s.bg_success {
                BotColor::Success
            } else {
                BotColor::Normal
            },
            s.icon,
        ),
        None => (BotColor::Normal, None),
    };
    BotButton {
        label_width: Default::default(),
        label: text.to_owned(),
        color,
        icon,
        action,
    }
}

fn action(kind: &tl::enums::InlineButtonType) -> BotAction {
    use tl::enums::InlineButtonType as Kind;
    match kind {
        Kind::Callback(c) if !c.requires_password => BotAction::Callback(c.data.clone()),
        Kind::Url(link) => BotAction::Url(link.url.clone()),
        Kind::UserProfile(p) if p.user_id > 0 => BotAction::Profile(p.user_id),
        Kind::Copy(c) => BotAction::Copy(c.copy_text.clone()),
        _ => BotAction::Unavailable,
    }
}

pub(super) fn keyboard(markup: &tl::enums::ReplyMarkup, mentioned: bool) -> Option<BotKeyboard> {
    use tl::enums::{
        KeyboardButton, KeyboardButtonRow, KeyboardInlineButton, KeyboardInlineButtonRow,
        ReplyMarkup,
    };
    match markup {
        ReplyMarkup::ReplyInlineMarkup(markup) => {
            let rows: Vec<_> = markup
                .rows
                .iter()
                .map(|KeyboardInlineButtonRow::Row(row)| {
                    row.buttons
                        .iter()
                        .map(|KeyboardInlineButton::Button(b)| {
                            button(&b.text, b.style.as_ref(), action(&b.r#type))
                        })
                        .collect::<Vec<_>>()
                })
                .filter(|row| !row.is_empty())
                .collect();
            if rows.is_empty() {
                markup.force_reply.then_some(BotKeyboard::ForceReply)
            } else {
                Some(BotKeyboard::Inline(rows))
            }
        }
        ReplyMarkup::ReplyKeyboardMarkup(markup) if !markup.selective || mentioned => {
            let rows: Vec<_> = markup
                .rows
                .iter()
                .map(|KeyboardButtonRow::Row(row)| {
                    row.buttons
                        .iter()
                        .map(|KeyboardButton::Button(b)| {
                            button(
                                &b.text,
                                b.style.as_ref(),
                                if matches!(b.r#type, tl::enums::ButtonType::Default) {
                                    BotAction::Text
                                } else {
                                    BotAction::Unavailable
                                },
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .filter(|row| !row.is_empty())
                .collect();
            Some(if rows.is_empty() {
                if markup.force_reply {
                    BotKeyboard::ForceReply
                } else {
                    BotKeyboard::Hide
                }
            } else {
                BotKeyboard::Reply {
                    rows,
                    single_use: markup.single_use,
                }
            })
        }
        ReplyMarkup::ReplyKeyboardForceReply(f) if !f.selective || mentioned => {
            Some(BotKeyboard::ForceReply)
        }
        ReplyMarkup::ReplyKeyboardHide(h) if !h.selective || mentioned => Some(BotKeyboard::Hide),
        _ => None,
    }
}

pub(super) async fn callback(
    client: &Telegram,
    session: &MemorySession,
    target: MessageKey,
    data: Vec<u8>,
) -> Result<BotAnswer> {
    let peer = peer_ref(session, target.chat).await?;
    let tl::enums::messages::BotCallbackAnswer::Answer(answer) = client
        .invoke(&tl::functions::messages::GetBotCallbackAnswer {
            peer: peer.into(),
            msg_id: target.id.try_into()?,
            game: false,
            data: Some(data),
            password: None,
        })
        .await?;
    Ok(BotAnswer {
        cache_seconds: answer.cache_time,
        alert: answer.alert,
        text: answer.message.filter(|s| !s.is_empty()),
        url: answer.url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selective_reply_markup_does_not_disclose_a_phone_number() {
        let markup = tl::enums::ReplyMarkup::ReplyKeyboardMarkup(tl::types::ReplyKeyboardMarkup {
            selective: true,
            single_use: true,
            resize: true,
            persistent: false,
            force_reply: false,
            placeholder: None,
            rows: vec![tl::enums::KeyboardButtonRow::Row(
                tl::types::KeyboardButtonRow {
                    buttons: [
                        tl::enums::ButtonType::Default,
                        tl::enums::ButtonType::RequestPhone,
                    ]
                    .into_iter()
                    .map(|r#type| {
                        tl::enums::KeyboardButton::Button(tl::types::KeyboardButton {
                            text: "Tap".into(),
                            style: None,
                            r#type,
                        })
                    })
                    .collect(),
                },
            )],
        });
        assert!(keyboard(&markup, false).is_none());
        let Some(BotKeyboard::Reply { rows, single_use }) = keyboard(&markup, true) else {
            panic!()
        };
        assert!(single_use);
        assert_eq!(rows[0][0].action, BotAction::Text);
        assert_eq!(rows[0][1].action, BotAction::Unavailable);
    }

    #[test]
    fn empty_keyboards_preserve_forced_replies() {
        let reply = |force_reply| {
            tl::enums::ReplyMarkup::ReplyKeyboardMarkup(tl::types::ReplyKeyboardMarkup {
                selective: true,
                single_use: false,
                resize: false,
                persistent: false,
                force_reply,
                placeholder: None,
                rows: vec![tl::enums::KeyboardButtonRow::Row(
                    tl::types::KeyboardButtonRow { buttons: vec![] },
                )],
            })
        };
        let inline = |force_reply| {
            tl::enums::ReplyMarkup::ReplyInlineMarkup(tl::types::ReplyInlineMarkup {
                force_reply,
                rows: vec![],
            })
        };

        assert!(keyboard(&reply(true), false).is_none());
        assert!(matches!(
            keyboard(&reply(false), true),
            Some(BotKeyboard::Hide)
        ));
        assert!(keyboard(&inline(false), false).is_none());
        for markup in [reply(true), inline(true)] {
            assert!(matches!(
                keyboard(&markup, true),
                Some(BotKeyboard::ForceReply)
            ));
        }
    }

    #[test]
    fn command_entities_cannot_send_arbitrary_text() {
        for s in ["/start", "/foo_2@Bot"] {
            assert!(valid_command(s));
        }
        for s in ["/", "/x@a@b", "/foo\nhello", "other", "/x@", "/שלום"] {
            assert!(!valid_command(s));
        }
    }
    #[test]
    fn callback_preserves_binary_data_and_respects_password_challenge() {
        let button = |requires_password| {
            tl::enums::InlineButtonType::Callback(tl::types::InlineButtonTypeCallback {
                requires_password,
                data: vec![0, 255, 1],
            })
        };
        assert_eq!(action(&button(false)), BotAction::Callback(vec![0, 255, 1]));
        assert_eq!(action(&button(true)), BotAction::Unavailable);
    }
}
