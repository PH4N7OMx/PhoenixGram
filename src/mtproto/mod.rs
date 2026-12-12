mod auth;
mod bots;
mod cards;
mod devices;
mod dialog_actions;
mod dialogs;
mod downloads;
mod folders;
mod forwarding;
mod notifications;
mod photos;
mod profile;
mod search;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    thread,
    time::Duration,
};

use anyhow::{Context, Result};
use async_channel::{Receiver, Sender};
use grammers_client::{
    Client as Telegram, SenderPool,
    message::InputMessage,
    peer::User,
    sender::{ConnectionParams, UpdatesConfiguration},
    session::{
        Session,
        storages::MemorySession,
        types::{PeerId, UpdateState, UpdatesState},
    },
    tl,
    update::Update,
};
use tokio::{
    sync::{Mutex, oneshot},
    task::JoinSet,
    time::MissedTickBehavior,
};

use self::{
    dialogs::{
        Dialogs, cache_peers, peer_color, peer_name, peer_photo_id, peer_ref, peer_status,
        project_document_thumb, project_message, project_message_with_peers, project_poll_update,
        project_reactions, project_user_status,
    },
    profile::{Config, Profile},
};
use crate::session::{
    Authorization, AvatarKey, BotAnswer, CallbackKey, ChatList, ContactRow, DeleteScope,
    DialogAction, DownloadResult, Event, ForwardDestination, GlobalSearchCursor, HistoryPage,
    HistoryPosition, MediaThumb, Message, MessageAction, MessageKey, MessagePinChange,
    MessageReaction, MessageSearchPage, MessageSearchResult, OutgoingAttachment, PageState,
    PeerFullInfo, PeerMember, PeerSearchScope, PeerStatus, PhotoPurpose, PollUpdate, Request,
    RevokeLimits, SearchMemberPage, SelfProfile, SendOrigin,
};

pub(crate) struct Client(Sender<Request>);

impl Client {
    pub(crate) fn connect() -> Result<(Self, Receiver<Event>)> {
        let config = Config::from_env()?;
        let profile = Profile::open(&config)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (requests, inbox) = async_channel::unbounded();
        let (outbox, events) = async_channel::bounded(256);
        thread::Builder::new()
            .name("phoenixgram-mtproto".into())
            .spawn(move || {
                runtime.block_on(async {
                    let result = tokio::select! {
                        result = run(&config, &profile, &inbox, &outbox) => result,
                        () = outbox.closed() => return,
                    };
                    if let Err(error) = result {
                        let _ = outbox.send(Event::Disconnected(format!("{error:#}"))).await;
                    }
                });
            })
            .context("Cannot start the MTProto worker")?;
        Ok((Self(requests), events))
    }

    pub(crate) fn send(&self, request: Request) {
        let _ = self.0.try_send(request);
    }
}

async fn run(
    config: &Config,
    profile: &Profile,
    requests: &Receiver<Request>,
    events: &Sender<Event>,
) -> Result<()> {
    let SenderPool {
        runner,
        mut updates,
        handle,
    } = SenderPool::with_configuration(
        profile.session.clone(),
        config.api_id,
        ConnectionParams {
            device_model: "Desktop".into(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            system_lang_code: "en".into(),
            lang_code: "en".into(),
            ..Default::default()
        },
    );
    let client = Telegram::new(handle.clone());
    let driver = tokio::spawn(runner.run());
    let authorized = tokio::time::timeout(Duration::from_secs(30), client.is_authorized())
        .await
        .context("Timed out connecting to Telegram")??;
    if !authorized
        && !auth::authorize(
            &client,
            &handle,
            profile,
            config,
            requests,
            events,
            &mut updates,
        )
        .await?
    {
        return Ok(());
    }
    profile
        .save(config)
        .context("Cannot save the MTProto session")?;
    let tl::enums::updates::State::State(state) =
        client.invoke(&tl::functions::updates::GetState {}).await?;
    profile
        .session
        .set_update_state(UpdateState::All(UpdatesState {
            pts: state.pts,
            qts: state.qts,
            date: state.date,
            seq: state.seq,
            channels: Vec::new(),
        }))
        .await?;
    let mut updates = client
        .stream_updates(updates, UpdatesConfiguration { catch_up: true })
        .await
        .map_err(anyhow::Error::msg)?;
    let (update_tx, update_rx) = async_channel::bounded(256);
    // Keep difference recovery running to completion while other requests use the same connection.
    let stream = tokio::spawn(async move {
        loop {
            let update = updates.next().await;
            let failed = update.is_err();
            if update_tx.send(update).await.is_err() || failed {
                break;
            }
        }
    });
    events.send(Event::Auth(Authorization::Ready, None)).await?;

    let session = profile.session.as_ref();
    let mut dialogs = Dialogs::default();
    let mut dirty = HashSet::new();
    let mut pins = HashSet::new();
    let mut folders_dirty = true;
    let folder_edits = Arc::new(Mutex::new(()));
    let mut folder_suggestions = Arc::new(Vec::new());
    let mut jobs = JoinSet::new();
    for scope in notifications::Scope::ALL {
        let client = client.clone();
        jobs.spawn(async move {
            let result = tokio::time::timeout(
                Duration::from_secs(8),
                notifications::get(&client, scope.input()),
            )
            .await;
            Job::NotificationDefaults(scope, result.ok().and_then(Result::ok))
        });
    }
    let config_client = client.clone();
    jobs.spawn(async move {
        let config = tokio::time::timeout(
            Duration::from_secs(8),
            config_client.invoke(&tl::functions::help::GetConfig {}),
        )
        .await;
        Job::RevokeLimits(config.ok().and_then(Result::ok).map(|config| {
            let tl::enums::Config::Config(config) = config;
            RevokeLimits {
                private_seconds: config.revoke_pm_time_limit,
                group_seconds: config.revoke_time_limit,
                private_inbox: config.revoke_pm_inbox,
            }
        }))
    });
    spawn_profile_load(&mut jobs, &client, &profile.session);
    let mut self_user_id = None::<i64>;
    let mut history_job = None::<tokio::task::AbortHandle>;
    let mut search_job = None::<tokio::task::AbortHandle>;
    let mut recipient_search_job = None::<tokio::task::AbortHandle>;
    let mut message_search_job = None::<tokio::task::AbortHandle>;
    let mut global_search_job = None::<tokio::task::AbortHandle>;
    let mut member_search_job = None::<tokio::task::AbortHandle>;
    let mut date_jump_job = None::<tokio::task::AbortHandle>;
    let mut pinned_messages_job = None::<tokio::task::AbortHandle>;
    let mut photo_view_job = None::<tokio::task::AbortHandle>;
    let mut photo_copy_job = None::<tokio::task::AbortHandle>;
    let mut pending_send = None::<(i64, HashMap<i64, Option<Message>>)>;
    let mut active_download = None::<(MessageKey, Option<oneshot::Sender<()>>)>;
    let mut tick = tokio::time::interval(Duration::from_millis(350));
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let mute_expiry_delay = dialogs.mute_expiry_delay();
        tokio::select! {
            request = requests.recv() => match request {
                Ok(Request::LoadDevices) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(Duration::from_secs(8), devices::load(&client)).await;
                        Job::Devices(match result {
                            Ok(result) => result.map_err(|error| format!("Could not load active sessions. {error}")),
                            Err(_) => Err("Telegram did not respond while loading active sessions.".into()),
                        })
                    });
                }
                Ok(Request::ChangeDevice(change)) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(Duration::from_secs(12), devices::change(&client, change)).await;
                        Job::DeviceChanged(change, match result {
                            Ok(result) => result.map_err(|error| error.to_string()),
                            Err(_) => Err("Telegram did not confirm the change. Refresh to check the session list.".into()),
                        })
                    });
                }
                Ok(Request::OpenSavedMessages(generation)) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(Duration::from_secs(8), client.get_me()).await;
                        Job::SavedMessages(generation, match result {
                            Ok(result) => result.map(Box::new).map_err(|error| error.to_string()),
                            Err(_) => Err("Telegram did not respond.".into()),
                        })
                    });
                }
                Ok(Request::EditFolder(mutation)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    let folder_edits = folder_edits.clone();
                    let suggestions = folder_suggestions.clone();
                    jobs.spawn(async move {
                        let _edit = folder_edits.lock().await;
                        let result = tokio::time::timeout(Duration::from_secs(12), folders::apply(&client, &session, *mutation, &suggestions))
                            .await.unwrap_or_else(|_| Err(anyhow::anyhow!("Telegram did not confirm the folder change.")));
                        Job::FolderEdited(result.map_err(|error| error.to_string()))
                    });
                }
                Ok(Request::LoadFolderSuggestions) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let response = tokio::time::timeout(Duration::from_secs(8),
                            client.invoke(&tl::functions::messages::GetSuggestedDialogFilters {})).await;
                        Job::FolderSuggestions(response.ok().and_then(Result::ok))
                    });
                }
                Ok(Request::List(list)) => {
                    let state = match dialogs.load_list(&client, session, list, events).await {
                        Ok(state) => state,
                        Err(_) => PageState::Failed,
                    };
                    events.send(Event::List(list, state)).await?;
                }
                Ok(Request::DialogAction(chat, action @ (DialogAction::Mute(_) | DialogAction::NotificationSound(_) | DialogAction::NotificationException(_) | DialogAction::ResetNotifications))) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(Duration::from_secs(12), async {
                            let peer = peer_ref(&session, chat).await?;
                            notifications::apply(&client, peer, action).await
                        }).await.unwrap_or_else(|_| Err(anyhow::anyhow!("Telegram did not confirm the change.")));
                        Job::NotificationChange(chat, action, result.map_err(|error| error.to_string()))
                    });
                }
                Ok(Request::LoadNotificationDefaults(scope)) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(Duration::from_secs(8), notifications::get(&client, scope.input())).await;
                        Job::NotificationDefaults(scope, result.ok().and_then(Result::ok))
                    });
                }
                Ok(Request::ChangeNotificationDefault(scope, edit)) => {
                    let client = client.clone();
                    let revision = dialogs.notification_default_revisions[scope as usize];
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(Duration::from_secs(12), notifications::update(&client, scope.input(), Some(edit)))
                            .await.unwrap_or_else(|_| Err(anyhow::anyhow!("Telegram did not confirm the change.")));
                        Job::NotificationDefaultChanged(scope, revision, result.map_err(|error| error.to_string()))
                    });
                }
                Ok(Request::LoadNotificationExceptions(scope)) => {
                    let client = client.clone();
                    let revision = dialogs.notification_revision;
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(Duration::from_secs(12), client.invoke(&tl::functions::account::GetNotifyExceptions {
                            compare_sound: false,
                            compare_stories: false,
                            peer: Some(scope.input()),
                        })).await;
                        Job::NotificationExceptions(scope, revision, result.ok().and_then(Result::ok).map(Box::new))
                    });
                }
                Ok(Request::DialogAction(chat, action)) => {
                    let record = PeerId::from_bot_api_dialog_id(chat)
                        .and_then(|peer| dialogs.records.get(&peer));
                    if let DialogAction::Pin { list, .. } = action
                        && !matches!(list, ChatList::Folder(_))
                        && record.is_none_or(|record| record.archived() != (list == ChatList::Archive))
                    {
                        events.send(Event::DialogActionCompleted(
                            chat, action, Err("This chat changed lists. Open its menu again.".into())
                        )).await?;
                        continue;
                    }
                    let unread_state = record.and_then(dialogs::Record::unread_state);
                    let is_self = record.is_some_and(dialogs::Record::is_self);
                    let client = client.clone();
                    let session = profile.session.clone();
                    let folder_edits = folder_edits.clone();
                    jobs.spawn(async move {
                        let result = async {
                            let peer = peer_ref(&session, chat).await?;
                            dialog_actions::apply(&client, peer, is_self, unread_state, action, &folder_edits).await
                        }.await;
                        Job::DialogAction(chat, action, result.map_err(|error| error.to_string()))
                    });
                }
                Ok(Request::Search { scope, generation, query }) => {
                    let slot = match scope {
                        PeerSearchScope::Sidebar => &mut search_job,
                        PeerSearchScope::Forward => &mut recipient_search_job,
                    };
                    if let Some(previous) = slot.take() { previous.abort(); }
                    let client = client.clone();
                    *slot = Some(jobs.spawn(async move {
                        let found = client.invoke(&tl::functions::contacts::Search {
                            q: query, limit: 5, broadcasts: false, bots: false,
                        }).await;
                        Job::Search(scope, generation, Box::new(found))
                    }));
                }
                Ok(Request::SearchMessages { generation, chat, query, sender, before }) => {
                    if let Some(previous) = message_search_job.take() { previous.abort(); }
                    let client = client.clone();
                    let session = profile.session.clone();
                    message_search_job = Some(jobs.spawn(async move {
                        let page = search_messages(&client, &session, chat, query, sender, before, false).await.map_err(|_| ());
                        Job::SearchMessages(generation, before, page)
                    }));
                }
                Ok(Request::SearchGlobalMessages { generation, query, cursor }) => {
                    if let Some(previous) = global_search_job.take() { previous.abort(); }
                    let client = client.clone();
                    let session = profile.session.clone();
                    global_search_job = Some(jobs.spawn(async move {
                        let page = tokio::time::timeout(
                            Duration::from_secs(12),
                            search::global(&client, &session, query, cursor),
                        ).await;
                        Job::SearchGlobalMessages(generation, cursor, page.ok().and_then(Result::ok).ok_or(()))
                    }));
                }
                Ok(Request::SearchMembers { generation, chat, query, offset }) => {
                    if let Some(previous) = member_search_job.take() { previous.abort(); }
                    let client = client.clone();
                    let session = profile.session.clone();
                    member_search_job = Some(jobs.spawn(async move {
                        let page = tokio::time::timeout(
                            Duration::from_secs(12),
                            search::members(&client, &session, chat, &query, offset),
                        ).await;
                        Job::SearchMembers(generation, offset, page.ok().and_then(Result::ok).ok_or(()))
                    }));
                }
                Ok(Request::ResolveHistoryDate { generation, chat, start }) => {
                    if let Some(previous) = date_jump_job.take() { previous.abort(); }
                    let client = client.clone();
                    let session = profile.session.clone();
                    date_jump_job = Some(jobs.spawn(async move {
                        let target = tokio::time::timeout(
                            Duration::from_secs(12),
                            search::resolve_date(&client, &session, chat, start),
                        ).await;
                        Job::HistoryDate(generation, target.ok().and_then(Result::ok).ok_or(()))
                    }));
                }
                Ok(Request::PinnedMessages { generation, chat, before }) => {
                    if let Some(previous) = pinned_messages_job.take() { previous.abort(); }
                    if before == 0 && chat > 0
                        && PeerId::from_bot_api_dialog_id(chat)
                            .and_then(|peer| dialogs.records.get(&peer))
                            .is_some_and(|record| !record.is_self())
                    {
                        let client = client.clone();
                        let session = profile.session.clone();
                        jobs.spawn(async move {
                            Job::PrivateMessagePinPermission(chat, private_pin_permission(&client, &session, chat).await.ok())
                        });
                    }
                    let client = client.clone();
                    let session = profile.session.clone();
                    pinned_messages_job = Some(jobs.spawn(async move {
                        let page = search_messages(&client, &session, chat, String::new(), None, before, true).await.map_err(|_| ());
                        Job::PinnedMessages(generation, before, page)
                    }));
                }
                Ok(Request::ChangeMessagePin(target, change)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = change_message_pin(&client, &session, target, change).await;
                        Job::MessagePin(target, change, result.map_err(|error| error.to_string()))
                    });
                }
                Ok(Request::UnpinAllMessages(chat)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = unpin_all_messages(&client, &session, chat).await;
                        Job::UnpinAll(chat, result.map_err(|error| error.to_string()))
                    });
                }
                Ok(Request::History { request, chat, position }) => {
                    if let Some(previous) = history_job.take() { previous.abort(); }
                    let client = client.clone();
                    let session = profile.session.clone();
                    history_job = Some(jobs.spawn(async move {
                        Job::History(request, history(&client, &session, chat, position).await.map_err(|_| ()))
                    }));
                }
                Ok(Request::ReadHistory(target)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = async {
                            let peer = peer_ref(&session, target.chat).await?;
                            let id = i32::try_from(target.id)?;
                            tokio::time::timeout(
                                Duration::from_secs(12),
                                dialog_actions::read_history(&client, peer, id),
                            ).await??;
                            Ok::<_, anyhow::Error>((peer.id, id))
                        }.await;
                        Job::HistoryRead(target, result.ok())
                    });
                }
                Ok(Request::ResolveMention(generation, username)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(Duration::from_secs(10),
                            search::resolve_mention(&client,&session,&username)).await
                            .unwrap_or_else(|_| Err("Telegram did not respond.".into()));
                        Job::MentionResolved(generation,result.map(Box::new))
                    });
                }
                Ok(Request::ToggleTask(target, task, done)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(Duration::from_secs(10),
                            cards::toggle_task(&client,&session,target,task,done)).await.ok().and_then(Result::ok);
                        Job::TaskResult(target, task, result)
                    });
                }
                Ok(Request::BotCallback(key, data)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let answer = tokio::time::timeout(Duration::from_secs(10),
                            bots::callback(&client, &session, key.target, data)).await.ok().and_then(Result::ok);
                        Job::BotCallback(key, answer.ok_or(()))
                    });
                }
                Ok(Request::Send { chat, text, attachment, reply_to, origin }) => {
                    pending_send = Some((chat, HashMap::new()));
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        Job::Send(chat, origin, send(&client, &session, chat, text, attachment, reply_to, origin).await
                            .map_err(|error| error.to_string()))
                    });
                }
                Ok(Request::MessageAction(target, action)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move { message_action(&client, &session, target, action).await });
                }
                Ok(Request::CheckPrivateCopy(target)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = check_private_copy(&client, &session, target).await.map_err(|error| error.to_string());
                        Job::MessageAction(Event::PrivateCopyChecked(target, result))
                    });
                }
                Ok(Request::PhotoIndex(target)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = photo_index(&client, &session, target).await.ok();
                        Job::MessageAction(Event::PhotoIndex(target, result))
                    });
                }
                Ok(Request::ExportMessageLink(target)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        Job::MessageLink(target, export_message_link(&client, &session, target).await.ok())
                    });
                }
                Ok(Request::Forward { batch, destination, options }) => {
                    let target = batch.first();
                    let count = batch.ids.len();
                    if let ForwardDestination::Chat(chat) = destination {
                        pending_send = Some((chat, HashMap::new()));
                    }
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = forwarding::forward(&client, &session, batch, destination, options)
                            .await.map_err(|error| error.to_string());
                        Job::Forwarded(target, destination, count, result)
                    });
                }
                Ok(Request::DownloadMedia { target, media, destination }) => {
                    if active_download.is_none() {
                        let (cancel, cancellation) = oneshot::channel();
                        active_download = Some((target, Some(cancel)));
                        let client = client.clone();
                        let session = profile.session.clone();
                        let events = events.clone();
                        jobs.spawn(async move {
                            let result = downloads::download(
                                &client, &session, &events, target, media, destination, cancellation,
                            ).await;
                            Job::DownloadFinished(target, result)
                        });
                    }
                }
                Ok(Request::LoadPhoto(request)) => {
                    let mut slot = match request.purpose {
                        PhotoPurpose::Preview => None,
                        PhotoPurpose::View => Some(&mut photo_view_job),
                        PhotoPurpose::Copy => Some(&mut photo_copy_job),
                    };
                    if let Some(job) = slot.as_mut().and_then(|slot| slot.take()) {
                        job.abort();
                    }
                    let client = client.clone();
                    let session = profile.session.clone();
                    let job = jobs.spawn(async move {
                        let result = photos::load(&client, &session, request).await
                            .map_err(|error| error.to_string());
                        Job::PhotoLoaded(request, result)
                    });
                    if let Some(slot) = slot {
                        *slot = Some(job);
                    }
                }
                Ok(Request::LoadAvatar(key)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = photos::load_avatar(&client, &session, key).await.map_err(|_| ());
                        Job::AvatarLoaded(key, result)
                    });
                }
                Ok(Request::LoadMediaThumb(thumb)) => {
                    let client = client.clone();
                    let doc_id = thumb.doc_id;
                    jobs.spawn(async move {
                        let result = photos::load_media_thumb(&client, &thumb).await.map_err(|_| ());
                        Job::MediaThumbLoaded(doc_id, result)
                    });
                }
                Ok(Request::LoadMediaFile(thumb)) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let result = photos::load_media_file(&client, &thumb).await.map_err(|_| ());
                        Job::MediaFileLoaded(thumb, result)
                    });
                }
                Ok(Request::LoadCustomEmoji(ids)) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let result = load_custom_emoji(&client, &ids).await.map_err(|_| ());
                        Job::CustomEmojiLoaded(ids, result)
                    });
                }
                Ok(Request::LoadRecentStickers) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let stickers = load_recent_stickers(&client).await.unwrap_or_default();
                        Job::RecentStickersLoaded(stickers)
                    });
                }
                Ok(Request::LoadSavedGifs) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let gifs = load_saved_gifs(&client).await.unwrap_or_default();
                        Job::SavedGifsLoaded(gifs)
                    });
                }
                Ok(Request::LoadEmojiKeywords { lang, from_version }) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let result = load_emoji_keywords(&client, &lang, from_version)
                            .await
                            .map_err(|_| ());
                        Job::EmojiKeywordsLoaded(lang, result)
                    });
                }
                Ok(Request::SendDocumentMedia {
                    chat,
                    doc,
                    reply_to,
                }) => {
                    pending_send = Some((chat, HashMap::new()));
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        Job::Send(
                            chat,
                            SendOrigin::Composer,
                            send_document_media(&client, &session, chat, doc, reply_to)
                                .await
                                .map_err(|error| error.to_string()),
                        )
                    });
                }
                Ok(Request::LoadProfile) => {
                    spawn_profile_load(&mut jobs, &client, &profile.session);
                }
                Ok(Request::SaveProfileName {
                    first_name,
                    last_name,
                }) => {
                    spawn_profile_save(
                        &mut jobs,
                        &client,
                        &profile.session,
                        "Timed out saving profile name.",
                        move |client, session| async move {
                            save_profile_name(&client, &session, first_name, last_name).await
                        },
                    );
                }
                Ok(Request::SaveProfileBio(bio)) => {
                    spawn_profile_save(
                        &mut jobs,
                        &client,
                        &profile.session,
                        "Timed out saving bio.",
                        move |client, session| async move { save_profile_bio(&client, &session, bio).await },
                    );
                }
                Ok(Request::CheckUsername(username)) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(8),
                            check_username(&client, &username),
                        )
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Timed out checking username.")))
                        .map_err(|error| error.to_string());
                        Job::UsernameChecked {
                            username,
                            available: result,
                        }
                    });
                }
                Ok(Request::SaveUsername(username)) => {
                    spawn_profile_save(
                        &mut jobs,
                        &client,
                        &profile.session,
                        "Timed out updating username.",
                        move |client, session| async move {
                            save_username(&client, &session, username).await
                        },
                    );
                }
                Ok(Request::UploadProfilePhoto(path)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(30),
                            upload_profile_photo(&client, &session, path),
                        )
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Timed out uploading photo.")))
                        .map_err(|error| error.to_string());
                        Job::ProfileSaved(result)
                    });
                }
                Ok(Request::DeleteProfilePhoto) => {
                    spawn_profile_save(
                        &mut jobs,
                        &client,
                        &profile.session,
                        "Timed out deleting photo.",
                        move |client, session| async move { delete_profile_photo(&client, &session).await },
                    );
                }
                Ok(Request::LoadPeerInfo(chat)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(10),
                            load_peer_info(&client, &session, chat),
                        )
                        .await;
                        Job::PeerInfoLoaded(
                            chat,
                            match result {
                                Ok(result) => result.map_err(|error| error.to_string()),
                                Err(_) => Err("Telegram did not respond while loading chat info.".into()),
                            },
                        )
                    });
                }
                Ok(Request::SendReaction {
                    chat,
                    message_id,
                    reaction,
                }) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(8),
                            send_reaction(&client, &session, chat, message_id, reaction),
                        )
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .flatten();
                        Job::ReactionSent(chat, message_id, result)
                    });
                }
                Ok(Request::SetUserBlocked { user, blocked }) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(8),
                            set_user_blocked(&client, &session, user, blocked),
                        )
                        .await;
                        Job::UserBlocked(
                            user,
                            match result {
                                Ok(result) => result.map_err(|error| error.to_string()),
                                Err(_) => Err("Telegram did not confirm block state.".into()),
                            },
                        )
                    });
                }
                Ok(Request::SendTyping(chat)) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    tokio::spawn(async move {
                        if let Ok(peer) = peer_ref(&session, chat).await {
                            let _ = tokio::time::timeout(
                                Duration::from_secs(5),
                                client.invoke(&tl::functions::messages::SetTyping {
                                    peer: peer.into(),
                                    top_msg_id: None,
                                    action: tl::enums::SendMessageAction::SendMessageTypingAction,
                                }),
                            )
                            .await;
                        }
                    });
                }
                Ok(Request::VotePoll {
                    poll_id,
                    chat,
                    message_id,
                    options,
                }) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(10),
                            vote_poll(&client, &session, chat, message_id, poll_id, options),
                        )
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .flatten();
                        Job::PollVoted(poll_id,result)
                    });
                }
                Ok(Request::LoadContacts) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(12),
                            load_contacts(&client, &session),
                        )
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Timed out loading contacts.")))
                        .map_err(|error| error.to_string());
                        Job::ContactsLoaded(result)
                    });
                }
                Ok(Request::CreateGroup { title, members }) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(15),
                            create_group(&client, &session, title, members),
                        )
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Timed out creating group.")))
                        .map_err(|error| error.to_string());
                        Job::ChatCreated(result)
                    });
                }
                Ok(Request::CreateChannel { title, about }) => {
                    let client = client.clone();
                    let session = profile.session.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(15),
                            create_channel(&client, &session, title, about),
                        )
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Timed out creating channel.")))
                        .map_err(|error| error.to_string());
                        Job::ChatCreated(result)
                    });
                }
                Ok(Request::LogOut) => {
                    let client = client.clone();
                    jobs.spawn(async move {
                        let result = tokio::time::timeout(
                            Duration::from_secs(10),
                            client.invoke(&tl::functions::auth::LogOut {}),
                        )
                        .await
                        .map_err(|_| "Timed out logging out.".to_owned())
                        .and_then(|res| res.map(|_| ()).map_err(|e| e.to_string()));
                        Job::LoggedOut(result)
                    });
                }
                Ok(Request::CancelDownload(target)) => {
                    if let Some((active, cancel)) = active_download.as_mut()
                        && *active == target
                        && let Some(cancel) = cancel.take()
                    {
                        let _ = cancel.send(());
                    }
                }
                Ok(Request::Auth(_)) => {}
                Err(_) => break,
            },
            result = jobs.join_next(), if !jobs.is_empty() => {
                match result {
                    Some(Ok(Job::Devices(result))) => events.send(Event::Devices(result)).await?,
                    Some(Ok(Job::DeviceChanged(change, result))) => {
                        events.send(Event::DeviceChanged(change, result)).await?;
                    }
                    Some(Ok(Job::SavedMessages(generation, result))) => {
                        let result = match result {
                            Ok(user) => dialogs.register_saved_messages(*user, session, events)
                                .await.map_err(|error| error.to_string()),
                            Err(error) => Err(error),
                        };
                        events.send(Event::SavedMessages(generation, result)).await?;
                    }
                    Some(Ok(Job::RevokeLimits(Some(limits)))) => events.send(Event::RevokeLimits(limits)).await?,
                    Some(Ok(Job::History(request, messages))) => events.send(Event::History(request, messages)).await?,
                    Some(Ok(Job::HistoryRead(target, result))) => {
                        if let Some((peer, id)) = result {
                            dialogs.read_inbox(peer, id, None, events).await?;
                            dirty.insert(peer);
                        }
                        events.send(Event::HistoryRead(target, result.is_some())).await?;
                    }
                    Some(Ok(Job::SearchMessages(generation, before, result))) => {
                        events.send(Event::SearchMessages(generation, before, result)).await?;
                    }
                    Some(Ok(Job::SearchGlobalMessages(generation, cursor, result))) => {
                        let page = match result {
                            Ok(search::GlobalResults { page, peers }) => {
                                dialogs.register_message_search_chats(&page.results, peers, events).await?;
                                Ok(page)
                            }
                            Err(()) => Err(()),
                        };
                        events.send(Event::SearchGlobalMessages(generation, cursor, page)).await?;
                    }
                    Some(Ok(Job::SearchMembers(generation, offset, result))) => {
                        events.send(Event::SearchMembers(generation, offset, result)).await?;
                    }
                    Some(Ok(Job::HistoryDate(generation, result))) => {
                        events.send(Event::HistoryDate(generation, result)).await?;
                    }
                    Some(Ok(Job::PinnedMessages(generation, before, result))) => {
                        events.send(Event::PinnedMessages(generation, before, result)).await?;
                    }
                    Some(Ok(Job::PrivateMessagePinPermission(chat, Some(allowed)))) => {
                        events.send(Event::PrivateMessagePinPermission(chat, allowed)).await?;
                    }
                    Some(Ok(Job::MessagePin(target, change, result))) => {
                        if result.is_ok() {
                            events.send(Event::MessagePinsChanged {
                                chat: target.chat, ids: vec![target.id],
                                pinned: !matches!(change, MessagePinChange::Unpin),
                            }).await?;
                        }
                        events.send(Event::MessagePinCompleted(target, result)).await?;
                    }
                    Some(Ok(Job::UnpinAll(chat, result))) => {
                        events.send(Event::UnpinAllCompleted(chat, result)).await?;
                    }
                    Some(Ok(Job::DialogAction(chat, action, result))) => {
                        if let DialogAction::Pin { list: ChatList::Folder(_), .. } = action {
                            folders_dirty = dialogs.load_filters(&client, session, events).await.is_err();
                        } else if let Some(peer) = PeerId::from_bot_api_dialog_id(chat) {
                            if dialogs.refresh(&client, session, &[peer], events, None).await.is_err() {
                                dirty.insert(peer);
                            }
                            let affected_lists: &[ChatList] = match &action {
                                DialogAction::Archive(_) => &[ChatList::Main, ChatList::Archive],
                                DialogAction::Pin { list, .. } => std::slice::from_ref(list),
                                DialogAction::Unread(_) | DialogAction::Mute(_) | DialogAction::NotificationSound(_)
                                | DialogAction::NotificationException(_) | DialogAction::ResetNotifications
                                | DialogAction::Join => &[],
                            };
                            for &list in affected_lists {
                                if dialogs.load_pins(&client, session, list, events).await.is_err() {
                                    pins.insert(list);
                                }
                            }
                        }
                        events.send(Event::DialogActionCompleted(chat, action, result)).await?;
                    }
                    Some(Ok(Job::FolderEdited(result))) => {
                        folders_dirty = dialogs.load_filters(&client, session, events).await.is_err();
                        events.send(Event::FolderEdited(result)).await?;
                    }
                    Some(Ok(Job::FolderSuggestions(result))) => {
                        let projected = if let Some(result) = result {
                            let projected = result.iter().filter_map(folders::project_suggestion).collect();
                            folder_suggestions = Arc::new(result);
                            Ok(projected)
                        } else {
                            Err(())
                        };
                        events.send(Event::FolderSuggestions(projected)).await?;
                    }
                    Some(Ok(Job::NotificationChange(chat, action, result))) => {
                        let result = match result {
                            Ok(settings) => {
                                if let Some(peer) = PeerId::from_bot_api_dialog_id(chat) {
                                    dialogs.set_notifications(peer, settings, events).await?;
                                    dirty.insert(peer);
                                }
                                Ok(())
                            }
                            Err(error) => Err(error),
                        };
                        events.send(Event::DialogActionCompleted(chat, action, result)).await?;
                    }
                    Some(Ok(Job::NotificationDefaults(scope, Some(settings)))) => {
                        dialogs.set_notification_defaults(scope, settings, true, events).await?;
                    }
                    Some(Ok(Job::NotificationDefaults(scope, None))) => {
                        events.send(Event::NotificationDefaults(scope, None)).await?;
                    }
                    Some(Ok(Job::NotificationDefaultChanged(scope, revision, result))) => {
                        let result = match result {
                            Ok(settings) => {
                                let current = dialogs.notification_default_revisions[scope as usize];
                                if current == revision {
                                    dialogs.set_notification_defaults(scope, settings, false, events).await?;
                                } else {
                                    let client = client.clone();
                                    jobs.spawn(async move {
                                        let result = tokio::time::timeout(Duration::from_secs(8), notifications::get(&client, scope.input())).await;
                                        Job::RefreshedNotificationDefaults(scope, current, result.ok().and_then(Result::ok))
                                    });
                                }
                                Ok(())
                            }
                            Err(error) => Err(error),
                        };
                        events.send(Event::NotificationDefaultChanged(scope, result)).await?;
                    }
                    Some(Ok(Job::RefreshedNotificationDefaults(scope, revision, Some(settings)))) => {
                        if dialogs.notification_default_revisions[scope as usize] == revision {
                            dialogs.set_notification_defaults(scope, settings, false, events).await?;
                        }
                    }
                    Some(Ok(Job::NotificationExceptions(scope, revision, response))) => {
                        let loaded = if let Some(updates) = response {
                            dialogs.apply_notification_exceptions(&client, session, scope, revision, *updates, events).await.is_ok()
                        } else { false };
                        events.send(Event::NotificationExceptions(scope, loaded)).await?;
                    }
                    Some(Ok(Job::Search(scope, generation, found))) => {
                        let result = match *found {
                            Ok(found) => dialogs.search_results(&client, session, found.into(), events).await.map_err(|_| ()),
                            Err(error) if error.is("QUERY_TOO_SHORT") => Ok(Vec::new()),
                            Err(_) => Err(()),
                        };
                        events.send(Event::Search(scope, generation, result)).await?;
                    }
                    Some(Ok(Job::MentionResolved(generation, result))) => {
                        let result = match result {
                            Ok(peer) => {
                                let id = peer.id().bot_api_dialog_id_unchecked();
                                dialogs.register_profile_peer(*peer,events).await?;
                                Ok(id)
                            }
                            Err(error) => Err(error),
                        };
                        events.send(Event::MentionResolved(generation,result)).await?;
                    }
                    Some(Ok(Job::TaskResult(target, task, done))) => {
                        events.send(Event::TaskResult(target,task,done)).await?;
                    }
                    Some(Ok(Job::BotCallback(key, result))) => {
                        events.send(Event::BotCallback(key, result)).await?;
                    }
                    Some(Ok(Job::Send(chat, origin, result))) => {
                        let changes = pending_send.take().map(|(_, changes)| changes).unwrap_or_default();
                        let result = match result {
                            Ok(message) => {
                                if let Some(message) = message {
                                    let reconciled = changes.get(&message.id).cloned().unwrap_or(Some(message));
                                    if let Some(message) = reconciled { events.send(Event::New(message)).await?; }
                                }
                                if let Some(peer) = PeerId::from_bot_api_dialog_id(chat) { dirty.insert(peer); }
                                Ok(())
                            }
                            Err(error) => Err(error),
                        };
                        events.send(Event::Sent { chat, origin, result }).await?;
                    }
                    Some(Ok(Job::MessageAction(event))) => {
                        if let Event::DeleteCompleted(target, Ok(())) = &event {
                            if let Some(peer) = PeerId::from_bot_api_dialog_id(target.chat) {
                                dirty.insert(peer);
                            }
                            events.send(Event::Delete { chat: Some(target.chat), ids: vec![target.id] }).await?;
                        }
                        events.send(event).await?;
                    }
                    Some(Ok(Job::MessageLink(target, Some(link)))) => {
                        events.send(Event::MessageLink(target, link)).await?;
                    }
                    Some(Ok(Job::Forwarded(target, destination, count, result))) => {
                        let changes = match destination {
                            ForwardDestination::Chat(_) => pending_send.take().map(|(_, changes)| changes).unwrap_or_default(),
                            ForwardDestination::Saved => HashMap::new(),
                        };
                        let result = match result {
                            Ok((peer, messages)) => {
                                dirty.insert(peer);
                                let complete = messages.len() == count;
                                if matches!(destination, ForwardDestination::Chat(_)) {
                                    for message in messages {
                                        if let Some(message) = changes.get(&message.id).cloned().unwrap_or(Some(message)) {
                                            events.send(Event::New(message)).await?;
                                        }
                                    }
                                }
                                Ok(complete)
                            }
                            Err(error) => Err(error),
                        };
                        events.send(Event::Forwarded(target, destination, result)).await?;
                    }
                    Some(Ok(Job::DownloadFinished(target, result))) => {
                        active_download = None;
                        events.send(Event::DownloadFinished(target, result)).await?;
                    }
                    Some(Ok(Job::PhotoLoaded(request, result))) => {
                        events.send(Event::PhotoLoaded(request, result)).await?;
                    }
                    Some(Ok(Job::AvatarLoaded(key, result))) => {
                        events.send(Event::AvatarLoaded(key, result)).await?;
                    }
                    Some(Ok(Job::MediaThumbLoaded(doc_id, result))) => {
                        events.send(Event::MediaThumbLoaded(doc_id, result)).await?;
                    }
                    Some(Ok(Job::MediaFileLoaded(thumb, result))) => {
                        events.send(Event::MediaFileLoaded(thumb, result)).await?;
                    }
                    Some(Ok(Job::CustomEmojiLoaded(ids, result))) => {
                        events.send(Event::CustomEmojiLoaded(ids, result)).await?;
                    }
                    Some(Ok(Job::RecentStickersLoaded(stickers))) => {
                        events.send(Event::RecentStickersLoaded(stickers)).await?;
                    }
                    Some(Ok(Job::SavedGifsLoaded(gifs))) => {
                        events.send(Event::SavedGifsLoaded(gifs)).await?;
                    }
                    Some(Ok(Job::EmojiKeywordsLoaded(lang, result))) => {
                        events.send(Event::EmojiKeywordsLoaded { lang, result }).await?;
                    }
                    Some(Ok(Job::ContactsLoaded(result))) => {
                        events.send(Event::ContactsLoaded(result)).await?;
                    }
                    Some(Ok(Job::ChatCreated(result))) => {
                        if let Ok(chat_id) = result
                            && let Some(peer_id) = PeerId::from_bot_api_dialog_id(chat_id)
                        {
                            dirty.insert(peer_id);
                        }
                        events.send(Event::ChatCreated(result)).await?;
                    }
                    Some(Ok(Job::LoggedOut(result))) => {
                        let ok = result.is_ok();
                        events.send(Event::LoggedOut(result)).await?;
                        if ok {
                            return Ok(());
                        }
                    }
                    Some(Ok(Job::PollVoted(poll_id, update))) => {
                        let update = update.filter(|u|u.id == poll_id);
                        let ok = update.is_some();
                        if let Some(update) = update { events.send(Event::PollUpdated(update)).await?; }
                        events.send(Event::VoteFinished(poll_id,ok)).await?;
                    }
                    Some(Ok(Job::ProfileLoaded(result))) => {
                        if let Ok(ref profile_data) = result {
                            self_user_id = Some(profile_data.id);
                        }
                        events.send(Event::ProfileLoaded(result)).await?;
                    }
                    Some(Ok(Job::ProfileSaved(result))) => {
                        if let Ok(ref profile_data) = result {
                            self_user_id = Some(profile_data.id);
                            dirty.insert(PeerId::user_unchecked(profile_data.id));
                        }
                        events.send(Event::ProfileSaved(result)).await?;
                    }
                    Some(Ok(Job::UsernameChecked {
                        username,
                        available,
                    })) => {
                        events
                            .send(Event::UsernameChecked {
                                username,
                                available,
                            })
                            .await?;
                    }
                    Some(Ok(Job::PeerInfoLoaded(chat, result))) => {
                        let result = match result {
                            Ok((info, peer)) => {
                                if let Some(peer) = peer { dialogs.register_profile_peer(*peer, events).await?; }
                                Ok(info)
                            }
                            Err(error) => Err(error),
                        };
                        events.send(Event::PeerInfoLoaded(chat, result)).await?;
                    }
                    Some(Ok(Job::ReactionSent(chat, message_id, Some(reactions)))) => {
                        events
                            .send(Event::MessageReactionsUpdated {
                                chat,
                                message_id,
                                reactions,
                            })
                            .await?;
                    }
                    Some(Ok(Job::UserBlocked(user, result))) => {
                        events.send(Event::UserBlocked(user, result)).await?;
                    }
                    Some(Err(error)) if !error.is_cancelled() => return Err(error).context("MTProto request task failed"),
                    _ => {}
                }
            },
            update = update_rx.recv() => {
                match update?? {
                    Update::NewMessage(message) => {
                        dirty.insert(message.peer_id());
                        if let Some(message) = project_live_message(&message.into_inner()) {
                            events.send(Event::New(message)).await?;
                        }
                    }
                    Update::MessageEdited(message) => {
                        dirty.insert(message.peer_id());
                        if let Some(message) = project_live_message(&message.into_inner()) {
                            if let Some((chat, changes)) = pending_send.as_mut()
                                && *chat == message.chat
                            {
                                changes.entry(message.id).and_modify(|saved| {
                                    if saved.is_some() { *saved = Some(message.clone()); }
                                }).or_insert_with(|| Some(message.clone()));
                            }
                            events.send(Event::Edit(message)).await?;
                        }
                    }
                    Update::MessageDeleted(deletion) => {
                        let peer = deletion.channel_id().map(PeerId::channel_unchecked);
                        if let Some(peer) = peer {
                            dirty.insert(peer);
                        } else {
                            dirty.extend(dialogs.records.iter().filter_map(|(&peer, row)| {
                                (peer.kind() != grammers_client::session::types::PeerKind::Channel
                                    && deletion.messages().contains(&row.top_id)).then_some(peer)
                            }));
                        }
                        if let Some((chat, changes)) = pending_send.as_mut()
                            && let Some(sending_to) = PeerId::from_bot_api_dialog_id(*chat)
                            && (peer == Some(sending_to) || (peer.is_none()
                                && sending_to.kind() != grammers_client::session::types::PeerKind::Channel))
                        {
                            changes.extend(deletion.messages().iter().map(|&id| (i64::from(id), None)));
                        }
                        events.send(Event::Delete {
                            chat: peer.map(PeerId::bot_api_dialog_id_unchecked),
                            ids: deletion.into_messages().into_iter().map(i64::from).collect(),
                        }).await?;
                    }
                    Update::Raw(update) => {
                        use tl::enums::{DialogPeer, NotifyPeer, Update as Raw};
                        match update.raw {
                            Raw::NewAuthorization(_) => events.send(Event::DevicesInvalidated).await?,
                            Raw::DialogFilter(_) | Raw::DialogFilters | Raw::DialogFilterOrder(_) => {
                                folders_dirty = true;
                            }
                            Raw::ReadHistoryInbox(update) => {
                                let peer = PeerId::from(&update.peer);
                                if !dialogs.read_inbox(peer, update.max_id, Some(update.still_unread_count), events).await? {
                                    dirty.insert(peer);
                                }
                            }
                            Raw::PinnedMessages(update) => {
                                events.send(Event::MessagePinsChanged {
                                    chat: PeerId::from(&update.peer).bot_api_dialog_id_unchecked(),
                                    ids: update.messages.into_iter().map(i64::from).collect(),
                                    pinned: update.pinned,
                                }).await?;
                            }
                            Raw::PinnedChannelMessages(update) => {
                                events.send(Event::MessagePinsChanged {
                                    chat: PeerId::channel_unchecked(update.channel_id).bot_api_dialog_id_unchecked(),
                                    ids: update.messages.into_iter().map(i64::from).collect(),
                                    pinned: update.pinned,
                                }).await?;
                            }
                            Raw::ReadChannelInbox(update) => {
                                let peer = PeerId::channel_unchecked(update.channel_id);
                                if !dialogs.read_inbox(peer, update.max_id, Some(update.still_unread_count), events).await? {
                                    dirty.insert(peer);
                                }
                            }
                            Raw::ReadHistoryOutbox(update) => {
                                let peer = PeerId::from(&update.peer);
                                if !dialogs.read_outbox(peer, update.max_id, events).await? {
                                    dirty.insert(peer);
                                }
                            }
                            Raw::ReadChannelOutbox(update) => {
                                let peer = PeerId::channel_unchecked(update.channel_id);
                                if !dialogs.read_outbox(peer, update.max_id, events).await? {
                                    dirty.insert(peer);
                                }
                            }
                            Raw::FolderPeers(update) => {
                                for tl::enums::FolderPeer::Peer(peer) in update.folder_peers {
                                    dirty.insert(PeerId::from(&peer.peer));
                                }
                                pins.extend([ChatList::Main, ChatList::Archive]);
                            }
                            Raw::DialogPinned(update) => {
                                if let DialogPeer::Peer(peer) = update.peer { dirty.insert(PeerId::from(&peer.peer)); }
                                pins.insert(physical_list(update.folder_id));
                            }
                            Raw::PinnedDialogs(update) => { pins.insert(physical_list(update.folder_id)); }
                            Raw::User(update) => {
                                let user_id = update.user_id;
                                dirty.insert(PeerId::user_unchecked(user_id));
                                if self_user_id == Some(user_id) {
                                    spawn_profile_load(&mut jobs, &client, &profile.session);
                                }
                            }
                            Raw::UserName(update) => {
                                let user_id = update.user_id;
                                dirty.insert(PeerId::user_unchecked(user_id));
                                if self_user_id == Some(user_id) {
                                    spawn_profile_load(&mut jobs, &client, &profile.session);
                                }
                            }
                            Raw::Chat(update) => { dirty.insert(PeerId::chat_unchecked(update.chat_id)); }
                            Raw::Channel(update) => { dirty.insert(PeerId::channel_unchecked(update.channel_id)); }
                            Raw::DialogUnreadMark(update) => {
                                if let DialogPeer::Peer(peer) = update.peer { dirty.insert(PeerId::from(&peer.peer)); }
                            }
                            Raw::NotifySettings(update) => {
                                let tl::enums::PeerNotifySettings::Settings(settings) = update.notify_settings;
                                if let NotifyPeer::Peer(peer) = update.peer {
                                    let peer = PeerId::from(&peer.peer);
                                    dialogs.set_notifications(peer, settings, events).await?;
                                    dirty.insert(peer);
                                } else if let Some(scope) = notifications::Scope::from_update(update.peer) {
                                    dialogs.set_notification_defaults(scope, settings, false, events).await?;
                                }
                            }
                            Raw::DraftMessage(update) => { dirty.insert(PeerId::from(&update.peer)); }
                            Raw::UserStatus(update) => {
                                events
                                    .send(Event::PeerStatusUpdated {
                                        user_id: PeerId::user_unchecked(update.user_id)
                                            .bot_api_dialog_id_unchecked(),
                                        status: project_user_status(Some(&update.status)),
                                    })
                                    .await?;
                            }
                            Raw::UserTyping(update) => {
                                let chat = PeerId::user_unchecked(update.user_id)
                                    .bot_api_dialog_id_unchecked();
                                events
                                    .send(Event::PeerTyping {
                                        chat,
                                        sender: Some(chat),
                                        action: project_typing_action(&update.action),
                                        expires_at: dialogs::stamp() + 6,
                                    })
                                    .await?;
                            }
                            Raw::ChatUserTyping(update) => {
                                events
                                    .send(Event::PeerTyping {
                                        chat: PeerId::chat_unchecked(update.chat_id)
                                            .bot_api_dialog_id_unchecked(),
                                        sender: Some(
                                            PeerId::from(&update.from_id)
                                                .bot_api_dialog_id_unchecked(),
                                        ),
                                        action: project_typing_action(&update.action),
                                        expires_at: dialogs::stamp() + 6,
                                    })
                                    .await?;
                            }
                            Raw::ChannelUserTyping(update) => {
                                events
                                    .send(Event::PeerTyping {
                                        chat: PeerId::channel_unchecked(update.channel_id)
                                            .bot_api_dialog_id_unchecked(),
                                        sender: Some(
                                            PeerId::from(&update.from_id)
                                                .bot_api_dialog_id_unchecked(),
                                        ),
                                        action: project_typing_action(&update.action),
                                        expires_at: dialogs::stamp() + 6,
                                    })
                                    .await?;
                            }
                            Raw::MessageReactions(update) => {
                                events
                                    .send(Event::MessageReactionsUpdated {
                                        chat: PeerId::from(&update.peer)
                                            .bot_api_dialog_id_unchecked(),
                                        message_id: i64::from(update.msg_id),
                                        reactions: project_reactions(Some(&update.reactions)),
                                    })
                                    .await?;
                            }
                            Raw::MessagePoll(update) => {
                                events.send(Event::PollUpdated(project_poll_update(&update))).await?;
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            },
            _ = tokio::time::sleep(mute_expiry_delay.unwrap_or_default()), if mute_expiry_delay.is_some() => {
                dialogs.expire_mutes(events).await?;
            }
            _ = tick.tick(), if folders_dirty || !dirty.is_empty() || !pins.is_empty() => {
                if folders_dirty {
                    folders_dirty = false;
                    if dialogs.load_filters(&client, session, events).await.is_err() {
                        events.send(Event::Notice("Could not load chat folders.".into())).await?;
                    }
                }
                for list in pins.drain() {
                    let _ = dialogs.load_pins(&client, session, list, events).await;
                }
                let peers: Vec<_> = dirty.drain().collect();
                for chunk in peers.chunks(50) {
                    let _ = dialogs.refresh(&client, session, chunk, events, None).await;
                }
            }
        }
    }
    stream.abort();
    jobs.shutdown().await;
    handle.quit();
    let _ = driver.await;
    Ok(())
}

enum Job {
    Devices(Result<crate::devices::DeviceSessions, String>),
    DeviceChanged(crate::devices::DeviceChange, Result<(), String>),
    SavedMessages(u64, Result<Box<User>, String>),
    FolderEdited(Result<(), String>),
    FolderSuggestions(Option<Vec<tl::enums::DialogFilterSuggested>>),
    RevokeLimits(Option<RevokeLimits>),
    DialogAction(i64, DialogAction, Result<(), String>),
    NotificationDefaults(notifications::Scope, Option<notifications::Settings>),
    NotificationDefaultChanged(
        notifications::Scope,
        u64,
        Result<notifications::Settings, String>,
    ),
    RefreshedNotificationDefaults(notifications::Scope, u64, Option<notifications::Settings>),
    NotificationExceptions(notifications::Scope, u64, Option<Box<tl::enums::Updates>>),
    NotificationChange(i64, DialogAction, Result<notifications::Settings, String>),
    History(u64, Result<HistoryPage, ()>),
    HistoryRead(MessageKey, Option<(PeerId, i32)>),
    SearchMessages(u64, i32, Result<MessageSearchPage, ()>),
    SearchGlobalMessages(
        u64,
        Option<GlobalSearchCursor>,
        Result<search::GlobalResults, ()>,
    ),
    SearchMembers(u64, i32, Result<SearchMemberPage, ()>),
    HistoryDate(u64, Result<Option<MessageKey>, ()>),
    PinnedMessages(u64, i32, Result<MessageSearchPage, ()>),
    PrivateMessagePinPermission(i64, Option<bool>),
    MessagePin(MessageKey, MessagePinChange, Result<(), String>),
    UnpinAll(i64, Result<(), String>),
    Search(
        PeerSearchScope,
        u64,
        Box<Result<tl::enums::contacts::Found, grammers_client::InvocationError>>,
    ),
    MentionResolved(u64, Result<Box<grammers_client::peer::Peer>, String>),
    TaskResult(MessageKey, i32, Option<bool>),
    BotCallback(CallbackKey, Result<BotAnswer, ()>),
    Send(i64, SendOrigin, Result<Option<Message>, String>),
    MessageAction(Event),
    MessageLink(MessageKey, Option<String>),
    Forwarded(
        MessageKey,
        ForwardDestination,
        usize,
        Result<(PeerId, Vec<Message>), String>,
    ),
    DownloadFinished(MessageKey, DownloadResult),
    PhotoLoaded(crate::session::PhotoRequest, Result<Vec<u8>, String>),
    AvatarLoaded(AvatarKey, Result<Vec<u8>, ()>),
    MediaThumbLoaded(i64, Result<Vec<u8>, ()>),
    RecentStickersLoaded(Vec<MediaThumb>),
    MediaFileLoaded(MediaThumb, Result<Vec<u8>, ()>),
    CustomEmojiLoaded(Vec<i64>, Result<Vec<MediaThumb>, ()>),
    SavedGifsLoaded(Vec<MediaThumb>),
    EmojiKeywordsLoaded(String, Result<crate::session::EmojiKeywordsDifference, ()>),
    ContactsLoaded(Result<Vec<ContactRow>, String>),
    ChatCreated(Result<i64, String>),
    LoggedOut(Result<(), String>),
    PollVoted(i64, Option<PollUpdate>),
    ProfileLoaded(Result<SelfProfile, String>),
    ProfileSaved(Result<SelfProfile, String>),
    UsernameChecked {
        username: String,
        available: Result<bool, String>,
    },
    PeerInfoLoaded(
        i64,
        Result<(PeerFullInfo, Option<Box<grammers_client::peer::Peer>>), String>,
    ),
    ReactionSent(i64, i64, Option<Vec<MessageReaction>>),
    UserBlocked(i64, Result<bool, String>),
}

async fn search_messages(
    client: &Telegram,
    session: &MemorySession,
    chat: i64,
    query: String,
    sender: Option<i64>,
    before: i32,
    pinned: bool,
) -> Result<MessageSearchPage> {
    use tl::enums::{Message as Wire, messages::Messages};

    let peer = peer_ref(session, chat).await?;
    let from_id = match sender {
        Some(sender) => Some(peer_ref(session, sender).await?.into()),
        None => None,
    };
    let result = client
        .invoke(&tl::functions::messages::Search {
            peer: peer.into(),
            q: query,
            from_id,
            saved_peer_id: None,
            saved_reaction: None,
            top_msg_id: None,
            filter: if pinned {
                tl::enums::MessagesFilter::InputMessagesFilterPinned
            } else {
                tl::enums::MessagesFilter::InputMessagesFilterEmpty
            },
            min_date: 0,
            max_date: 0,
            offset_id: before,
            add_offset: 0,
            limit: 50,
            max_id: 0,
            min_id: 0,
            hash: 0,
        })
        .await;
    let (messages, total, paginated, users, chats) = match result {
        Ok(Messages::Messages(page)) => {
            let total = page.messages.len();
            (page.messages, total, false, page.users, page.chats)
        }
        Ok(Messages::Slice(page)) => (
            page.messages,
            page.count.max(0) as usize,
            true,
            page.users,
            page.chats,
        ),
        Ok(Messages::ChannelMessages(page)) => (
            page.messages,
            page.count.max(0) as usize,
            true,
            page.users,
            page.chats,
        ),
        Err(error) if error.is("SEARCH_QUERY_EMPTY") => {
            (Vec::new(), 0, false, Vec::new(), Vec::new())
        }
        Err(error) => return Err(error.into()),
        Ok(Messages::NotModified(_)) => {
            anyhow::bail!("Telegram returned no data for a fresh search")
        }
    };
    let peers = cache_peers(client, session, users, chats).await?;
    let mut next_before = None;
    let mut results = Vec::new();
    for raw in messages {
        let id = match &raw {
            Wire::Message(message) => message.id,
            Wire::Service(message) => message.id,
            Wire::Empty(message) => message.id,
        };
        if id <= 0 || (before != 0 && id >= before) {
            continue;
        }
        if paginated {
            next_before = Some(next_before.map_or(id, |previous: i32| previous.min(id)));
        }
        if let Some((_, projected)) = project_message_with_peers(&raw, &peers)
            && projected.chat == chat
            && (!pinned || projected.regular)
        {
            results.push(MessageSearchResult {
                key: projected.key(),
                preview: projected.text,
                sender: projected.sender_name,
                date: projected.date,
            });
        }
    }
    Ok(MessageSearchPage {
        results,
        total,
        next_before,
    })
}

async fn change_message_pin(
    client: &Telegram,
    session: &MemorySession,
    target: MessageKey,
    change: MessagePinChange,
) -> Result<()> {
    let peer = peer_ref(session, target.chat).await?;
    let (silent, pm_oneside, unpin) = match change {
        MessagePinChange::Pin { silent, one_sided } => (silent, one_sided, false),
        MessagePinChange::Unpin => (false, false, true),
    };
    client
        .invoke(&tl::functions::messages::UpdatePinnedMessage {
            silent,
            unpin,
            pm_oneside,
            peer: peer.into(),
            id: i32::try_from(target.id)?,
        })
        .await?;
    Ok(())
}

async fn private_pin_permission(
    client: &Telegram,
    session: &MemorySession,
    chat: i64,
) -> Result<bool> {
    let peer = peer_ref(session, chat).await?;
    let tl::enums::users::UserFull::Full(result) = tokio::time::timeout(
        Duration::from_secs(8),
        client.invoke(&tl::functions::users::GetFullUser { id: peer.into() }),
    )
    .await??;
    let tl::enums::UserFull::Full(full) = result.full_user;
    Ok(full.can_pin_message)
}

async fn unpin_all_messages(client: &Telegram, session: &MemorySession, chat: i64) -> Result<()> {
    let peer = peer_ref(session, chat).await?;
    let request = tl::functions::messages::UnpinAllMessages {
        peer: peer.into(),
        top_msg_id: None,
        saved_peer_id: None,
    };
    loop {
        let tl::enums::messages::AffectedHistory::History(result) = client.invoke(&request).await?;
        if result.offset <= 0 {
            return Ok(());
        }
    }
}

fn physical_list(folder: Option<i32>) -> ChatList {
    if folder == Some(1) {
        ChatList::Archive
    } else {
        ChatList::Main
    }
}

fn project_live_message(message: &grammers_client::message::Message) -> Option<Message> {
    let (_, mut projected) = project_message(&message.raw)?;
    let sender = message.sender();
    projected.sender_name = sender.and_then(peer_name);
    if let tl::enums::Message::Service(service) = &message.raw {
        projected.text = cards::service_text(service, |id| {
            sender
                .filter(|peer| peer.id().bot_api_dialog_id_unchecked() == id)
                .and_then(peer_name)
        });
    }
    projected.sender_photo_id = sender.and_then(peer_photo_id);
    projected.sender_color = sender.and_then(peer_color);
    projected.sender_premium = sender.is_some_and(dialogs::peer_premium);
    projected.sender_emoji_status = sender.and_then(dialogs::peer_emoji_status);
    if let Some(forwarded) = &mut projected.forwarded
        && forwarded.name.is_none()
        && let Some(chat) = message.peer()
        && forwarded.peer == Some(chat.id().bot_api_dialog_id_unchecked())
    {
        forwarded.name = peer_name(chat);
    }
    Some(projected)
}

async fn history(
    client: &Telegram,
    session: &MemorySession,
    chat: i64,
    position: HistoryPosition,
) -> Result<HistoryPage> {
    use tl::enums::{Message as Wire, messages::Messages};

    let peer = peer_ref(session, chat).await?;
    const PAGE_SIZE: i32 = 50;
    let (offset_id, add_offset) = match position {
        HistoryPosition::Before(before) => (i32::try_from(before)?, 0),
        HistoryPosition::Around(target) => (i32::try_from(target)?, -PAGE_SIZE / 2),
        HistoryPosition::Unread(cursor) => {
            (i32::try_from(cursor)?.saturating_add(1), -PAGE_SIZE / 2)
        }
        HistoryPosition::After(after) => (i32::try_from(after)?.saturating_add(1), -PAGE_SIZE),
    };
    let response = client
        .invoke(&tl::functions::messages::GetHistory {
            peer: peer.into(),
            offset_id,
            offset_date: 0,
            add_offset,
            limit: PAGE_SIZE,
            max_id: 0,
            min_id: 0,
            hash: 0,
        })
        .await?;
    let (raw, users, chats) = match response {
        Messages::Messages(page) => (page.messages, page.users, page.chats),
        Messages::Slice(page) => (page.messages, page.users, page.chats),
        Messages::ChannelMessages(page) => (page.messages, page.users, page.chats),
        Messages::NotModified(_) => {
            anyhow::bail!("Telegram returned no history for an uncached request")
        }
    };
    let peers = cache_peers(client, session, users, chats).await?;
    let mut page = HistoryPage {
        messages: Vec::new(),
        next_before: None,
        next_after: None,
    };
    for raw in raw {
        let id = i64::from(match &raw {
            Wire::Message(message) => message.id,
            Wire::Service(message) => message.id,
            Wire::Empty(message) => message.id,
        });
        if id <= 0
            || match position {
                HistoryPosition::Before(before) => before != 0 && id >= before,
                HistoryPosition::After(after) => id <= after,
                HistoryPosition::Around(_) | HistoryPosition::Unread(_) => false,
            }
        {
            continue;
        }
        page.next_before = Some(page.next_before.map_or(id, |previous| previous.min(id)));
        if !matches!(position, HistoryPosition::Before(_)) {
            page.next_after = Some(page.next_after.map_or(id, |previous| previous.max(id)));
        }
        if let Some((_, message)) = project_message_with_peers(&raw, &peers) {
            page.messages.push(message);
        }
    }
    Ok(page)
}

async fn send(
    client: &Telegram,
    session: &MemorySession,
    chat: i64,
    text: String,
    attachment: Option<OutgoingAttachment>,
    reply_to: Option<i64>,
    origin: SendOrigin,
) -> Result<Option<Message>> {
    let peer = peer_ref(session, chat).await?;
    let (plain_text, entities) = if origin == SendOrigin::Bot || bots::valid_command(&text) {
        (text, Vec::new())
    } else {
        parse_outgoing_markdown(&text)
    };
    let mut input = InputMessage::new()
        .text(plain_text)
        .fmt_entities(entities)
        .clear_draft(origin == SendOrigin::Composer)
        .reply_to(reply_to.map(i32::try_from).transpose()?);
    if let Some(attachment) = attachment {
        if attachment.as_photo == Some(true) {
            let jpeg =
                tokio::task::spawn_blocking(move || crate::photo_upload::prepare(&attachment.path))
                    .await
                    .context("Could not prepare the photo")??;
            let size = jpeg.len();
            let file = client
                .upload_stream(&mut std::io::Cursor::new(jpeg), size, "photo.jpg".into())
                .await
                .context("Could not upload the photo")?;
            input = input.photo(file);
        } else {
            let file = client
                .upload_file(&attachment.path)
                .await
                .context("Could not upload the selected file")?;
            input = input.file(file);
        }
    }
    let message = client.send_message(peer, input).await?;
    Ok(project_message(&message.raw).map(|(_, message)| message))
}

/// Telegram Desktop's media viewer shows "Photo N of M" from the chat's photo and
/// video overview, counted from the oldest item. A one-item search that starts at
/// the message (`add_offset: -1`) returns its 1-based position from the newest
/// item in `offset_id_offset`.
async fn photo_index(
    client: &Telegram,
    session: &MemorySession,
    target: MessageKey,
) -> Result<(i32, i32)> {
    let peer = peer_ref(session, target.chat).await?;
    let result = tokio::time::timeout(
        Duration::from_secs(8),
        client.invoke(&tl::functions::messages::Search {
            peer: peer.into(),
            q: String::new(),
            from_id: None,
            saved_peer_id: None,
            saved_reaction: None,
            top_msg_id: None,
            filter: tl::enums::MessagesFilter::InputMessagesFilterPhotoVideo,
            min_date: 0,
            max_date: 0,
            offset_id: i32::try_from(target.id)?,
            add_offset: -1,
            limit: 1,
            max_id: 0,
            min_id: 0,
            hash: 0,
        }),
    )
    .await
    .context("Timed out loading the photo position.")??;
    let (count, offset) = match result {
        tl::enums::messages::Messages::Slice(slice) => (slice.count, slice.offset_id_offset),
        tl::enums::messages::Messages::ChannelMessages(channel) => {
            (channel.count, channel.offset_id_offset)
        }
        tl::enums::messages::Messages::Messages(all) => {
            let count = i32::try_from(all.messages.len())?;
            let newer = all
                .messages
                .iter()
                .take_while(|message| {
                    !matches!(message, tl::enums::Message::Message(m) if i64::from(m.id) == target.id)
                })
                .count();
            (count, Some(i32::try_from(newer)? + 1))
        }
        tl::enums::messages::Messages::NotModified(_) => anyhow::bail!("No photo overview."),
    };
    let offset = offset.context("Telegram did not return the photo position.")?;
    photo_position(count, offset).context("Telegram returned an invalid photo position.")
}

/// Converts a 1-based position from the newest item into "N of M" from the oldest.
fn photo_position(count: i32, offset_from_newest: i32) -> Option<(i32, i32)> {
    (count > 0 && (1..=count).contains(&offset_from_newest))
        .then(|| (count - offset_from_newest + 1, count))
}

async fn check_private_copy(
    client: &Telegram,
    session: &MemorySession,
    target: MessageKey,
) -> Result<()> {
    let peer = peer_ref(session, target.chat).await?;
    let tl::enums::users::UserFull::Full(result) = tokio::time::timeout(
        Duration::from_secs(8),
        client.invoke(&tl::functions::users::GetFullUser { id: peer.into() }),
    )
    .await
    .context("Timed out checking chat permissions.")??;
    let tl::enums::UserFull::Full(full) = result.full_user;
    anyhow::ensure!(
        !full.noforwards_my_enabled && !full.noforwards_peer_enabled,
        "Copying and forwarding are restricted in this chat."
    );
    Ok(())
}

async fn export_message_link(
    client: &Telegram,
    session: &MemorySession,
    target: MessageKey,
) -> Result<String> {
    let peer = peer_ref(session, target.chat).await?;
    let tl::enums::ExportedMessageLink::Link(result) = client
        .invoke(&tl::functions::channels::ExportMessageLink {
            grouped: false,
            thread: false,
            channel: peer.into(),
            id: i32::try_from(target.id)?,
        })
        .await?;
    Ok(result.link)
}

fn spawn_profile_load(jobs: &mut JoinSet<Job>, client: &Telegram, session: &Arc<MemorySession>) {
    let client = client.clone();
    let session = session.clone();
    jobs.spawn(async move {
        let result =
            tokio::time::timeout(Duration::from_secs(8), load_self_profile(&client, &session))
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Timed out loading your profile.")))
                .map_err(|error| error.to_string());
        Job::ProfileLoaded(result)
    });
}

fn spawn_profile_save<Fut>(
    jobs: &mut JoinSet<Job>,
    client: &Telegram,
    session: &Arc<MemorySession>,
    timeout_message: &'static str,
    action: impl FnOnce(Telegram, Arc<MemorySession>) -> Fut + Send + 'static,
) where
    Fut: std::future::Future<Output = Result<SelfProfile>> + Send,
{
    let client = client.clone();
    let session = session.clone();
    jobs.spawn(async move {
        let result = tokio::time::timeout(Duration::from_secs(10), action(client, session))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("{timeout_message}")))
            .map_err(|error| error.to_string());
        Job::ProfileSaved(result)
    });
}

async fn load_self_profile(client: &Telegram, session: &MemorySession) -> Result<SelfProfile> {
    let tl::enums::users::UserFull::Full(full) = client
        .invoke(&tl::functions::users::GetFullUser {
            id: tl::enums::InputUser::UserSelf,
        })
        .await?;
    let tl::enums::UserFull::Full(full_user) = full.full_user;
    let peers = cache_peers(client, session, full.users, full.chats).await?;
    let self_peer = peers
        .get(&PeerId::user_unchecked(full_user.id))
        .or_else(|| {
            peers
                .values()
                .find(|peer| matches!(peer, grammers_client::peer::Peer::User(u) if u.is_self()))
        });
    let Some(grammers_client::peer::Peer::User(user)) = self_peer else {
        anyhow::bail!("Could not resolve the signed-in account.");
    };
    let primary_username = user.username().unwrap_or_default().to_owned();
    let collectible_usernames = user
        .usernames()
        .into_iter()
        .map(str::to_owned)
        .filter(|name| name != &primary_username)
        .collect();
    Ok(SelfProfile {
        premium: self_peer.is_some_and(dialogs::peer_premium),
        id: user.id().bot_api_dialog_id_unchecked(),
        first_name: user.first_name().unwrap_or_default().to_owned(),
        last_name: user.last_name().unwrap_or_default().to_owned(),
        phone: user.phone().unwrap_or_default().to_owned(),
        username: primary_username,
        collectible_usernames,
        bio: full_user.about.unwrap_or_default(),
        photo_id: user.photo().map(|photo| photo.photo_id),
    })
}

async fn save_profile_name(
    client: &Telegram,
    session: &MemorySession,
    first_name: String,
    last_name: String,
) -> Result<SelfProfile> {
    let trimmed_first = first_name.trim().to_owned();
    anyhow::ensure!(!trimmed_first.is_empty(), "First name cannot be empty.");
    client
        .invoke(&tl::functions::account::UpdateProfile {
            first_name: Some(trimmed_first),
            last_name: Some(last_name.trim().to_owned()),
            about: None,
        })
        .await?;
    load_self_profile(client, session).await
}

async fn save_profile_bio(
    client: &Telegram,
    session: &MemorySession,
    bio: String,
) -> Result<SelfProfile> {
    let cleaned: String = bio.replace(['\r', '\n'], " ").trim().to_owned();
    client
        .invoke(&tl::functions::account::UpdateProfile {
            first_name: None,
            last_name: None,
            about: Some(cleaned),
        })
        .await?;
    load_self_profile(client, session).await
}

async fn check_username(client: &Telegram, username: &str) -> Result<bool> {
    let trimmed = username.trim().trim_start_matches('@');
    if trimmed.is_empty() {
        return Ok(true);
    }
    let available = client
        .invoke(&tl::functions::account::CheckUsername {
            username: trimmed.to_owned(),
        })
        .await?;
    Ok(available)
}

async fn save_username(
    client: &Telegram,
    session: &MemorySession,
    username: String,
) -> Result<SelfProfile> {
    let trimmed = username.trim().trim_start_matches('@').to_owned();
    match client
        .invoke(&tl::functions::account::UpdateUsername { username: trimmed })
        .await
    {
        Ok(_) => {}
        Err(error) if error.is("USERNAME_NOT_MODIFIED") => {}
        Err(error) => return Err(error.into()),
    }
    load_self_profile(client, session).await
}

async fn upload_profile_photo(
    client: &Telegram,
    session: &MemorySession,
    path: std::path::PathBuf,
) -> Result<SelfProfile> {
    let jpeg = tokio::task::spawn_blocking(move || crate::photo_upload::prepare_avatar(&path))
        .await
        .context("Could not prepare the profile photo.")??;
    let size = jpeg.len();
    let uploaded = client
        .upload_stream(&mut std::io::Cursor::new(jpeg), size, "avatar.jpg".into())
        .await
        .context("Could not upload the profile photo.")?;
    client
        .invoke(&tl::functions::photos::UploadProfilePhoto {
            fallback: false,
            bot: None,
            file: Some(uploaded.raw),
            video: None,
            video_start_ts: None,
            video_emoji_markup: None,
        })
        .await?;
    load_self_profile(client, session).await
}

async fn delete_profile_photo(client: &Telegram, session: &MemorySession) -> Result<SelfProfile> {
    let tl::enums::users::UserFull::Full(full) = client
        .invoke(&tl::functions::users::GetFullUser {
            id: tl::enums::InputUser::UserSelf,
        })
        .await?;
    let tl::enums::UserFull::Full(full_user) = full.full_user;
    if let Some(tl::enums::Photo::Photo(photo)) = full_user.profile_photo {
        client
            .invoke(&tl::functions::photos::DeletePhotos {
                id: vec![
                    tl::types::InputPhoto {
                        id: photo.id,
                        access_hash: photo.access_hash,
                        file_reference: photo.file_reference,
                    }
                    .into(),
                ],
            })
            .await?;
    }
    load_self_profile(client, session).await
}

async fn load_peer_info(
    client: &Telegram,
    session: &MemorySession,
    chat: i64,
) -> Result<(PeerFullInfo, Option<Box<grammers_client::peer::Peer>>)> {
    use grammers_client::session::types::PeerKind;

    let peer = peer_ref(session, chat).await?;
    match peer.id.kind() {
        PeerKind::User => {
            let tl::enums::users::UserFull::Full(full) = client
                .invoke(&tl::functions::users::GetFullUser { id: peer.into() })
                .await?;
            let tl::enums::UserFull::Full(full_user) = full.full_user;
            let peers = cache_peers(client, session, full.users, full.chats).await?;
            let user = match peers.get(&peer.id) {
                Some(grammers_client::peer::Peer::User(user)) => Some(user),
                _ => None,
            };
            let phone = user
                .and_then(|u| u.phone())
                .filter(|p| !p.is_empty())
                .map(|p| {
                    if p.starts_with('+') {
                        p.to_owned()
                    } else {
                        format!("+{p}")
                    }
                });
            let usernames = user
                .map(|u| {
                    u.usernames()
                        .into_iter()
                        .map(|name| format!("@{name}"))
                        .collect()
                })
                .unwrap_or_default();
            let can_block = user.is_some_and(|u| !u.is_self() && !u.deleted());
            let status = user.map_or(PeerStatus::Unknown, |u| {
                peer_status(&grammers_client::peer::Peer::User(u.clone()))
            });
            Ok((
                PeerFullInfo {
                    group_bots: Vec::new(),
                    bot: full_user.bot_info.map(bots::profile).map(Box::new),
                    about: full_user.about.unwrap_or_default(),
                    phone,
                    usernames,
                    participants_count: None,
                    online_count: None,
                    common_chats_count: Some(full_user.common_chats_count),
                    blocked: full_user.blocked,
                    can_block,
                    invite_link: None,
                    members: Vec::new(),
                    status,
                },
                peers.get(&peer.id).cloned().map(Box::new),
            ))
        }
        PeerKind::Chat => {
            let chat_id = peer.id.bare_id().context("Invalid Telegram group ID.")?;
            let tl::enums::messages::ChatFull::Full(full) = client
                .invoke(&tl::functions::messages::GetFullChat { chat_id })
                .await?;
            let peers = cache_peers(client, session, full.users, full.chats).await?;
            let tl::enums::ChatFull::Full(full_chat) = full.full_chat else {
                anyhow::bail!("Unexpected group payload.");
            };
            let invite_link = full_chat.exported_invite.and_then(|invite| match invite {
                tl::enums::ExportedChatInvite::ChatInviteExported(item) if !item.revoked => {
                    Some(item.link)
                }
                _ => None,
            });
            let mut members = Vec::new();
            let mut participants_count = None;
            if let tl::enums::ChatParticipants::Participants(list) = full_chat.participants {
                participants_count = Some(list.participants.len() as i32);
                for participant in list.participants.into_iter().take(25) {
                    let role = match &participant {
                        tl::enums::ChatParticipant::Creator(_) => Some("owner".into()),
                        tl::enums::ChatParticipant::Admin(_) => Some("admin".into()),
                        tl::enums::ChatParticipant::Participant(_) => None,
                    };
                    let member_peer_id = PeerId::user_unchecked(participant.user_id());
                    if let Some(member_peer) = peers.get(&member_peer_id) {
                        members.push(PeerMember {
                            id: member_peer_id.bot_api_dialog_id_unchecked(),
                            name: peer_name(member_peer).unwrap_or_else(|| "User".into()),
                            role,
                            photo_id: peer_photo_id(member_peer),
                            status: peer_status(member_peer),
                        });
                    }
                }
            }
            Ok((
                PeerFullInfo {
                    bot: None,
                    group_bots: bots::group_commands(
                        full_chat.bot_info.unwrap_or_default(),
                        &peers,
                    ),
                    about: full_chat.about,
                    phone: None,
                    usernames: Vec::new(),
                    participants_count,
                    online_count: None,
                    common_chats_count: None,
                    blocked: false,
                    can_block: false,
                    invite_link,
                    members,
                    status: PeerStatus::Unknown,
                },
                peers.get(&peer.id).cloned().map(Box::new),
            ))
        }
        PeerKind::Channel => {
            let tl::enums::messages::ChatFull::Full(full) = client
                .invoke(&tl::functions::channels::GetFullChannel {
                    channel: peer.into(),
                })
                .await?;
            let peers = cache_peers(client, session, full.users, full.chats).await?;
            let channel_peer = peers.get(&peer.id);
            let usernames = channel_peer
                .map(|p| {
                    p.usernames()
                        .into_iter()
                        .map(|name| format!("@{name}"))
                        .collect()
                })
                .unwrap_or_default();
            let tl::enums::ChatFull::ChannelFull(full_channel) = full.full_chat else {
                anyhow::bail!("Unexpected channel payload.");
            };
            let invite_link = full_channel
                .exported_invite
                .and_then(|invite| match invite {
                    tl::enums::ExportedChatInvite::ChatInviteExported(item) if !item.revoked => {
                        Some(item.link)
                    }
                    _ => None,
                });
            let is_megagroup = matches!(channel_peer, Some(grammers_client::peer::Peer::Group(_)));
            let mut members = Vec::new();
            if full_channel.can_view_participants
                && is_megagroup
                && let Ok(tl::enums::channels::ChannelParticipants::Participants(list)) = client
                    .invoke(&tl::functions::channels::GetParticipants {
                        channel: peer.into(),
                        filter: tl::enums::ChannelParticipantsFilter::ChannelParticipantsRecent,
                        offset: 0,
                        limit: 25,
                        hash: 0,
                    })
                    .await
                && let Ok(member_peers) = cache_peers(client, session, list.users, list.chats).await
            {
                for participant in list.participants {
                    let (user_id, role) = match participant {
                        tl::enums::ChannelParticipant::Creator(c) => {
                            (c.user_id, Some(c.rank.unwrap_or_else(|| "owner".into())))
                        }
                        tl::enums::ChannelParticipant::Admin(a) => {
                            (a.user_id, Some(a.rank.unwrap_or_else(|| "admin".into())))
                        }
                        tl::enums::ChannelParticipant::Participant(p) => (p.user_id, None),
                        tl::enums::ChannelParticipant::ParticipantSelf(p) => (p.user_id, None),
                        _ => continue,
                    };
                    let member_peer_id = PeerId::user_unchecked(user_id);
                    if let Some(member_peer) = member_peers.get(&member_peer_id) {
                        members.push(PeerMember {
                            id: member_peer_id.bot_api_dialog_id_unchecked(),
                            name: peer_name(member_peer).unwrap_or_else(|| "User".into()),
                            role,
                            photo_id: peer_photo_id(member_peer),
                            status: peer_status(member_peer),
                        });
                    }
                }
            }
            Ok((
                PeerFullInfo {
                    bot: None,
                    group_bots: bots::group_commands(full_channel.bot_info, &peers),
                    about: full_channel.about,
                    phone: None,
                    usernames,
                    participants_count: full_channel.participants_count,
                    online_count: full_channel.online_count,
                    common_chats_count: None,
                    blocked: full_channel.blocked,
                    can_block: false,
                    invite_link,
                    members,
                    status: PeerStatus::Unknown,
                },
                peers.get(&peer.id).cloned().map(Box::new),
            ))
        }
    }
}

async fn send_reaction(
    client: &Telegram,
    session: &MemorySession,
    chat: i64,
    message_id: i64,
    reaction: Option<crate::session::ReactionId>,
) -> Result<Option<Vec<MessageReaction>>> {
    use crate::session::ReactionId;
    let peer = peer_ref(session, chat).await?;
    let msg_id = i32::try_from(message_id)?;
    let reaction = reaction.map(|reaction| {
        vec![match reaction {
            ReactionId::Emoji(emoticon) => {
                tl::enums::Reaction::Emoji(tl::types::ReactionEmoji { emoticon })
            }
            ReactionId::CustomEmoji(document_id) => {
                tl::enums::Reaction::CustomEmoji(tl::types::ReactionCustomEmoji { document_id })
            }
            ReactionId::Paid => tl::enums::Reaction::Paid,
        }]
    });
    let updates = client
        .invoke(&tl::functions::messages::SendReaction {
            big: false,
            add_to_recent: true,
            peer: peer.into(),
            msg_id,
            reaction,
        })
        .await?;
    let raw_updates = match updates {
        tl::enums::Updates::Updates(u) => u.updates,
        tl::enums::Updates::Combined(u) => u.updates,
        _ => Vec::new(),
    };
    for update in raw_updates {
        if let tl::enums::Update::MessageReactions(r) = update
            && i64::from(r.msg_id) == message_id
        {
            return Ok(Some(project_reactions(Some(&r.reactions))));
        }
    }
    Ok(None)
}

/// Parses Telegram Desktop inline formatting markers (`**bold**`, `__italic__`, `~~strike~~`,
/// `||spoiler||`, `` `code` ``, ```` ```pre``` ````) into plain text and UTF-16 `MessageEntity` spans.
fn parse_outgoing_markdown(input: &str) -> (String, Vec<tl::enums::MessageEntity>) {
    enum Delim {
        Pre,
        Code,
        Bold,
        Italic,
        Strike,
        Spoiler,
    }
    const PATTERNS: [(&str, Delim); 6] = [
        ("```", Delim::Pre),
        ("**", Delim::Bold),
        ("__", Delim::Italic),
        ("~~", Delim::Strike),
        ("||", Delim::Spoiler),
        ("`", Delim::Code),
    ];

    let mut plain = String::with_capacity(input.len());
    let mut entities = Vec::new();
    let mut utf16_offset = 0i32;
    let mut pos = 0usize;

    while pos < input.len() {
        let rest = &input[pos..];
        let mut matched = false;
        for (marker, kind) in &PATTERNS {
            if let Some(after_open) = rest.strip_prefix(marker)
                && let Some(rel_close) = after_open.find(marker)
                && rel_close > 0
            {
                let inner = &after_open[..rel_close];
                let content = match kind {
                    Delim::Pre => inner.strip_prefix('\n').unwrap_or(inner),
                    _ => inner,
                };
                if !content.is_empty() {
                    let utf16_len = content.encode_utf16().count() as i32;
                    let entity = match kind {
                        Delim::Pre => tl::enums::MessageEntity::Pre(tl::types::MessageEntityPre {
                            offset: utf16_offset,
                            length: utf16_len,
                            language: String::new(),
                        }),
                        Delim::Code => {
                            tl::enums::MessageEntity::Code(tl::types::MessageEntityCode {
                                offset: utf16_offset,
                                length: utf16_len,
                            })
                        }
                        Delim::Bold => {
                            tl::enums::MessageEntity::Bold(tl::types::MessageEntityBold {
                                offset: utf16_offset,
                                length: utf16_len,
                            })
                        }
                        Delim::Italic => {
                            tl::enums::MessageEntity::Italic(tl::types::MessageEntityItalic {
                                offset: utf16_offset,
                                length: utf16_len,
                            })
                        }
                        Delim::Strike => {
                            tl::enums::MessageEntity::Strike(tl::types::MessageEntityStrike {
                                offset: utf16_offset,
                                length: utf16_len,
                            })
                        }
                        Delim::Spoiler => {
                            tl::enums::MessageEntity::Spoiler(tl::types::MessageEntitySpoiler {
                                offset: utf16_offset,
                                length: utf16_len,
                            })
                        }
                    };
                    plain.push_str(content);
                    utf16_offset += utf16_len;
                    entities.push(entity);
                    pos += marker.len() + rel_close + marker.len();
                    matched = true;
                    break;
                }
            }
        }
        if !matched && let Some(ch) = rest.chars().next() {
            plain.push(ch);
            utf16_offset += ch.len_utf16() as i32;
            pos += ch.len_utf8();
        }
    }

    (plain, entities)
}

fn project_typing_action(action: &tl::enums::SendMessageAction) -> Option<&'static str> {
    use tl::enums::SendMessageAction as Action;
    match action {
        Action::SendMessageCancelAction | Action::SendMessageStopDraftAction(_) => None,
        Action::SendMessageTypingAction => Some("typing…"),
        Action::SendMessageRecordAudioAction => Some("recording voice message…"),
        Action::SendMessageRecordVideoAction | Action::SendMessageRecordRoundAction => {
            Some("recording video…")
        }
        Action::SendMessageUploadPhotoAction(_) => Some("sending photo…"),
        Action::SendMessageUploadVideoAction(_) | Action::SendMessageUploadRoundAction(_) => {
            Some("sending video…")
        }
        Action::SendMessageUploadDocumentAction(_) => Some("sending file…"),
        Action::SendMessageUploadAudioAction(_) => Some("sending audio…"),
        Action::SendMessageChooseStickerAction => Some("choosing a sticker…"),
        Action::SendMessageGamePlayAction => Some("playing a game…"),
        _ => None,
    }
}

async fn load_recent_stickers(client: &Telegram) -> Result<Vec<MediaThumb>> {
    let mut items = Vec::new();
    if let Ok(tl::enums::messages::RecentStickers::Stickers(recent)) = tokio::time::timeout(
        Duration::from_secs(10),
        client.invoke(&tl::functions::messages::GetRecentStickers {
            attached: false,
            hash: 0,
        }),
    )
    .await?
    {
        for doc in recent.stickers.iter().take(40) {
            if let Some(thumb) = project_document_thumb(doc) {
                items.push(thumb);
            }
        }
    }
    if items.len() < 12
        && let Ok(tl::enums::messages::AllStickers::Stickers(all)) = tokio::time::timeout(
            Duration::from_secs(10),
            client.invoke(&tl::functions::messages::GetAllStickers { hash: 0 }),
        )
        .await?
    {
        for set in all.sets.into_iter().take(3) {
            let tl::enums::StickerSet::Set(set) = set;
            if let Ok(tl::enums::messages::StickerSet::Set(full)) = tokio::time::timeout(
                Duration::from_secs(10),
                client.invoke(&tl::functions::messages::GetStickerSet {
                    stickerset: tl::enums::InputStickerSet::Id(tl::types::InputStickerSetId {
                        id: set.id,
                        access_hash: set.access_hash,
                    }),
                    hash: 0,
                }),
            )
            .await?
            {
                for doc in full.documents.iter().take(20) {
                    if let Some(thumb) = project_document_thumb(doc)
                        && !items.iter().any(|e| e.doc_id == thumb.doc_id)
                    {
                        items.push(thumb);
                    }
                }
            }
            if items.len() >= 48 {
                break;
            }
        }
    }
    Ok(items)
}

async fn load_emoji_keywords(
    client: &Telegram,
    lang: &str,
    from_version: i32,
) -> Result<crate::session::EmojiKeywordsDifference> {
    let lang_code = lang.to_owned();
    let response = if from_version == 0 {
        tokio::time::timeout(
            Duration::from_secs(20),
            client.invoke(&tl::functions::messages::GetEmojiKeywords { lang_code }),
        )
        .await??
    } else {
        tokio::time::timeout(
            Duration::from_secs(20),
            client.invoke(&tl::functions::messages::GetEmojiKeywordsDifference {
                lang_code,
                from_version,
            }),
        )
        .await??
    };
    let tl::enums::EmojiKeywordsDifference::Difference(difference) = response;
    let keywords = difference
        .keywords
        .into_iter()
        .map(|keyword| match keyword {
            tl::enums::EmojiKeyword::Keyword(keyword) => crate::session::EmojiKeywordChange {
                keyword: keyword.keyword,
                emoticons: keyword.emoticons,
                deleted: false,
            },
            tl::enums::EmojiKeyword::Deleted(keyword) => crate::session::EmojiKeywordChange {
                keyword: keyword.keyword,
                emoticons: keyword.emoticons,
                deleted: true,
            },
        })
        .collect();
    Ok(crate::session::EmojiKeywordsDifference {
        from_version: if from_version == 0 {
            0
        } else {
            difference.from_version
        },
        version: difference.version,
        keywords,
    })
}

/// `Data::CustomEmojiManager::request`: resolves custom emoji documents by ID.
async fn load_custom_emoji(client: &Telegram, ids: &[i64]) -> Result<Vec<MediaThumb>> {
    let documents = tokio::time::timeout(
        Duration::from_secs(15),
        client.invoke(&tl::functions::messages::GetCustomEmojiDocuments {
            document_id: ids.to_vec(),
        }),
    )
    .await??;
    Ok(documents
        .iter()
        .filter_map(project_document_thumb)
        .collect())
}

async fn load_saved_gifs(client: &Telegram) -> Result<Vec<MediaThumb>> {
    let tl::enums::messages::SavedGifs::Gifs(saved) = tokio::time::timeout(
        Duration::from_secs(10),
        client.invoke(&tl::functions::messages::GetSavedGifs { hash: 0 }),
    )
    .await??
    else {
        return Ok(Vec::new());
    };
    Ok(saved
        .gifs
        .iter()
        .take(40)
        .filter_map(project_document_thumb)
        .collect())
}

async fn send_document_media(
    client: &Telegram,
    session: &MemorySession,
    chat: i64,
    doc: MediaThumb,
    reply_to: Option<i64>,
) -> Result<Option<Message>> {
    let peer = peer_ref(session, chat).await?;
    let mut random_bytes = [0u8; 8];
    getrandom::fill(&mut random_bytes).context("Could not generate a message ID.")?;
    let random_id = i64::from_le_bytes(random_bytes);
    let reply_to = reply_to
        .map(i32::try_from)
        .transpose()?
        .map(|reply_to_msg_id| {
            tl::enums::InputReplyTo::Message(tl::types::InputReplyToMessage {
                reply_to_msg_id,
                top_msg_id: None,
                reply_to_peer_id: None,
                quote_text: None,
                quote_entities: None,
                quote_offset: None,
                monoforum_peer_id: None,
                todo_item_id: None,
                poll_option: None,
                quote_rich: None,
            })
        });
    let media = tl::enums::InputMedia::Document(tl::types::InputMediaDocument {
        spoiler: false,
        id: tl::enums::InputDocument::Document(tl::types::InputDocument {
            id: doc.doc_id,
            access_hash: doc.access_hash,
            file_reference: doc.file_reference,
        }),
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: None,
        query: None,
    });
    tokio::time::timeout(
        Duration::from_secs(15),
        client.invoke(&tl::functions::messages::SendMedia {
            silent: false,
            background: false,
            clear_draft: false,
            noforwards: false,
            update_stickersets_order: true,
            invert_media: false,
            allow_paid_floodskip: false,
            peer: peer.into(),
            reply_to,
            media,
            message: String::new(),
            random_id,
            reply_markup: None,
            entities: None,
            schedule_date: None,
            schedule_repeat_period: None,
            send_as: None,
            quick_reply_shortcut: None,
            effect: None,
            allow_paid_stars: None,
            suggested_post: None,
        }),
    )
    .await
    .context("Timed out sending sticker or GIF.")??;
    Ok(None)
}

async fn vote_poll(
    client: &Telegram,
    session: &MemorySession,
    chat: i64,
    message_id: i64,
    poll_id: i64,
    options: Vec<Vec<u8>>,
) -> Result<Option<PollUpdate>> {
    let retract = options.is_empty();
    let peer = peer_ref(session, chat).await?;
    let msg_id = i32::try_from(message_id)?;
    let updates = client
        .invoke(&tl::functions::messages::SendVote {
            peer: peer.into(),
            msg_id,
            options,
        })
        .await?;
    let raw_updates = match updates {
        tl::enums::Updates::Updates(u) => u.updates,
        tl::enums::Updates::Combined(u) => u.updates,
        _ => Vec::new(),
    };
    for update in raw_updates {
        if let tl::enums::Update::MessagePoll(p) = update
            && p.poll_id == poll_id
        {
            let mut projected = project_poll_update(&p);
            projected.retracted = retract;
            return Ok(Some(projected));
        }
    }
    Ok(None)
}

async fn load_contacts(client: &Telegram, session: &MemorySession) -> Result<Vec<ContactRow>> {
    let tl::enums::contacts::Contacts::Contacts(data) = client
        .invoke(&tl::functions::contacts::GetContacts { hash: 0 })
        .await?
    else {
        return Ok(Vec::new());
    };
    let peers = cache_peers(client, session, data.users, Vec::new()).await?;
    let mut rows = Vec::new();
    for contact in data.contacts {
        let tl::enums::Contact::Contact(contact) = contact;
        let peer_id = PeerId::user_unchecked(contact.user_id);
        let Some(peer) = peers.get(&peer_id) else {
            continue;
        };
        let name = peer_name(peer).unwrap_or_else(|| "User".into());
        let username = peer.usernames().into_iter().next().map(|u| format!("@{u}"));
        rows.push(ContactRow {
            id: peer_id.bot_api_dialog_id_unchecked(),
            name,
            username,
            photo_id: peer_photo_id(peer),
            status: peer_status(peer),
        });
    }
    Ok(rows)
}

async fn create_group(
    client: &Telegram,
    session: &MemorySession,
    title: String,
    members: Vec<i64>,
) -> Result<i64> {
    let mut users = Vec::with_capacity(members.len());
    for member_id in members {
        if let Ok(peer) = peer_ref(session, member_id).await {
            users.push(peer.into());
        }
    }
    let tl::enums::messages::InvitedUsers::Users(invited) = client
        .invoke(&tl::functions::messages::CreateChat {
            users,
            title,
            ttl_period: None,
        })
        .await?;
    extract_created_chat_id(client, session, invited.updates).await
}

async fn create_channel(
    client: &Telegram,
    session: &MemorySession,
    title: String,
    about: String,
) -> Result<i64> {
    let updates = client
        .invoke(&tl::functions::channels::CreateChannel {
            broadcast: true,
            megagroup: false,
            for_import: false,
            forum: false,
            title,
            about,
            geo_point: None,
            address: None,
            ttl_period: None,
        })
        .await?;
    extract_created_chat_id(client, session, updates).await
}

async fn extract_created_chat_id(
    client: &Telegram,
    session: &MemorySession,
    updates: tl::enums::Updates,
) -> Result<i64> {
    let (users, chats) = match updates {
        tl::enums::Updates::Updates(u) => (u.users, u.chats),
        tl::enums::Updates::Combined(u) => (u.users, u.chats),
        _ => anyhow::bail!("Telegram did not return the created chat."),
    };
    let created_peer_id = chats.iter().find_map(|chat| match chat {
        tl::enums::Chat::Chat(c) => Some(PeerId::chat_unchecked(c.id)),
        tl::enums::Chat::Channel(c) => Some(PeerId::channel_unchecked(c.id)),
        _ => None,
    });
    let _ = cache_peers(client, session, users, chats).await?;
    let peer_id = created_peer_id.context("Could not resolve the new chat ID.")?;
    Ok(peer_id.bot_api_dialog_id_unchecked())
}

async fn set_user_blocked(
    client: &Telegram,
    session: &MemorySession,
    user: i64,
    blocked: bool,
) -> Result<bool> {
    let peer = peer_ref(session, user).await?;
    if blocked {
        client
            .invoke(&tl::functions::contacts::Block {
                my_stories_from: false,
                id: peer.into(),
            })
            .await?;
    } else {
        client
            .invoke(&tl::functions::contacts::Unblock {
                my_stories_from: false,
                id: peer.into(),
            })
            .await?;
    }
    Ok(blocked)
}

async fn message_action(
    client: &Telegram,
    session: &MemorySession,
    target: MessageKey,
    action: MessageAction,
) -> Job {
    let edit = matches!(&action, MessageAction::Edit(_));
    let result = async {
        let peer = peer_ref(session, target.chat).await?;
        let id = i32::try_from(target.id)?;
        match action {
            MessageAction::Edit(text) => {
                let (plain_text, entities) = parse_outgoing_markdown(&text);
                match client
                    .edit_message(
                        peer,
                        id,
                        InputMessage::new().text(plain_text).fmt_entities(entities),
                    )
                    .await
                {
                    Err(error) if !error.is("MESSAGE_NOT_MODIFIED") => return Err(error.into()),
                    _ => {}
                }
            }
            MessageAction::Delete(DeleteScope::Everyone)
                if peer.id.kind() == grammers_client::session::types::PeerKind::Channel =>
            {
                client.delete_messages(peer, &[id]).await?;
            }
            MessageAction::Delete(scope) => {
                anyhow::ensure!(
                    peer.id.kind() != grammers_client::session::types::PeerKind::Channel,
                    "Channels only support deletion for everyone."
                );
                client
                    .invoke(&tl::functions::messages::DeleteMessages {
                        revoke: scope == DeleteScope::Everyone,
                        id: vec![id],
                    })
                    .await?;
            }
        }
        Ok::<(), anyhow::Error>(())
    }
    .await
    .map_err(|error| error.to_string());
    Job::MessageAction(if edit {
        Event::EditCompleted(target, result)
    } else {
        Event::DeleteCompleted(target, result)
    })
}

#[cfg(test)]
mod tests {
    use grammers_client::tl;

    use super::{parse_outgoing_markdown, photo_position};

    #[test]
    fn photo_overview_position_counts_from_the_oldest_item() {
        assert_eq!(photo_position(22_268, 1), Some((22_268, 22_268)));
        assert_eq!(photo_position(10, 10), Some((1, 10)));
        assert_eq!(photo_position(10, 0), None);
        assert_eq!(photo_position(0, 1), None);
    }

    #[test]
    fn parses_markdown_entities_with_utf16_offsets_around_emojis() {
        let (plain, entities) =
            parse_outgoing_markdown("🔥 **bold** __ital__ `code` ~~del~~ ||secret||");
        assert_eq!(plain, "🔥 bold ital code del secret");
        assert_eq!(entities.len(), 5);
        assert!(matches!(
            entities[0],
            tl::enums::MessageEntity::Bold(tl::types::MessageEntityBold {
                offset: 3,
                length: 4
            })
        ));
        assert!(matches!(
            entities[1],
            tl::enums::MessageEntity::Italic(tl::types::MessageEntityItalic {
                offset: 8,
                length: 4
            })
        ));
        assert!(matches!(
            entities[2],
            tl::enums::MessageEntity::Code(tl::types::MessageEntityCode {
                offset: 13,
                length: 4
            })
        ));
        assert!(matches!(
            entities[3],
            tl::enums::MessageEntity::Strike(tl::types::MessageEntityStrike {
                offset: 18,
                length: 3
            })
        ));
        assert!(matches!(
            entities[4],
            tl::enums::MessageEntity::Spoiler(tl::types::MessageEntitySpoiler {
                offset: 22,
                length: 6
            })
        ));
    }
}
