use anyhow::{Result, ensure};
use grammers_client::{Client, session::types::PeerRef, tl};

pub(super) use crate::session::NotificationCategory as Scope;
use crate::session::{DialogAction, MuteDuration, NotificationDefaults, NotificationEdit};

use super::dialogs::stamp;

pub(super) type Settings = tl::types::PeerNotifySettings;

impl Scope {
    pub fn input(self) -> tl::enums::InputNotifyPeer {
        use tl::enums::InputNotifyPeer as Input;
        match self {
            Self::Users => Input::InputNotifyUsers,
            Self::Groups => Input::InputNotifyChats,
            Self::Broadcasts => Input::InputNotifyBroadcasts,
        }
    }

    pub fn from_update(peer: tl::enums::NotifyPeer) -> Option<Self> {
        use tl::enums::NotifyPeer;
        match peer {
            NotifyPeer::NotifyUsers => Some(Self::Users),
            NotifyPeer::NotifyChats => Some(Self::Groups),
            NotifyPeer::NotifyBroadcasts => Some(Self::Broadcasts),
            _ => None,
        }
    }
}

pub(super) fn peer_input(peer: PeerRef) -> tl::enums::InputNotifyPeer {
    tl::types::InputNotifyPeer { peer: peer.into() }.into()
}

pub(super) async fn get(client: &Client, peer: tl::enums::InputNotifyPeer) -> Result<Settings> {
    let tl::enums::PeerNotifySettings::Settings(settings) = client
        .invoke(&tl::functions::account::GetNotifySettings { peer })
        .await?;
    Ok(settings)
}

pub(super) async fn apply(
    client: &Client,
    peer: PeerRef,
    action: DialogAction,
) -> Result<Settings> {
    let peer = peer_input(peer);
    let change = match action {
        DialogAction::ResetNotifications => None,
        DialogAction::Mute(duration) | DialogAction::NotificationException(duration) => {
            Some(NotificationEdit::Mute(duration))
        }
        DialogAction::NotificationSound(enabled) => Some(NotificationEdit::Sound(enabled)),
        _ => unreachable!("expected a notification action"),
    };
    update(client, peer, change).await
}

pub(super) async fn update(
    client: &Client,
    peer: tl::enums::InputNotifyPeer,
    change: Option<NotificationEdit>,
) -> Result<Settings> {
    let Some(change) = change else {
        // An empty peer override restores inheritance for every field.
        put(
            client,
            peer,
            tl::types::InputPeerNotifySettings {
                show_previews: None,
                silent: None,
                mute_until: None,
                sound: None,
                stories_muted: None,
                stories_hide_sender: None,
                stories_sound: None,
            },
        )
        .await?;
        return Ok(Settings {
            show_previews: None,
            silent: None,
            mute_until: None,
            ios_sound: None,
            android_sound: None,
            other_sound: None,
            stories_muted: None,
            stories_hide_sender: None,
            stories_ios_sound: None,
            stories_android_sound: None,
            stories_other_sound: None,
        });
    };
    let mut current = get(client, peer.clone()).await?;
    let settings = edit(&current, change, stamp());
    current.mute_until = settings.mute_until;
    current.other_sound = settings.sound.clone();
    put(client, peer, settings).await?;
    Ok(current)
}

async fn put(
    client: &Client,
    peer: tl::enums::InputNotifyPeer,
    settings: tl::types::InputPeerNotifySettings,
) -> Result<()> {
    ensure!(
        client
            .invoke(&tl::functions::account::UpdateNotifySettings {
                peer,
                settings: settings.into(),
            })
            .await?,
        "Telegram rejected the notification change."
    );
    Ok(())
}

fn edit(
    current: &Settings,
    action: NotificationEdit,
    now: i64,
) -> tl::types::InputPeerNotifySettings {
    use tl::enums::NotificationSound;
    let mut settings = tl::types::InputPeerNotifySettings {
        show_previews: current.show_previews,
        silent: current.silent,
        mute_until: current.mute_until,
        sound: current.other_sound.clone(),
        stories_muted: current.stories_muted,
        stories_hide_sender: current.stories_hide_sender,
        stories_sound: current.stories_other_sound.clone(),
    };
    match action {
        NotificationEdit::Mute(duration) => {
            settings.mute_until = Some(match duration {
                MuteDuration::Unmute => 0,
                MuteDuration::For(seconds) => {
                    (now + i64::from(seconds)).min(i64::from(i32::MAX)) as i32
                }
                MuteDuration::Forever => i32::MAX,
            });
        }
        NotificationEdit::Sound(enabled) => {
            settings.sound = Some(if enabled {
                NotificationSound::Default
            } else {
                NotificationSound::None
            });
        }
    }
    settings
}

pub(super) fn project_defaults(settings: &Settings) -> NotificationDefaults {
    NotificationDefaults {
        muted_until: Some(settings.mute_until.unwrap_or(i32::MAX)).filter(|&until| until > 0),
        sound: !matches!(
            settings.other_sound,
            Some(tl::enums::NotificationSound::None)
        ),
    }
}

pub(super) fn effective(
    peer: Option<&Settings>,
    defaults: Option<&Settings>,
    now: i64,
) -> (Option<i32>, bool) {
    let mute_until = peer
        .and_then(|settings| settings.mute_until)
        .or_else(|| defaults.map(|settings| settings.mute_until.unwrap_or(i32::MAX)))
        .filter(|&until| i64::from(until) > now);
    let sound = peer
        .and_then(|settings| settings.other_sound.as_ref())
        .or_else(|| defaults.and_then(|settings| settings.other_sound.as_ref()));
    (
        mute_until,
        !matches!(sound, Some(tl::enums::NotificationSound::None)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(mute_until: Option<i32>) -> Settings {
        Settings {
            mute_until,
            show_previews: Some(false),
            silent: Some(true),
            ios_sound: None,
            android_sound: None,
            other_sound: Some(tl::enums::NotificationSound::None),
            stories_muted: None,
            stories_hide_sender: Some(true),
            stories_ios_sound: None,
            stories_android_sound: None,
            stories_other_sound: Some(tl::enums::NotificationSound::Default),
        }
    }

    #[test]
    fn expired_and_explicitly_unmuted_peers_override_inherited_mute() {
        let defaults = settings(Some(200));
        assert_eq!(effective(None, Some(&defaults), 100), (Some(200), false));
        for value in [0, 100] {
            assert_eq!(
                effective(Some(&settings(Some(value))), Some(&defaults), 100),
                (None, false)
            );
        }
        assert_eq!(
            effective(None, Some(&settings(None)), 100),
            (Some(i32::MAX), false)
        );
    }

    #[test]
    fn category_switch_and_dialog_badges_agree_about_missing_or_expired_mutes() {
        for (mute, active) in [
            (None, true),
            (Some(0), false),
            (Some(100), false),
            (Some(101), true),
        ] {
            let settings = settings(mute);
            let projected = project_defaults(&settings);
            let projected_active = projected.muted_until.is_some_and(|until| until > 100);
            assert_eq!(projected_active, active);
            assert_eq!(effective(None, Some(&settings), 100).0.is_some(), active);
            assert!(!projected.sound);
        }
    }

    #[test]
    fn notification_edits_preserve_unrelated_desktop_preferences() {
        let muted = edit(
            &settings(None),
            NotificationEdit::Mute(MuteDuration::For(60)),
            100,
        );
        assert_eq!(muted.mute_until, Some(160));
        assert!(matches!(
            muted.sound,
            Some(tl::enums::NotificationSound::None)
        ));
        assert_eq!(muted.show_previews, Some(false));
        assert_eq!(muted.silent, Some(true));
        assert_eq!(muted.stories_hide_sender, Some(true));
        assert!(matches!(
            muted.stories_sound,
            Some(tl::enums::NotificationSound::Default)
        ));
        let sound = edit(&settings(Some(200)), NotificationEdit::Sound(true), 100);
        assert_eq!(sound.mute_until, Some(200));
        assert!(matches!(
            sound.sound,
            Some(tl::enums::NotificationSound::Default)
        ));
    }

    #[test]
    fn forever_and_unmute_have_distinct_explicit_wire_values() {
        for (duration, expected) in [(MuteDuration::Forever, i32::MAX), (MuteDuration::Unmute, 0)] {
            let settings = edit(&settings(None), NotificationEdit::Mute(duration), 100);
            assert_eq!(settings.mute_until, Some(expected));
        }
    }
}
