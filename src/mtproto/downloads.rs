use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use async_channel::Sender;
use grammers_client::{Client, media::Media, session::storages::MemorySession, tl};
use tempfile::NamedTempFile;
use tokio::sync::oneshot;

use super::{check_private_copy, dialogs::peer_ref};
use crate::session::{DownloadMedia, DownloadResult, Event, MessageKey, PhotoPurpose};

pub(super) async fn download(
    client: &Client,
    session: &MemorySession,
    events: &Sender<Event>,
    target: MessageKey,
    media: DownloadMedia,
    destination: PathBuf,
    cancellation: oneshot::Receiver<()>,
) -> DownloadResult {
    tokio::select! {
        biased;
        _ = cancellation => DownloadResult::Cancelled,
        result = save_media(client, session, events, target, media, &destination) => {
            match result {
                Ok(()) => DownloadResult::Saved(destination),
                Err(error) => DownloadResult::Failed(format!("{error:#}")),
            }
        }
    }
}

pub(super) async fn fresh_message(
    client: &Client,
    session: &MemorySession,
    target: MessageKey,
    sharing: bool,
) -> Result<grammers_client::message::Message> {
    if sharing && target.chat > 0 {
        check_private_copy(client, session, target).await?;
    }
    let peer = peer_ref(session, target.chat).await?;
    let mut messages = tokio::time::timeout(
        Duration::from_secs(15),
        client.get_messages_by_id(peer, &[i32::try_from(target.id)?]),
    )
    .await
    .context("Timed out retrieving the original message.")??;
    let message = messages
        .pop()
        .flatten()
        .context("The original message is unavailable.")?;
    let tl::enums::Message::Message(raw) = &message.raw else {
        anyhow::bail!("The original message is unavailable.");
    };
    ensure!(
        message.peer_id() == peer.id && (!sharing || !raw.noforwards),
        "This message is unavailable or sharing is restricted."
    );
    Ok(message)
}

async fn save_media(
    client: &Client,
    session: &MemorySession,
    events: &Sender<Event>,
    target: MessageKey,
    media: DownloadMedia,
    destination: &Path,
) -> Result<()> {
    ensure!(
        !destination.try_exists()?,
        "A file already exists at that location. Choose another filename."
    );
    let message = fresh_message(client, session, target, true).await?;
    let (mut chunks, expected) = match media {
        DownloadMedia::Document(id) => {
            let Some(Media::Document(document)) = message.media() else {
                anyhow::bail!("This message no longer contains a file.");
            };
            ensure!(
                document.raw.ttl_seconds.unwrap_or_default() == 0,
                "This file cannot be saved."
            );
            ensure!(document.id() == id, "The file in this message has changed.");
            (client.iter_download(&document), document.size())
        }
        DownloadMedia::Photo(id) => {
            use grammers_client::media::Downloadable;
            let photo = super::photos::photo_file(message.media(), id, PhotoPurpose::View)?;
            (client.iter_download(&photo), photo.size())
        }
    };
    let expected = expected.context("The file size is unavailable.")? as u64;
    let directory = destination
        .parent()
        .context("Choose a destination folder.")?;
    let mut staged = tempfile::Builder::new()
        .prefix(".phoenixgram-")
        .tempfile_in(directory)
        .context("Could not create a temporary file in the destination folder.")?;
    let mut received = 0u64;
    let mut last_update = Instant::now();
    loop {
        let chunk = tokio::time::timeout(Duration::from_secs(30), chunks.next())
            .await
            .context("Timed out receiving file data.")??;
        let Some(chunk) = chunk else { break };
        if received == 0 && matches!(media, DownloadMedia::Photo(_)) {
            ensure!(
                chunk.starts_with(&[0xff, 0xd8]),
                "The JPEG photo is invalid."
            );
        }
        received += chunk.len() as u64;
        ensure!(
            received <= expected,
            "The download exceeds the expected file size."
        );
        staged
            .write_all(&chunk)
            .context("Could not write file data.")?;
        if last_update.elapsed() >= Duration::from_millis(125) {
            events
                .send(Event::DownloadProgress(target, received))
                .await
                .map_err(|_| anyhow::anyhow!("The download window closed."))?;
            last_update = Instant::now();
        }
    }
    publish(staged, destination, expected, received)
}

fn publish(staged: NamedTempFile, destination: &Path, expected: u64, received: u64) -> Result<()> {
    ensure!(
        received == expected,
        "The download ended before the complete file arrived."
    );
    staged
        .as_file()
        .sync_all()
        .context("Could not finish writing the file.")?;
    staged.persist_noclobber(destination).map_err(|error| {
        if error.error.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("A file already exists at that location. Choose another filename.")
        } else {
            anyhow::Error::from(error.error).context("Could not save the downloaded file.")
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_and_conflicting_downloads_leave_the_destination_intact() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("document.bin");
        let mut staged = NamedTempFile::new_in(directory.path()).unwrap();
        staged.write_all(b"part").unwrap();
        assert!(publish(staged, &destination, 8, 4).is_err());
        assert!(!destination.exists());
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);

        std::fs::write(&destination, b"existing").unwrap();
        let mut staged = NamedTempFile::new_in(directory.path()).unwrap();
        staged.write_all(b"new").unwrap();
        assert!(publish(staged, &destination, 3, 3).is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), b"existing");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn completed_download_is_published_and_the_staging_file_is_removed() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("document.bin");
        let mut staged = NamedTempFile::new_in(directory.path()).unwrap();
        staged.write_all(b"file").unwrap();
        publish(staged, &destination, 4, 4).unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"file");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }
}
