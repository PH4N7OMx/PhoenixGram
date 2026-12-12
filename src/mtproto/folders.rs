use anyhow::{Context, Result, bail, ensure};
use grammers_client::{
    Client,
    session::{storages::MemorySession, types::PeerRef},
    tl,
};

use super::dialogs::peer_ref;
use crate::folder_model::{FolderDefinition, FolderMutation, FolderRule, FolderSuggestion};

use tl::enums::{DialogFilter, InputPeer, TextWithEntities};

pub(super) fn project_suggestion(
    raw: &tl::enums::DialogFilterSuggested,
) -> Option<FolderSuggestion> {
    let tl::enums::DialogFilterSuggested::Suggested(raw) = raw;
    let folder = project(&raw.filter)?;
    (!folder.shared).then(|| FolderSuggestion {
        folder,
        description: raw.description.clone(),
    })
}

fn peer_id(peer: &InputPeer) -> Option<i64> {
    match peer {
        InputPeer::Empty => None,
        InputPeer::PeerSelf => Some(0),
        peer => PeerRef::from(peer).id.bot_api_dialog_id(),
    }
}

fn peer_ids<'a>(peers: impl IntoIterator<Item = &'a InputPeer>) -> Vec<i64> {
    let mut ids: Vec<_> = peers.into_iter().filter_map(peer_id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn filter_id(filter: &DialogFilter) -> i32 {
    match filter {
        DialogFilter::Default => 0,
        DialogFilter::Filter(filter) => filter.id,
        DialogFilter::Chatlist(filter) => filter.id,
    }
}

pub(super) fn project(filter: &DialogFilter) -> Option<FolderDefinition> {
    match filter {
        DialogFilter::Default => None,
        DialogFilter::Chatlist(filter) => {
            let TextWithEntities::Entities(title) = &filter.title;
            Some(FolderDefinition {
                id: filter.id,
                title: title.text.clone(),
                shared: true,
                included: peer_ids(filter.pinned_peers.iter().chain(&filter.include_peers)),
                ..Default::default()
            })
        }
        DialogFilter::Filter(filter) => {
            let TextWithEntities::Entities(title) = &filter.title;
            let mut projected = FolderDefinition {
                id: filter.id,
                title: title.text.clone(),
                included: peer_ids(filter.pinned_peers.iter().chain(&filter.include_peers)),
                excluded: peer_ids(&filter.exclude_peers),
                ..Default::default()
            };
            for (rule, enabled) in [
                (FolderRule::Contacts, filter.contacts),
                (FolderRule::NonContacts, filter.non_contacts),
                (FolderRule::Groups, filter.groups),
                (FolderRule::Channels, filter.broadcasts),
                (FolderRule::Bots, filter.bots),
                (FolderRule::Muted, filter.exclude_muted),
                (FolderRule::Read, filter.exclude_read),
                (FolderRule::Archived, filter.exclude_archived),
            ] {
                projected.set(rule, enabled);
            }
            Some(projected)
        }
    }
}

fn move_order(
    mut order: Vec<i32>,
    id: i32,
    neighbor: i32,
    earlier: bool,
) -> Result<Option<Vec<i32>>> {
    let index = order
        .iter()
        .position(|&candidate| candidate == id && id != 0)
        .context("This folder no longer exists.")?;
    let neighbor_index = order
        .iter()
        .position(|&candidate| candidate == neighbor && neighbor != 0)
        .context("The folder order changed. Try again.")?;
    if (index < neighbor_index) == earlier {
        return Ok(None);
    }
    let between = index.min(neighbor_index) + 1..index.max(neighbor_index);
    ensure!(
        order[between].iter().all(|&id| id == 0),
        "The folder order changed. Try again."
    );
    order.swap(index, neighbor_index);
    Ok(Some(order))
}

fn editable(raw: Option<&DialogFilter>) -> Result<&tl::types::DialogFilter> {
    match raw {
        Some(DialogFilter::Filter(filter)) => Ok(filter),
        Some(_) => bail!("This folder cannot be edited here."),
        None => bail!("This folder no longer exists."),
    }
}

pub(super) async fn apply(
    client: &Client,
    session: &MemorySession,
    mutation: FolderMutation,
    suggestions: &[tl::enums::DialogFilterSuggested],
) -> Result<()> {
    let tl::enums::messages::DialogFilters::Filters(state) = client
        .invoke(&tl::functions::messages::GetDialogFilters {})
        .await?;
    let find = |id| state.filters.iter().find(|filter| filter_id(filter) == id);
    let (id, filter) = match mutation {
        FolderMutation::Move {
            id,
            neighbor,
            earlier,
        } => {
            let mut order: Vec<_> = state.filters.iter().map(filter_id).collect();
            if !order.contains(&0) {
                order.insert(0, 0);
            }
            let Some(next) = move_order(order, id, neighbor, earlier)? else {
                return Ok(());
            };
            ensure!(
                client
                    .invoke(&tl::functions::messages::UpdateDialogFiltersOrder { order: next })
                    .await?,
                "Telegram rejected the folder order."
            );
            return Ok(());
        }
        FolderMutation::Delete(original) => {
            // A retry after an acknowledged deletion has the same result.
            let raw = find(original.id);
            if raw.is_none() {
                return Ok(());
            }
            editable(raw)?;
            ensure!(
                raw.and_then(project).as_ref() == Some(&original),
                "This folder changed on another device. Review it before deleting."
            );
            (original.id, None)
        }
        FolderMutation::Save {
            original,
            folder,
            suggested,
        } => {
            if let Some(error) = folder.validation_error() {
                bail!("{error}");
            }
            let (id, previous) = if let Some(original) = original {
                let raw = find(original.id);
                let previous = editable(raw)?;
                let current = raw.and_then(project);
                if current
                    .as_ref()
                    .is_some_and(|current| current.same_settings(&folder))
                {
                    return Ok(());
                }
                ensure!(
                    current.as_ref() == Some(&original),
                    "This folder changed on another device. Reopen it to get the new settings."
                );
                (original.id, Some(previous))
            } else {
                ensure!(folder.id >= 2, "This folder has no valid ID.");
                if let Some(raw) = find(folder.id) {
                    if project(raw).is_some_and(|current| current.same_settings(&folder)) {
                        return Ok(());
                    }
                    bail!("Another folder uses this ID. Reopen the editor to create a folder.");
                }
                let template = suggested.and_then(|suggested| {
                    suggestions.iter().find_map(|raw| {
                        let tl::enums::DialogFilterSuggested::Suggested(raw) = raw;
                        match &raw.filter {
                            DialogFilter::Filter(template)
                                if project(&raw.filter).as_ref() == Some(&suggested) =>
                            {
                                Some(template)
                            }
                            _ => None,
                        }
                    })
                });
                (folder.id, template)
            };
            (
                id,
                Some(build_filter(session, id, folder, previous).await?.into()),
            )
        }
    };
    ensure!(
        client
            .invoke(&tl::functions::messages::UpdateDialogFilter { id, filter })
            .await?,
        "Telegram rejected the folder change."
    );
    Ok(())
}

async fn build_filter(
    session: &MemorySession,
    id: i32,
    folder: FolderDefinition,
    previous: Option<&tl::types::DialogFilter>,
) -> Result<tl::types::DialogFilter> {
    let pinned_peers = previous
        .into_iter()
        .flat_map(|filter| &filter.pinned_peers)
        .filter(|peer| {
            peer_id(peer)
                .is_some_and(|id| folder.included.contains(&id) && !folder.excluded.contains(&id))
        })
        .cloned()
        .collect::<Vec<_>>();
    let title = previous
        .filter(|filter| {
            let TextWithEntities::Entities(title) = &filter.title;
            title.text == folder.title
        })
        .map(|filter| filter.title.clone());
    let mut include_peers = Vec::new();
    for &peer in &folder.included {
        if !pinned_peers
            .iter()
            .any(|input| peer_id(input) == Some(peer))
            && !folder.excluded.contains(&peer)
        {
            include_peers.push(input_peer(session, previous, peer).await?);
        }
    }
    let mut exclude_peers = Vec::new();
    for &peer in &folder.excluded {
        exclude_peers.push(input_peer(session, previous, peer).await?);
    }
    Ok(tl::types::DialogFilter {
        contacts: folder.has(FolderRule::Contacts),
        non_contacts: folder.has(FolderRule::NonContacts),
        groups: folder.has(FolderRule::Groups),
        broadcasts: folder.has(FolderRule::Channels),
        bots: folder.has(FolderRule::Bots),
        exclude_muted: folder.has(FolderRule::Muted),
        exclude_read: folder.has(FolderRule::Read),
        exclude_archived: folder.has(FolderRule::Archived),
        title_noanimate: title.is_some() && previous.is_some_and(|filter| filter.title_noanimate),
        id,
        title: title.unwrap_or_else(|| {
            tl::types::TextWithEntities {
                text: folder.title.trim().to_owned(),
                entities: Vec::new(),
            }
            .into()
        }),
        emoticon: previous.and_then(|filter| filter.emoticon.clone()),
        color: previous.and_then(|filter| filter.color),
        pinned_peers,
        include_peers,
        exclude_peers,
    })
}

async fn input_peer(
    session: &MemorySession,
    previous: Option<&tl::types::DialogFilter>,
    id: i64,
) -> Result<InputPeer> {
    if id == 0 {
        return Ok(InputPeer::PeerSelf);
    }
    if let Some(input) = previous
        .into_iter()
        .flat_map(|filter| {
            filter
                .pinned_peers
                .iter()
                .chain(&filter.include_peers)
                .chain(&filter.exclude_peers)
        })
        .find(|input| peer_id(input) == Some(id))
    {
        return Ok(input.clone());
    }
    Ok(peer_ref(session, id).await?.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reordering_preserves_the_all_chats_slot_and_retries_idempotently() {
        let order = vec![2, 0, 3, 4];
        let moved = move_order(order.clone(), 3, 2, true).unwrap().unwrap();
        assert_eq!(moved, [3, 0, 2, 4]);
        assert!(move_order(moved, 3, 2, true).unwrap().is_none());
        assert!(move_order(order, 2, 4, false).is_err());
    }

    #[tokio::test]
    async fn editing_rules_keeps_pins_and_metadata_except_for_excluded_chats() {
        let session = MemorySession::default();
        let folder = FolderDefinition {
            id: 2,
            title: "Work".into(),
            ..Default::default()
        };
        let mut previous = build_filter(&session, 2, folder, None).await.unwrap();
        previous.color = Some(3);
        previous.emoticon = Some("Work".into());
        previous.title_noanimate = true;
        previous.pinned_peers = [5, 6]
            .map(|chat_id| tl::types::InputPeerChat { chat_id }.into())
            .into();
        let mut edited = project(&previous.clone().into()).unwrap();
        edited.set_peer(-5, false, true);
        edited.set(FolderRule::Groups, true);
        let result = build_filter(&session, 2, edited.clone(), Some(&previous))
            .await
            .unwrap();
        assert_eq!(peer_ids(&result.pinned_peers), [-6]);
        assert!(result.include_peers.is_empty());
        assert_eq!(peer_ids(&result.exclude_peers), [-5]);
        assert_eq!(result.color, Some(3));
        assert_eq!(result.emoticon.as_deref(), Some("Work"));
        assert!(result.title_noanimate);
        assert!(project(&result.into()).unwrap().same_settings(&edited));
    }
}
