use anyhow::{Context, Result, ensure};
use grammers_client::{
    Client,
    session::types::{PeerKind, PeerRef},
    tl,
};
use tokio::sync::Mutex;

use crate::session::{ChatList, DialogAction};

use super::dialogs::UnreadState;

pub(super) async fn apply(
    client: &Client,
    peer: PeerRef,
    is_self: bool,
    unread_state: Option<UnreadState>,
    action: DialogAction,
    folder_edits: &Mutex<()>,
) -> Result<()> {
    let input = tl::types::InputDialogPeer { peer: peer.into() };
    match action {
        DialogAction::Join => {
            client
                .invoke(&tl::functions::channels::JoinChannel {
                    channel: peer.into(),
                })
                .await?;
        }
        DialogAction::Archive(archived) => {
            client
                .invoke(&tl::functions::folders::EditPeerFolders {
                    folder_peers: vec![
                        tl::types::InputFolderPeer {
                            peer: peer.into(),
                            folder_id: i32::from(archived),
                        }
                        .into(),
                    ],
                })
                .await?;
        }
        DialogAction::Pin {
            list: ChatList::Folder(id),
            pinned,
        } => {
            let _edit = folder_edits.lock().await;
            let tl::enums::messages::DialogFilters::Filters(filters) = client
                .invoke(&tl::functions::messages::GetDialogFilters {})
                .await?;
            use tl::enums::DialogFilter as Filter;
            let mut filter = filters
                .filters
                .into_iter()
                .find(|filter| match filter {
                    Filter::Filter(filter) => filter.id == id,
                    Filter::Chatlist(filter) => filter.id == id,
                    Filter::Default => false,
                })
                .context("This chat folder is no longer available.")?;
            let (pins, included) = match &mut filter {
                Filter::Filter(filter) => (&mut filter.pinned_peers, &mut filter.include_peers),
                Filter::Chatlist(filter) => (&mut filter.pinned_peers, &mut filter.include_peers),
                Filter::Default => unreachable!(),
            };
            if change_folder_pin(pins, included, peer, is_self, pinned) {
                ensure!(
                    client
                        .invoke(&tl::functions::messages::UpdateDialogFilter {
                            id,
                            filter: Some(filter),
                        })
                        .await?,
                    "Telegram rejected the folder pin change."
                );
            }
        }
        DialogAction::Pin { pinned, .. } => {
            ensure!(
                client
                    .invoke(&tl::functions::messages::ToggleDialogPin {
                        pinned,
                        peer: input.into(),
                    })
                    .await?,
                "Telegram rejected the pin change."
            );
        }
        DialogAction::Unread(unread) => {
            let UnreadState {
                top,
                has_messages,
                marked,
            } = unread_state.context("This chat is no longer available.")?;
            if !unread && has_messages {
                ensure!(
                    top > 0,
                    "Telegram has not returned the latest message for this chat."
                );
                read_history(client, peer, top).await?;
            }
            if unread != marked {
                ensure!(
                    client
                        .invoke(&tl::functions::messages::MarkDialogUnread {
                            unread,
                            parent_peer: None,
                            peer: input.into(),
                        })
                        .await?,
                    "Telegram rejected the unread mark change."
                );
            }
        }
        DialogAction::Mute(_)
        | DialogAction::NotificationSound(_)
        | DialogAction::NotificationException(_)
        | DialogAction::ResetNotifications => {
            unreachable!("notification actions use their own settings request");
        }
    }
    Ok(())
}

pub(super) async fn read_history(client: &Client, peer: PeerRef, max_id: i32) -> Result<()> {
    if peer.id.kind() == PeerKind::Channel {
        ensure!(
            client
                .invoke(&tl::functions::channels::ReadHistory {
                    channel: peer.into(),
                    max_id,
                })
                .await?,
            "Telegram rejected the read receipt."
        );
    } else {
        client
            .invoke(&tl::functions::messages::ReadHistory {
                peer: peer.into(),
                max_id,
            })
            .await?;
    }
    Ok(())
}

fn change_folder_pin(
    pins: &mut Vec<tl::enums::InputPeer>,
    included: &mut Vec<tl::enums::InputPeer>,
    peer: PeerRef,
    is_self: bool,
    pinned: bool,
) -> bool {
    let matches = |input: &tl::enums::InputPeer| match input {
        tl::enums::InputPeer::Empty => false,
        tl::enums::InputPeer::PeerSelf => is_self,
        input => PeerRef::from(input).id == peer.id,
    };
    let position = pins.iter().position(matches);
    match (pinned, position) {
        (true, None) => {
            included.retain(|input| !matches(input));
            pins.insert(0, peer.into());
        }
        (false, Some(position)) => {
            let removed = pins.remove(position);
            if !included.iter().any(matches) {
                // Desktop retains the chat as an explicit folder member after unpinning it.
                included.push(removed);
            }
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpinning_keeps_the_chat_in_the_folder() {
        fn chat(chat_id: i64) -> tl::enums::InputPeer {
            tl::types::InputPeerChat { chat_id }.into()
        }

        let peer = PeerRef::from(&chat(13));
        let mut pins = vec![chat(11), chat(12)];
        let mut included = vec![chat(13), chat(14)];
        assert!(change_folder_pin(
            &mut pins,
            &mut included,
            peer,
            false,
            true
        ));
        assert!(!change_folder_pin(
            &mut pins,
            &mut included,
            peer,
            false,
            true
        ));
        assert_eq!(pins, [chat(13), chat(11), chat(12)]);
        assert_eq!(included, [chat(14)]);
        assert!(change_folder_pin(
            &mut pins,
            &mut included,
            peer,
            false,
            false
        ));
        assert!(!change_folder_pin(
            &mut pins,
            &mut included,
            peer,
            false,
            false
        ));
        assert_eq!(pins, [chat(11), chat(12)]);
        assert_eq!(included, [chat(14), chat(13)]);
    }
}
