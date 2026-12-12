use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use async_channel::{Receiver, Sender};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use grammers_client::{
    Client, InvocationError, SignInError,
    client::PasswordToken,
    sender::SenderPoolFatHandle,
    session::{Session, updates::UpdatesLike},
    tl,
};
use tokio::time::Instant;

use super::profile::{Config, Profile};
use crate::session::{AuthAction, Authorization, Event, Request};

struct Challenge {
    phone: String,
    hash: String,
    delivery: Authorization,
}

struct Login<'a> {
    client: &'a Client,
    handle: &'a SenderPoolFatHandle,
    profile: &'a Profile,
    config: &'a Config,
    stage: Authorization,
    challenge: Option<Challenge>,
    qr_expires: Option<Instant>,
}

type WireUpdates = tokio::sync::mpsc::Receiver<UpdatesLike>;

pub(super) async fn authorize(
    client: &Client,
    handle: &SenderPoolFatHandle,
    profile: &Profile,
    config: &Config,
    requests: &Receiver<Request>,
    events: &Sender<Event>,
    updates: &mut WireUpdates,
) -> Result<bool> {
    let mut login = Login {
        client,
        handle,
        profile,
        config,
        stage: Authorization::Phone,
        challenge: None,
        qr_expires: None,
    };
    events.send(Event::Auth(Authorization::Phone, None)).await?;
    loop {
        let result = tokio::select! {
            request = requests.recv() => match request {
                Ok(Request::Auth(action)) => login.act(action).await,
                Ok(_) => continue,
                Err(_) => return Ok(false),
            },
            update = updates.recv() => {
                let Some(update) = update else { bail!("The MTProto update stream closed."); };
                if login.stage != Authorization::Qr || !login_token_updated(update) { continue; }
                login.export_qr().await
            },
            () = async {
                match login.qr_expires {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending().await,
                }
            } => login.export_qr().await,
        };
        match result {
            Ok(event) => {
                if login.stage == Authorization::Ready {
                    return Ok(true);
                }
                events.send(event).await?;
            }
            Err(error) => {
                // Retry a failed QR export only when the user explicitly starts QR again.
                if login.stage == Authorization::Qr {
                    login.qr_expires = None;
                }
                events.send(Event::AuthError(error.to_string())).await?;
            }
        }
    }
}

fn login_token_updated(update: UpdatesLike) -> bool {
    use tl::enums::{Update, Updates};
    match update {
        UpdatesLike::Updates(Updates::UpdateShort(update)) => {
            matches!(update.update, Update::LoginToken)
        }
        UpdatesLike::Updates(Updates::Updates(updates)) => {
            updates.updates.contains(&Update::LoginToken)
        }
        UpdatesLike::Updates(Updates::Combined(updates)) => {
            updates.updates.contains(&Update::LoginToken)
        }
        _ => false,
    }
}

impl Login<'_> {
    fn transition(&mut self, stage: Authorization) -> Event {
        self.stage = stage;
        self.qr_expires = None;
        Event::Auth(stage, None)
    }

    async fn act(&mut self, action: AuthAction) -> Result<Event> {
        match (self.stage, action) {
            (Authorization::Phone, AuthAction::Phone(phone)) => self.send_code(phone).await,
            (Authorization::Phone, AuthAction::Qr) => self.export_qr().await,
            (_, AuthAction::Back) => {
                if let Some(challenge) = self.challenge.take() {
                    let _ = self
                        .client
                        .invoke(&tl::functions::auth::CancelCode {
                            phone_number: challenge.phone,
                            phone_code_hash: challenge.hash,
                        })
                        .await;
                }
                Ok(self.transition(Authorization::Phone))
            }
            (
                Authorization::Code | Authorization::EmailCode,
                AuthAction::Code(code) | AuthAction::EmailCode(code),
            ) => self.submit_code(code).await,
            (Authorization::Email, AuthAction::Email(email)) => {
                let purpose = self.email_purpose()?;
                self.client
                    .invoke(&tl::functions::account::SendVerifyEmailCode { purpose, email })
                    .await?;
                Ok(self.transition(Authorization::EmailCode))
            }
            (Authorization::Password, AuthAction::Password(password)) => {
                self.check_password(password).await
            }
            _ => bail!("This action is unavailable in the current sign-in step."),
        }
    }

    async fn send_code(&mut self, phone: String) -> Result<Event> {
        let request = tl::functions::auth::SendCode {
            phone_number: phone.clone(),
            api_id: self.config.api_id,
            api_hash: self.config.api_hash.clone(),
            settings: tl::types::CodeSettings {
                allow_flashcall: false,
                current_number: false,
                allow_app_hash: false,
                allow_missed_call: false,
                allow_firebase: false,
                unknown_number: false,
                logout_tokens: None,
                token: None,
                app_sandbox: None,
            }
            .into(),
        };
        let response = match self.client.invoke(&request).await {
            Err(InvocationError::Rpc(error)) if error.code == 303 => {
                let dc = error
                    .value
                    .and_then(|value| i32::try_from(value).ok())
                    .context("Missing login data center")?;
                self.migrate(dc).await?;
                self.client.invoke(&request).await
            }
            response => response,
        };
        match response {
            Ok(sent) => Ok(self.accept_code_challenge(phone, sent)),
            Err(error) if error.is("SESSION_PASSWORD_NEEDED") => {
                Ok(self.transition(Authorization::Password))
            }
            Err(error) => Err(error.into()),
        }
    }

    fn accept_code_challenge(&mut self, phone: String, sent: tl::enums::auth::SentCode) -> Event {
        use tl::enums::auth::{SentCode, SentCodeType};
        match sent {
            SentCode::Code(sent) => {
                let delivery = match sent.r#type {
                    SentCodeType::SetUpEmailRequired(_) => Authorization::Email,
                    SentCodeType::EmailCode(_) => Authorization::EmailCode,
                    SentCodeType::FirebaseSms(_) => Authorization::Unsupported,
                    _ => Authorization::Code,
                };
                self.challenge = Some(Challenge {
                    phone,
                    hash: sent.phone_code_hash,
                    delivery,
                });
                self.transition(delivery)
            }
            SentCode::Success(success) => self.accept_authorization(success.authorization),
            SentCode::PaymentRequired(_) => self.transition(Authorization::Unsupported),
        }
    }

    fn accept_authorization(&mut self, auth: tl::enums::auth::Authorization) -> Event {
        self.challenge = None;
        match auth {
            tl::enums::auth::Authorization::Authorization(_) => {
                self.transition(Authorization::Ready)
            }
            tl::enums::auth::Authorization::SignUpRequired(_) => {
                self.transition(Authorization::Unsupported)
            }
        }
    }

    fn email_purpose(&self) -> Result<tl::enums::EmailVerifyPurpose> {
        let challenge = self
            .challenge
            .as_ref()
            .context("Start again with your phone number.")?;
        Ok(tl::types::EmailVerifyPurposeLoginSetup {
            phone_number: challenge.phone.clone(),
            phone_code_hash: challenge.hash.clone(),
        }
        .into())
    }

    async fn submit_code(&mut self, code: String) -> Result<Event> {
        let challenge = self
            .challenge
            .as_ref()
            .context("Start again with your phone number.")?;
        let email = tl::types::EmailVerificationCode { code: code.clone() };
        if challenge.delivery == Authorization::Email {
            let response = self
                .client
                .invoke(&tl::functions::account::VerifyEmail {
                    purpose: self.email_purpose()?,
                    verification: email.into(),
                })
                .await?;
            let tl::enums::account::EmailVerified::Login(verified) = response else {
                bail!("Telegram did not return a login challenge.");
            };
            return Ok(self.accept_code_challenge(challenge.phone.clone(), verified.sent_code));
        }
        let via_email = challenge.delivery == Authorization::EmailCode;
        match self
            .client
            .invoke(&tl::functions::auth::SignIn {
                phone_number: challenge.phone.clone(),
                phone_code_hash: challenge.hash.clone(),
                phone_code: (!via_email).then_some(code),
                email_verification: via_email.then(|| email.into()),
            })
            .await
        {
            Ok(auth) => Ok(self.accept_authorization(auth)),
            Err(error) if error.is("SESSION_PASSWORD_NEEDED") => {
                Ok(self.transition(Authorization::Password))
            }
            Err(error) if error.is("PHONE_CODE_EXPIRED") => {
                self.challenge = None;
                Ok(self.transition(Authorization::Phone))
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn check_password(&mut self, password: String) -> Result<Event> {
        let parameters: tl::types::account::Password = self
            .client
            .invoke(&tl::functions::account::GetPassword {})
            .await?
            .into();
        ensure!(
            parameters.current_algo.is_some()
                && parameters.srp_id.is_some()
                && parameters.srp_b.is_some(),
            "Telegram did not return password verification parameters."
        );
        match self
            .client
            .check_password(PasswordToken::new(parameters), password)
            .await
        {
            Ok(_) => Ok(self.transition(Authorization::Ready)),
            Err(SignInError::InvalidPassword(_)) => bail!("Incorrect password."),
            Err(error) => Err(error.into()),
        }
    }

    async fn migrate(&self, dc: i32) -> Result<()> {
        let old = self.profile.session.home_dc_id()?;
        ensure!(
            self.profile.session.dc_option(dc)?.is_some(),
            "Unknown login data center"
        );
        self.profile.session.set_home_dc_id(dc).await?;
        if old != dc {
            self.handle.disconnect_from_dc(old);
        }
        Ok(())
    }

    async fn export_qr(&mut self) -> Result<Event> {
        use tl::enums::auth::LoginToken;
        let mut response = self
            .client
            .invoke(&tl::functions::auth::ExportLoginToken {
                api_id: self.config.api_id,
                api_hash: self.config.api_hash.clone(),
                except_ids: vec![],
            })
            .await;
        if let Ok(LoginToken::MigrateTo(migration)) = response {
            self.migrate(migration.dc_id).await?;
            response = self
                .client
                .invoke(&tl::functions::auth::ImportLoginToken {
                    token: migration.token,
                })
                .await;
        }
        match response {
            Ok(LoginToken::Token(token)) => {
                let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
                let seconds = (i64::from(token.expires) - now).clamp(1, 60) as u64;
                self.stage = Authorization::Qr;
                self.qr_expires = Some(Instant::now() + Duration::from_secs(seconds));
                let url = format!("tg://login?token={}", URL_SAFE_NO_PAD.encode(token.token));
                Ok(Event::Auth(Authorization::Qr, Some(url)))
            }
            Ok(LoginToken::Success(success)) => {
                Ok(self.accept_authorization(success.authorization))
            }
            Ok(LoginToken::MigrateTo(_)) => {
                bail!("Telegram returned a second QR data center migration.")
            }
            Err(error) if error.is("SESSION_PASSWORD_NEEDED") => {
                Ok(self.transition(Authorization::Password))
            }
            Err(error) => Err(error.into()),
        }
    }
}
