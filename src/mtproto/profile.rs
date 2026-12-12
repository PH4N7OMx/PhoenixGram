use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    net::SocketAddrV6,
    path::PathBuf,
    sync::Arc,
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use directories::ProjectDirs;
use grammers_client::session::{Session, SessionData, storages::MemorySession, types::DcOption};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

pub(super) struct Config {
    pub api_id: i32,
    pub api_hash: String,
    test_dc: bool,
    root: PathBuf,
    entropy: Vec<u8>,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let (api_id, api_hash) = api_credentials(
            env::var("PHOENIXGRAM_API_ID"),
            env::var("PHOENIXGRAM_API_HASH"),
        )?;
        let test_dc = env::var("PHOENIXGRAM_TEST_API").as_deref() == Ok("1");
        let directory = ProjectDirs::from("", "", "Phoenixgram")
            .context("Cannot locate the Phoenixgram data directory")?;
        let root = directory.data_local_dir().join("mtproto").join(if test_dc {
            "test"
        } else {
            "production"
        });
        let entropy = STANDARD
            .decode(env::var("PHOENIXGRAM_DATABASE_KEY").unwrap_or_default())
            .context("PHOENIXGRAM_DATABASE_KEY must be base64")?;
        Ok(Self {
            api_id,
            api_hash,
            test_dc,
            root,
            entropy,
        })
    }
}

// Public TDESKTOP_API_TEST credentials from Telegram Desktop's telegram_options.cmake.
const DESKTOP_DEVELOPMENT_API: (i32, &str) = (17349, "344583e45741c457fe1862106095a5eb");

fn api_credentials(
    id: Result<String, env::VarError>,
    hash: Result<String, env::VarError>,
) -> Result<(i32, String)> {
    let (api_id, api_hash) = match (id, hash) {
        (Err(env::VarError::NotPresent), Err(env::VarError::NotPresent)) => {
            let (id, hash) = DESKTOP_DEVELOPMENT_API;
            return Ok((id, hash.into()));
        }
        (Ok(id), Ok(hash)) => (id.parse::<i32>().context("Invalid Telegram API ID")?, hash),
        _ => anyhow::bail!("Set both PHOENIXGRAM_API_ID and PHOENIXGRAM_API_HASH, or unset both."),
    };
    ensure!(
        api_id > 0 && api_hash.len() == 32 && api_hash.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "Invalid Telegram API credentials"
    );
    Ok((api_id, api_hash))
}
#[derive(Serialize, Deserialize)]
struct StoredSession {
    api_id: i32,
    test_dc: bool,
    home_dc: i32,
    datacenters: Vec<DcOption>,
}

pub(super) struct Profile {
    pub session: Arc<MemorySession>,
    path: PathBuf,
    _lock: File,
}

impl Profile {
    pub fn open(config: &Config) -> Result<Self> {
        fs::create_dir_all(&config.root).context("Cannot create the MTProto profile directory")?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(config.root.join("profile.lock"))?;
        lock.try_lock().context(
            "Cannot lock the MTProto profile. Check whether Phoenixgram is already open.",
        )?;
        let path = config.root.join("session-v1.bin");
        let mut data = initial_session(config.test_dc);
        match fs::read(&path) {
            Ok(encrypted) => {
                let decrypted = protect(&encrypted, &config.entropy, false).context(
                    "Cannot unlock the MTProto session with this Windows user and database key",
                )?;
                let stored: StoredSession = serde_json::from_slice(&decrypted)
                    .context("Cannot read the MTProto session")?;
                ensure!(
                    stored.api_id == config.api_id && stored.test_dc == config.test_dc,
                    "The saved MTProto session belongs to a different API ID or environment"
                );
                ensure!(
                    data.dc_options.contains_key(&stored.home_dc),
                    "Invalid MTProto home data center"
                );
                data.home_dc = stored.home_dc;
                for option in stored.datacenters {
                    ensure!(
                        data.dc_options.contains_key(&option.id),
                        "Invalid MTProto data center"
                    );
                    data.dc_options.insert(option.id, option);
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("Cannot open the MTProto session"),
        }
        Ok(Self {
            session: Arc::new(data.into()),
            path,
            _lock: lock,
        })
    }

    pub fn save(&self, config: &Config) -> Result<()> {
        let mut datacenters = Vec::new();
        for id in 1..=if config.test_dc { 3 } else { 5 } {
            if let Some(option) = self.session.dc_option(id)? {
                datacenters.push(option);
            }
        }
        let stored = StoredSession {
            api_id: config.api_id,
            test_dc: config.test_dc,
            home_dc: self.session.home_dc_id()?,
            datacenters,
        };
        let encrypted = protect(&serde_json::to_vec(&stored)?, &config.entropy, true)?;
        let mut temporary = NamedTempFile::new_in(&config.root)?;
        temporary.write_all(&encrypted)?;
        temporary.as_file().sync_all()?;
        temporary.persist(&self.path)?;
        Ok(())
    }
}

fn initial_session(test_dc: bool) -> SessionData {
    if !test_dc {
        return SessionData::default();
    }
    let datacenters = [
        (1, "149.154.175.10:443", "[2001:b28:f23d:f001::e]:443"),
        (2, "149.154.167.40:443", "[2001:67c:4e8:f002::e]:443"),
        (3, "149.154.175.117:443", "[2001:b28:f23d:f003::e]:443"),
    ];
    SessionData {
        home_dc: 2,
        dc_options: datacenters
            .into_iter()
            .map(|(id, ipv4, ipv6)| {
                (
                    id,
                    DcOption {
                        id,
                        ipv4: ipv4.parse().expect("static test IPv4 address"),
                        ipv6: ipv6
                            .parse::<SocketAddrV6>()
                            .expect("static test IPv6 address"),
                        auth_key: None,
                    },
                )
            })
            .collect(),
        ..SessionData::default()
    }
}

#[cfg(windows)]
fn protect(bytes: &[u8], entropy: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::{io, ptr, slice};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let blob = |data: &[u8]| {
        Ok::<_, anyhow::Error>(CRYPT_INTEGER_BLOB {
            cbData: data.len().try_into()?,
            pbData: data.as_ptr().cast_mut(),
        })
    };
    let input = blob(bytes)?;
    let entropy = blob(entropy)?;
    let extra = if entropy.cbData == 0 {
        ptr::null()
    } else {
        &entropy
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // DPAPI reads the input blobs and allocates an output buffer released with LocalFree.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                extra,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                extra,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let result = slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(not(windows))]
fn protect(_: &[u8], _: &[u8], _: bool) -> Result<Vec<u8>> {
    anyhow::bail!("MTProto session storage requires Windows")
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn public_credentials_are_used_only_when_both_overrides_are_absent() -> Result<()> {
        let missing = || Err(env::VarError::NotPresent);
        let sample = api_credentials(missing(), missing())?;
        assert!(sample.0 == DESKTOP_DEVELOPMENT_API.0 && sample.1 == DESKTOP_DEVELOPMENT_API.1);
        assert!(api_credentials(Ok("123".into()), missing()).is_err());
        assert!(api_credentials(missing(), Ok("0".repeat(32))).is_err());
        assert!(api_credentials(Ok("123".into()), Ok("invalid".into())).is_err());
        assert_eq!(
            api_credentials(Ok("123".into()), Ok("0".repeat(32)))?,
            (123, "0".repeat(32))
        );
        Ok(())
    }
    #[tokio::test]
    async fn encrypted_profile_reopens_and_cannot_be_opened_twice() -> Result<()> {
        let root = tempfile::tempdir()?;
        let config = Config {
            api_id: 1,
            api_hash: String::new(),
            test_dc: true,
            root: root.path().into(),
            entropy: b"offline test".to_vec(),
        };
        let profile = Profile::open(&config)?;
        assert!(Profile::open(&config).is_err());
        let mut dc = profile.session.dc_option(2)?.unwrap();
        dc.auth_key = Some([42; 256]);
        profile.session.set_dc_option(&dc).await?;
        profile.save(&config)?;
        dc.auth_key = Some([101; 256]);
        profile.session.set_dc_option(&dc).await?;
        profile.save(&config)?;
        drop(profile);
        let reopened = Profile::open(&config)?;
        assert_eq!(reopened.session.dc_option(2)?, Some(dc));
        assert!(reopened.session.dc_option(4)?.is_none());
        drop(reopened);
        let wrong_key = Config {
            entropy: b"different key".to_vec(),
            ..config
        };
        assert!(Profile::open(&wrong_key).is_err());
        Ok(())
    }
}
