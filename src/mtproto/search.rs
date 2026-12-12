use std::collections::HashMap;

use anyhow::Result;
use grammers_client::{
    Client,
    peer::Peer,
    session::{storages::MemorySession, types::PeerId},
    tl,
};

use super::dialogs::{
    cache_peers, peer_name, peer_ref, project_message, project_message_with_peers,
};
use crate::session::{
    GlobalSearchCursor, GlobalSearchPage, MessageKey, MessageSearchResult, SearchMember,
    SearchMemberPage, is_channel_chat,
};

pub(super) async fn resolve_mention(
    client: &Client,
    session: &MemorySession,
    username: &str,
) -> Result<Peer, String> {
    let tl::enums::contacts::ResolvedPeer::Peer(result) = client
        .invoke(&tl::functions::contacts::ResolveUsername {
            username: username.to_owned(),
            referer: None,
        })
        .await
        .map_err(|error| {
            if error.is("USERNAME_NOT_OCCUPIED") || error.is("USERNAME_INVALID") {
                format!("@{username} not found.")
            } else {
                "Could not open this mention.".to_owned()
            }
        })?;
    let id = PeerId::from(&result.peer);
    cache_peers(client, session, result.users, result.chats)
        .await
        .ok()
        .and_then(|mut peers| peers.remove(&id))
        .ok_or_else(|| "This Telegram chat is unavailable.".to_owned())
}

pub(super) struct GlobalResults {
    pub page: GlobalSearchPage,
    pub peers: HashMap<PeerId, Peer>,
}

pub(super) async fn global(
    client: &Client,
    session: &MemorySession,
    query: String,
    cursor: Option<GlobalSearchCursor>,
) -> Result<GlobalResults> {
    use tl::enums::{InputPeer, Message, messages::Messages};

    let (offset_rate, offset_peer, offset_id) = match cursor {
        Some(cursor) => (
            cursor.rate,
            peer_ref(session, cursor.last.chat).await?.into(),
            i32::try_from(cursor.last.id)?,
        ),
        None => (0, InputPeer::Empty, 0),
    };
    let response = client
        .invoke(&tl::functions::messages::SearchGlobal {
            broadcasts_only: false,
            groups_only: false,
            users_only: false,
            folder_id: None,
            community: None,
            q: query,
            filter: tl::enums::MessagesFilter::InputMessagesFilterEmpty,
            min_date: 0,
            max_date: 0,
            offset_rate,
            offset_peer,
            offset_id,
            limit: 50,
        })
        .await;
    let (messages, users, chats, next_rate) = match response {
        Ok(Messages::Messages(page)) => (page.messages, page.users, page.chats, None),
        Ok(Messages::Slice(page)) => (page.messages, page.users, page.chats, page.next_rate),
        Ok(Messages::ChannelMessages(page)) => (page.messages, page.users, page.chats, None),
        Err(error) if error.is("SEARCH_QUERY_EMPTY") => (Vec::new(), Vec::new(), Vec::new(), None),
        Err(error) => return Err(error.into()),
        Ok(Messages::NotModified(_)) => {
            anyhow::bail!("Telegram returned no data for a fresh search")
        }
    };
    let peers = cache_peers(client, session, users, chats).await?;
    let next = next_rate
        .filter(|&rate| rate != offset_rate)
        .and_then(|rate| {
            messages.iter().rev().find_map(|message| {
                let (id, peer) = match message {
                    Message::Message(message) => (message.id, Some(&message.peer_id)),
                    Message::Service(message) => (message.id, Some(&message.peer_id)),
                    Message::Empty(message) => (message.id, message.peer_id.as_ref()),
                };
                let peer = PeerId::from(peer?);
                (id > 0).then_some(GlobalSearchCursor {
                    rate,
                    last: MessageKey {
                        chat: peer.bot_api_dialog_id_unchecked(),
                        id: i64::from(id),
                    },
                })
            })
        });
    let results = messages
        .iter()
        .filter_map(|raw| {
            let (_, message) = project_message_with_peers(raw, &peers)?;
            (message.id > 0 && message.regular).then(|| MessageSearchResult {
                key: message.key(),
                preview: message.text,
                sender: message.sender_name,
                date: message.date,
            })
        })
        .collect();
    Ok(GlobalResults {
        page: GlobalSearchPage { results, next },
        peers,
    })
}

pub(super) async fn members(
    client: &Client,
    session: &MemorySession,
    chat: i64,
    query: &str,
    offset: i32,
) -> Result<SearchMemberPage> {
    let peer = peer_ref(session, chat).await?;
    if !is_channel_chat(chat) {
        let mut participants = client.iter_participants(peer);
        let mut members = Vec::new();
        let terms = query.to_lowercase();
        while let Some(participant) = participants.next().await? {
            let user = participant.user;
            let name = user.full_name();
            if !name.is_empty()
                && (terms
                    .split_whitespace()
                    .all(|term| name.to_lowercase().contains(term))
                    || user.usernames().iter().any(|username| {
                        username
                            .to_lowercase()
                            .contains(terms.trim_start_matches('@'))
                    }))
            {
                members.push(SearchMember {
                    id: user.id().bot_api_dialog_id_unchecked(),
                    name,
                });
            }
        }
        return Ok(SearchMemberPage {
            members,
            next_offset: None,
        });
    }

    use tl::enums::channels::ChannelParticipants;
    use tl::enums::{ChannelParticipant as Participant, ChannelParticipantsFilter as Filter};

    const LIMIT: i32 = 50;
    let page = client
        .invoke(&tl::functions::channels::GetParticipants {
            channel: (&peer).into(),
            filter: if query.is_empty() {
                Filter::ChannelParticipantsRecent
            } else {
                Filter::ChannelParticipantsSearch(tl::types::ChannelParticipantsSearch {
                    q: query.trim_start_matches('@').to_owned(),
                })
            },
            offset,
            limit: LIMIT,
            hash: 0,
        })
        .await?;
    let ChannelParticipants::Participants(page) = page else {
        anyhow::bail!("Telegram returned no participants for a fresh request");
    };
    let next = offset + page.participants.len() as i32;
    let next_offset = (next > offset && next < page.count).then_some(next);
    let peers = cache_peers(client, session, page.users, page.chats).await?;
    let members = page
        .participants
        .iter()
        .filter_map(|participant| {
            use grammers_client::session::types::PeerId;
            let id = match participant {
                Participant::Participant(member) => PeerId::user(member.user_id)?,
                Participant::ParticipantSelf(member) => PeerId::user(member.user_id)?,
                Participant::Creator(member) => PeerId::user(member.user_id)?,
                Participant::Admin(member) => PeerId::user(member.user_id)?,
                Participant::Banned(member) if !member.left => PeerId::from(&member.peer),
                _ => return None,
            };
            Some(SearchMember {
                id: id.bot_api_dialog_id_unchecked(),
                name: peer_name(peers.get(&id)?)?,
            })
        })
        .collect();
    Ok(SearchMemberPage {
        members,
        next_offset,
    })
}

pub(super) async fn resolve_date(
    client: &Client,
    session: &MemorySession,
    chat: i64,
    start: i32,
) -> Result<Option<MessageKey>> {
    use tl::enums::messages::Messages;

    let peer = peer_ref(session, chat).await?;
    let response = client
        .invoke(&tl::functions::messages::GetHistory {
            peer: peer.into(),
            offset_id: 0,
            // Telegram's date offset is inclusive. Step forward across the boundary.
            offset_date: start - 1,
            add_offset: -1,
            limit: 1,
            max_id: 0,
            min_id: 0,
            hash: 0,
        })
        .await?;
    let messages = match response {
        Messages::Messages(page) => page.messages,
        Messages::Slice(page) => page.messages,
        Messages::ChannelMessages(page) => page.messages,
        Messages::NotModified(_) => anyhow::bail!("Telegram returned no history for a date jump"),
    };
    Ok(messages
        .iter()
        .filter_map(project_message)
        .find_map(|(date, message)| {
            (date >= start && message.chat == chat && message.id > 0).then(|| message.key())
        }))
}
