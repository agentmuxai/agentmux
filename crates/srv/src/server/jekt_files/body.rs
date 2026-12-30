// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The files of a jekt as they come off the request's body: into the store, or read past.

use super::{attachments, check_manifest, jekt_files, withheld_reason, InjectionRequest, TRANSFER_TIMEOUT};

/// [`read_files`], for as long as a transfer may take: one that stalls gives its slot back, and what arrived whole is kept.
pub(super) async fn read_files_in_time<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
    req: &InjectionRequest,
    files: &[jekt_files::JektFile],
    tier: &str,
    withheld: bool,
) -> Result<bool, String> {
    let read = read_files(reader, files, tier, super::derives_on_receipt(req), withheld);
    tokio::time::timeout(TRANSFER_TIMEOUT, read).await.unwrap_or_else(|_| {
        tracing::warn!(target = %req.target_agent, "jekt files: transfer timed out");
        Ok(false)
    })
}

/// Take the jekt's files off the body: into the store, or (`withheld`) read
/// past unstored. `Ok(false)`: some did not arrive, and may when the message
/// is sent again. `Err` says why the message is refused.
async fn read_files<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
    files: &[jekt_files::JektFile],
    tier: &str,
    derive: bool,
    withheld: bool,
) -> Result<bool, String> {
    if withheld {
        // Same machine, full key: read past the files unstored, so the
        // sender gets this answer rather than a reset connection.
        read_past(reader, files).await;
        return Ok(true);
    }
    match attachments::get() {
        Some(svc) => store_files(&svc, files, reader, tier, derive).await,
        None => Ok(false), // no store: none was kept
    }
}

/// Reads as many bytes as `files` declare, and keeps none.
async fn read_past<R: tokio::io::AsyncRead + Unpin>(reader: &mut R, files: &[jekt_files::JektFile]) {
    let total = files.iter().fold(0u64, |sum, f| sum.saturating_add(f.size));
    let mut rest = tokio::io::AsyncReadExt::take(reader, total);
    let _ = tokio::io::copy(&mut rest, &mut tokio::io::sink()).await;
}

/// Reads past the files of a copy that is not delivered again, so that its sender hears the answer rather than a reset connection
/// and stops sending them. Only for a sender whose files are taken here (another AgentMux on this computer, or a LAN signature that
/// holds) and a manifest within the limits; for any other nothing is read. It ends with the time a transfer may take.
pub(super) async fn read_past_copy<R: tokio::io::AsyncRead + Unpin>(req: &InjectionRequest, reader: &mut R) {
    let taken_here = match req.delivery_tier.as_deref() {
        Some("channel") => true,
        Some("lan") => withheld_reason(req).is_none(),
        _ => false,
    };
    if !taken_here || check_manifest(req).is_err() {
        return;
    }
    let files = req.files.as_deref().unwrap_or_default();
    if tokio::time::timeout(TRANSFER_TIMEOUT, read_past(reader, files)).await.is_err() {
        tracing::warn!(target = %req.target_agent, "jekt files: the transfer of a copy timed out");
    }
}

/// A file in `incoming/` that is removed when dropped, unless taken.
struct PartFile(Option<std::path::PathBuf>);

impl Drop for PartFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// How long to wait for a byte after the last file before taking the body as ended.
const TRAILING_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Stream each file into the store, keeping the ones whose bytes match
/// their hash and size. A file that doesn't is dropped, and the list says it
/// didn't arrive; a stream that ends early leaves the rest missing. `Ok` says
/// whether every file is in the store.
///
/// Held to the limits of `tier` here as well as by the caller's manifest
/// check: nothing is created for a file whose declared size, or the running
/// total of the message, is over them, and a body that goes on after the last
/// file is refused. At most the declared bytes of a file are ever written, and
/// a partial file is removed.
///
/// With `derive` unset (the sender is not proven) a file is stored as it
/// arrived and nothing is read from it: no type sniffing, preview or text.
pub(super) async fn store_files<R: tokio::io::AsyncRead + Unpin>(
    svc: &std::sync::Arc<attachments::Service>,
    files: &[jekt_files::JektFile],
    reader: &mut R,
    tier: &str,
    derive: bool,
) -> Result<bool, String> {
    use sha2::Digest;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    jekt_files::check_tier_limits(files, tier)?;
    let (per_file, per_jekt) = jekt_files::tier_limits(tier).unwrap_or((0, 0));
    let mut stored = 0u64;
    let mut whole = true;
    for f in files {
        if f.size > per_file || f.size > per_jekt.saturating_sub(stored) {
            return Err("more bytes than the limits allow were declared".to_string());
        }
        stored += f.size;
        let tmp = svc.store().new_incoming_path();
        // Removes the partial file even when the copy is dropped mid-read
        // (the transfer's deadline); kept only once the store has it.
        let mut guard = PartFile(Some(tmp.clone()));
        let copied = async {
            let mut out = tokio::fs::File::create(&tmp).await?;
            let mut hasher = sha2::Sha256::new();
            let mut left = f.size;
            let mut buf = vec![0u8; 64 * 1024];
            while left > 0 {
                let want = buf.len().min(left as usize);
                let n = reader.read(&mut buf[..want]).await?;
                if n == 0 {
                    return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "cut short"));
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n]).await?;
                left -= n as u64;
            }
            out.flush().await?;
            Ok::<_, std::io::Error>(hex::encode(hasher.finalize()))
        }
        .await;
        match copied {
            Ok(sha) if sha == f.sha256 => {
                let placed = if derive {
                    svc.commit_upload(tmp.clone(), sha, f.name.clone()).await.map(|_| ())
                } else {
                    svc.store_undecoded(tmp.clone(), sha, f.name.clone()).await
                };
                match placed {
                    Ok(()) => guard.0 = None,
                    Err(e) => {
                        whole = false;
                        tracing::warn!(file = %f.name, error = %e.message, "jekt files: received file not stored");
                    }
                }
            }
            Ok(_) => {
                whole = false;
                tracing::warn!(file = %f.name, "jekt files: received bytes don't match their hash");
            }
            Err(e) => {
                tracing::warn!(file = %f.name, error = %e, "jekt files: transfer cut short");
                return Ok(false);
            }
        }
    }
    // The body ends with the last file: a byte after it was not declared.
    let mut extra = [0u8; 1];
    if let Ok(Ok(n)) = tokio::time::timeout(TRAILING_WAIT, reader.read(&mut extra)).await {
        if n > 0 {
            return Err("more bytes were sent than the message declared".to_string());
        }
    }
    Ok(whole)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    /// A message with one file of `size` bytes, over `tier`.
    fn with_a_file(tier: &str, lan_verified: Option<bool>, size: u64) -> InjectionRequest {
        let files = vec![jekt_files::JektFile { sha256: "0".repeat(64), name: "notes.txt".into(), size }];
        InjectionRequest {
            target_agent: "opaz".into(),
            request_id: Some(jekt_files::bind_msgid("m-copy", &files)),
            delivery_tier: Some(tier.into()),
            lan_verified,
            files: Some(files),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn only_a_copy_whose_files_are_taken_here_is_read_past() {
        let unbound = InjectionRequest { request_id: Some("another id".into()), ..with_a_file("lan", Some(true), 3) };
        for (req, left) in [
            (with_a_file("lan", Some(true), 3), 0),
            (with_a_file("channel", None, 3), 0),
            (with_a_file("lan", None, 3), 3),
            (with_a_file("lan", Some(false), 3), 3),
            (with_a_file("wan", None, 3), 3),
            (with_a_file("lan", Some(true), u64::MAX), 3),
            (unbound, 3),
        ] {
            let mut reader: &[u8] = b"abc";
            read_past_copy(&req, &mut reader).await;
            assert_eq!(reader.len(), left, "{:?} {:?}", req.delivery_tier, req.lan_verified);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_copy_whose_files_stop_coming_is_given_up_after_the_time_of_a_transfer() {
        let (mut sender, mut reader) = tokio::io::duplex(8);
        sender.write_all(b"ab").await.unwrap();
        let began = tokio::time::Instant::now();
        read_past_copy(&with_a_file("lan", Some(true), 3), &mut reader).await;
        assert!(began.elapsed() >= TRANSFER_TIMEOUT && began.elapsed() < TRANSFER_TIMEOUT * 2);
    }
}
