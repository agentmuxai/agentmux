// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A moved file's source is removed only while it is still what was copied:
//! what was written to it since isn't in the copy.

use tokio::runtime::Handle;

use super::super::jobs::HostJob;
use super::{End, Outcome, Transfer};
use crate::backend::rpc_types::FsOpKind;

/// How a source file looked just before it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    size: u64,
    /// Nanoseconds on this computer, milliseconds on a host.
    modified: Option<u128>,
    /// Device and inode, so a new version saved by rename is told apart
    /// (Unix, this computer only).
    id: Option<(u64, u64)>,
}

#[cfg(unix)]
fn local_id(m: &std::fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn local_id(_: &std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

impl End {
    pub(super) fn stamp(&self, rt: &Handle, path: &str) -> Result<Stamp, String> {
        match self {
            End::Local => {
                let m = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
                let modified = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos());
                Ok(Stamp { size: m.len(), modified, id: local_id(&m) })
            }
            End::Host { .. } => {
                let info = self.stat(rt, path)?.ok_or("it isn't there anymore")?;
                Ok(Stamp { size: info.size, modified: info.mtime.map(u128::from), id: None })
            }
        }
    }

    /// Remove a copied file's source, unless it is no longer what was copied:
    /// `before` is how it looked before the read, `copied` the bytes read.
    pub(super) fn remove_copied(
        &self,
        rt: &Handle,
        path: &str,
        before: Option<Stamp>,
        copied: u64,
    ) -> Result<(), String> {
        let now = self.stamp(rt, path)?;
        if before != Some(now) || now.size != copied {
            return Err("it changed while it was being copied, so it was left as it is".to_string());
        }
        self.remove(rt, path)
    }
}

impl Transfer<'_> {
    /// Make a folder on the destination.
    pub(super) fn make_dir(&self, job: &mut HostJob<'_, '_>, path: &str) -> Result<(), String> {
        self.dest.mkdir(self.rt, path)?;
        job.wrote_anew();
        Ok(())
    }

    /// A placed file's last step: in a move, its source goes.
    pub(super) fn placed(
        &self,
        job: &mut HostJob<'_, '_>,
        src: &str,
        shown: &str,
        before: Option<Stamp>,
        copied: u64,
    ) -> Outcome {
        job.wrote_anew();
        if self.kind == FsOpKind::Move {
            if let Err(e) = self.src.remove_copied(self.rt, src, before, copied) {
                job.fail(shown, format!("Copied, but the original is still there: {e}"));
                return Outcome::NotDone;
            }
        }
        Outcome::Done
    }
}
