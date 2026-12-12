use anyhow::{Context, Result, ensure};
use grammers_client::{
    Client,
    session::{
        Session,
        storages::MemorySession,
        types::{PeerId, PeerKind},
    },
    tl,
};

use crate::session::{ForwardBatch, ForwardDestination, ForwardOptions, Message};

use super::{
    check_private_copy,
    dialogs::{cache_peers, peer_ref, project_message, project_message_with_peers},
};

pub(super) async fn forward(
    client: &Client,
    session: &MemorySession,
    batch: ForwardBatch,
    destination: ForwardDestination,
    mut options: ForwardOptions,
) -> Result<(PeerId, Vec<Message>)> {
    let source = peer_ref(session, batch.chat).await?;
    let originals = client.get_messages_by_id(source, &batch.ids).await?;
    ensure!(
        originals.len() == batch.ids.len(),
        "A selected message is unavailable."
    );
    let mut preserve_sender = false;
    let mut has_caption = false;
    for (original, &id) in originals.into_iter().zip(&batch.ids) {
        let original = original
            .and_then(|message| project_message(&message.raw))
            .map(|(_, message)| message)
            .filter(|message| {
                message.chat == batch.chat && message.id == i64::from(id) && message.regular
            })
            .context("A selected message is unavailable.")?;
        ensure!(
            !original.sharing_restricted && !original.ephemeral_media,
            "A selected message cannot be forwarded."
        );
        preserve_sender |= original.preserve_forward_sender;
        has_caption |= original.media_caption;
    }
    if source.id.kind() == PeerKind::User {
        check_private_copy(client, session, batch.first()).await?;
    }
    if preserve_sender {
        options = ForwardOptions::Preserve;
    } else if !has_caption {
        options = options.with_caption(true);
    }
    let (destination_peer, destination_id) = match destination {
        ForwardDestination::Chat(chat) => {
            let peer = peer_ref(session, chat).await?;
            (peer, peer.id)
        }
        ForwardDestination::Saved => {
            let account = client.get_me().await?;
            session.cache_peer((&account.raw).into()).await?;
            (PeerId::self_user().to_ambient_ref(), account.id())
        }
    };
    let result = client
        .invoke(&tl::functions::messages::ForwardMessages {
            silent: false,
            background: false,
            with_my_score: false,
            drop_author: !options.show_sender(),
            drop_media_captions: !options.show_caption(),
            from_peer: source.into(),
            id: batch.ids,
            random_id: batch.random_ids.clone(),
            to_peer: destination_peer.into(),
            top_msg_id: None,
            reply_to: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            noforwards: false,
            quick_reply_shortcut: None,
            allow_paid_floodskip: false,
            effect: None,
            video_timestamp: None,
            allow_paid_stars: None,
            suggested_post: None,
            from_ephemeral: false,
        })
        .await;
    let updates = match result {
        Ok(updates) => updates,
        Err(error) if error.is("RANDOM_ID_DUPLICATE") => return Ok((destination_id, Vec::new())),
        Err(error) => return Err(error.into()),
    };
    let outgoing =
        acknowledged_messages(client, session, updates, destination_id, &batch.random_ids).await;
    Ok((destination_id, outgoing))
}

async fn acknowledged_messages(
    client: &Client,
    session: &MemorySession,
    updates: tl::enums::Updates,
    destination: PeerId,
    random_ids: &[i64],
) -> Vec<Message> {
    use tl::enums::{Update, Updates};
    let (updates, users, chats) = match updates {
        Updates::Updates(updates) => (updates.updates, updates.users, updates.chats),
        Updates::Combined(updates) => (updates.updates, updates.users, updates.chats),
        Updates::UpdateShort(update) => (vec![update.update], Vec::new(), Vec::new()),
        _ => return Vec::new(),
    };
    let peers = cache_peers(client, session, users, chats)
        .await
        .unwrap_or_default();
    let mut expected_ids: HashSet<_> = updates
        .iter()
        .filter_map(|update| match update {
            Update::MessageId(id) if random_ids.contains(&id.random_id) => Some(i64::from(id.id)),
            _ => None,
        })
        .collect();
    updates
        .into_iter()
        .filter_map(|update| {
            let raw = match update {
                Update::NewMessage(update) => update.message,
                Update::NewChannelMessage(update) => update.message,
                _ => return None,
            };
            project_message_with_peers(&raw, &peers)
                .map(|(_, message)| message)
                .filter(|message| {
                    message.outgoing
                        && message.chat == destination.bot_api_dialog_id_unchecked()
                        && expected_ids.remove(&message.id)
                })
        })
        .collect()
}
use std::collections::HashSet;
