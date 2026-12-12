use anyhow::{Context, Result, ensure};
use grammers_client::{Client, tl};

use crate::devices::{DeviceChange, DeviceId, DeviceSession, DeviceSessions, SESSION_TIMEOUTS};

pub(super) async fn load(client: &Client) -> Result<DeviceSessions> {
    let tl::enums::account::Authorizations::Authorizations(result) = client
        .invoke(&tl::functions::account::GetAuthorizations {})
        .await?;
    let sessions = result
        .authorizations
        .into_iter()
        .map(|authorization| {
            let tl::enums::Authorization::Authorization(session) = authorization;
            let id = if session.current {
                DeviceId::Current
            } else {
                DeviceId::Other(session.hash)
            };
            let active_at = if session.date_active > 0 {
                session.date_active
            } else {
                session.date_created
            };
            let describe = |first: &str, second: &str| {
                [first, second]
                    .into_iter()
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            DeviceSession {
                id,
                active_at,
                model: session.device_model,
                application: describe(&session.app_name, &session.app_version),
                system: describe(&session.platform, &session.system_version),
                location: session.country,
                ip: session.ip,
                incomplete: session.password_pending,
            }
        })
        .collect();
    Ok(DeviceSessions::new(sessions, result.authorization_ttl_days))
}

pub(super) async fn change(client: &Client, change: DeviceChange) -> Result<()> {
    let result = match change {
        DeviceChange::Terminate(hash) => {
            ensure!(hash != 0, "Select another device.");
            client
                .invoke(&tl::functions::account::ResetAuthorization { hash })
                .await
        }
        DeviceChange::TerminateOthers => {
            client
                .invoke(&tl::functions::auth::ResetAuthorizations {})
                .await
        }
        DeviceChange::SetTimeout(days) => {
            ensure!(
                SESSION_TIMEOUTS.contains(&days),
                "Choose a supported timeout."
            );
            client
                .invoke(&tl::functions::account::SetAuthorizationTtl {
                    authorization_ttl_days: days,
                })
                .await
        }
    };
    if result
        .as_ref()
        .is_err_and(|error| error.is("FRESH_RESET_AUTHORISATION_FORBIDDEN"))
    {
        anyhow::bail!(
            "Telegram requires an older session to terminate other sessions after a recent sign-in."
        );
    }
    ensure!(
        result.context("Telegram could not apply the change.")?,
        "Telegram did not confirm the change."
    );
    Ok(())
}
