// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The destination's staging area for a move (SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER sections 5 and 6.2): the sealed chunks
//! of an incoming archive, which of them have arrived, and the state of the move. Nothing here registers an agent; the
//! area only holds bytes until they are verified, and the one way out of it toward registration is `staged`, which is
//! reached only with every chunk present.
//!
//! **Limits.** At most two moves at once on this computer and one per source computer, a disk quota per source (counted
//! from what each offer declared, with room for the largest archive a source can write: it has stopped the agent by the time
//! it knows the size), an offer that waits ten minutes for its first chunk is dropped, and anything older than 24 hours is
//! removed. The record of a move that registered its agent stays for 90 days, without its chunks: the source may not have
//! heard the answer, and asks again when someone resumes the move there. A chunk outside the declared count, of a size its
//! place does not allow, or for another attempt is refused before it is written.
//!
//! **One move, one counterpart.** A move is bound to the source install and the requester that made the offer; every
//! later call must come from that pair. **Restart safety.** The state is a file and each chunk is a file written once, so a
//! restart resumes at the same place and a chunk sent again changes nothing.
//!
//! The area is keyed by move id; an attempt is part of the move's record, and a new, higher attempt of a move by the same
//! counterpart is a new offer that replaces the earlier attempt's chunks (an attempt that was aborted can be followed too).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::backend::agent_archive::manifest::CHUNK_BYTES;
use crate::backend::agent_archive::Limits;

/// The bytes a sealed chunk adds to its plaintext (the authentication tag).
const TAG_LEN: u64 = 16;
const STATE_FILE: &str = "move.json";
const CHUNKS_DIR: &str = "chunks";
const SCRATCH_FILE: &str = "archive.tmp";
/// What the file of an archive may add to its contents: the names and sizes of its parts.
const ARCHIVE_OVERHEAD_BYTES: u64 = 64 * 1024 * 1024;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// What the destination allows.
#[derive(Debug, Clone, Copy)]
pub struct Quotas {
    /// Moves in progress on this computer at once.
    pub max_moves: usize,
    /// Moves in progress from one source computer at once.
    pub max_per_source: usize,
    /// Bytes of staging a source may hold, as its offers declared them.
    pub max_bytes_per_source: u64,
    /// How long an offer waits for its first chunk.
    pub offer_ttl_ms: i64,
    /// How long anything stays, but the record of a move that registered its agent.
    pub staging_ttl_ms: i64,
    /// How long that record stays.
    pub committed_ttl_ms: i64,
}

impl Default for Quotas {
    fn default() -> Self {
        Self {
            max_moves: 2,
            max_per_source: 1,
            max_bytes_per_source: Limits::default().max_total_bytes + ARCHIVE_OVERHEAD_BYTES,
            offer_ttl_ms: 10 * 60 * 1000,
            staging_ttl_ms: DAY_MS,
            committed_ttl_ms: 90 * DAY_MS,
        }
    }
}

/// Where a move stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveState {
    /// Filed, no chunk yet.
    Offered,
    /// At least one chunk is here.
    Receiving,
    /// Every chunk is here and the caller has verified the archive. The only state `commit` may start from.
    Staged,
    /// A commit has begun: the agent is being registered. Nothing may abort or replace the move until it ends.
    Committing,
    /// Registered: the staging area has done its work.
    Committed,
    /// Aborted: nothing of it is kept but this record.
    Aborted,
}

impl MoveState {
    fn is_live(self) -> bool {
        matches!(self, Self::Offered | Self::Receiving | Self::Staged | Self::Committing)
    }
}

/// Whether the person (or a standing setting) at this computer has allowed the move to be received.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Consent {
    /// Not decided: no chunk is taken.
    #[default]
    Pending,
    Granted,
    Refused,
}

/// The pair that owns a move: the source install and the requester (the agent or window that asked).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counterpart {
    pub source_install: String,
    pub requester: String,
}

/// What an offer declares, taken from its verified manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub move_id: String,
    pub attempt: u32,
    pub counterpart: Counterpart,
    pub manifest_hash: String,
    pub total_chunks: u64,
    /// The plaintext size of the whole archive.
    pub total_bytes: u64,
    /// The verified, signed summary of the offer (as the caller kept it), which the consent text and the later
    /// verification are built from. Kept with the move; never read back from the wire.
    pub summary: String,
    /// What the person was shown about the route the offer names, word for word, empty when it names none: a route is kept at
    /// the commit only when it still comes to exactly this, so something that changed after the person decided is not billed.
    pub route_shown: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    move_id: String,
    attempt: u32,
    counterpart: Counterpart,
    manifest_hash: String,
    total_chunks: u64,
    total_bytes: u64,
    state: MoveState,
    created_ms: i64,
    first_chunk_ms: Option<i64>,
    #[serde(default)]
    consent: Consent,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    route_shown: String,
}

/// What a caller is told about a move: its state and which chunks it still needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: MoveState,
    pub consent: Consent,
    pub attempt: u32,
    pub total_chunks: u64,
    pub received: u64,
    /// The indexes not yet here, in order (empty once complete).
    pub missing: Vec<u64>,
}

/// Why a call was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StageError {
    /// The offer's own numbers are not possible.
    BadOffer(&'static str),
    /// Another move is under way: too many at once, or from this source, or past its disk quota.
    Busy(&'static str),
    /// No such move (never offered, expired or removed).
    Unknown,
    /// The move belongs to another source or requester.
    NotYours,
    /// The move is in a state that does not allow this (for example a chunk after `staged`, or a commit before it).
    WrongState(MoveState),
    /// The move has not been allowed (or was refused) by the person at this computer: no chunk is taken.
    NotAllowed(Consent),
    /// The call is for another attempt than the one staged.
    WrongAttempt { staged: u32 },
    /// The chunk's index or size is not one the offer declared.
    BadChunk(&'static str),
    /// A chunk with this index is already here with different bytes.
    ChunkConflict(u64),
    /// `staged` was asked for before every chunk is here.
    Incomplete { missing: u64 },
    /// The offer waited too long for its first chunk.
    Expired,
    Io(String),
}

impl std::fmt::Display for StageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadOffer(why) => write!(f, "the offer is not possible: {why}"),
            Self::Busy(why) => write!(f, "this computer cannot take the move now: {why}"),
            Self::Unknown => write!(f, "no such move here"),
            Self::NotYours => write!(f, "that move belongs to another computer or requester"),
            Self::WrongState(s) => write!(f, "the move is {s:?}, which does not allow that"),
            Self::NotAllowed(c) => write!(f, "the move is not allowed here ({c:?})"),
            Self::WrongAttempt { staged } => write!(f, "this is not the attempt staged here (attempt {staged})"),
            Self::BadChunk(why) => write!(f, "the chunk is refused: {why}"),
            Self::ChunkConflict(i) => write!(f, "chunk {i} is already here with different bytes"),
            Self::Incomplete { missing } => write!(f, "{missing} chunks are still missing"),
            Self::Expired => write!(f, "the offer expired before its first chunk"),
            Self::Io(e) => write!(f, "the staging area could not be used: {e}"),
        }
    }
}

impl std::error::Error for StageError {}

fn io(e: std::io::Error) -> StageError {
    StageError::Io(e.to_string())
}

/// The staging area under one directory.
pub struct Staging {
    root: PathBuf,
    quotas: Quotas,
    /// Serializes the changes to one area's files within this process.
    lock: Mutex<()>,
}

impl Staging {
    pub fn open(root: impl Into<PathBuf>, quotas: Quotas) -> Result<Self, StageError> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(io)?;
        Ok(Self { root, quotas, lock: Mutex::new(()) })
    }

    fn dir(&self, move_id: &str) -> PathBuf {
        self.root.join(move_id)
    }

    fn read(&self, move_id: &str) -> Result<Record, StageError> {
        if !valid_move_id(move_id) {
            return Err(StageError::Unknown);
        }
        let bytes = fs::read(self.dir(move_id).join(STATE_FILE)).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { StageError::Unknown } else { io(e) })?;
        serde_json::from_slice(&bytes).map_err(|e| StageError::Io(format!("the move's record is unreadable: {e}")))
    }

    fn write(&self, rec: &Record) -> Result<(), StageError> {
        write_atomic(&self.dir(&rec.move_id).join(STATE_FILE), &serde_json::to_vec(rec).map_err(|e| StageError::Io(e.to_string()))?)
    }

    fn records(&self) -> Vec<Record> {
        let Ok(entries) = fs::read_dir(&self.root) else { return Vec::new() };
        entries.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).filter_map(|id| self.read(&id).ok()).collect()
    }

    /// Whether an agent is on its way here now.
    pub fn any_live(&self) -> bool {
        self.records().iter().any(|r| r.state.is_live())
    }

    /// The record of `move_id` when `who` owns it.
    fn owned(&self, move_id: &str, who: &Counterpart) -> Result<Record, StageError> {
        let rec = self.read(move_id)?;
        if rec.counterpart == *who {
            Ok(rec)
        } else {
            Err(StageError::NotYours)
        }
    }

    /// Which chunks are here, from one listing of their folder: this is asked for every chunk that arrives.
    fn present(&self, rec: &Record) -> Vec<bool> {
        let mut here = vec![false; rec.total_chunks as usize];
        let Ok(entries) = fs::read_dir(self.dir(&rec.move_id).join(CHUNKS_DIR)) else { return here };
        for entry in entries.flatten() {
            let index = entry.file_name().to_str().and_then(|name| name.strip_suffix(".chunk")).and_then(|i| i.parse::<usize>().ok());
            if let Some(slot) = index.and_then(|i| here.get_mut(i)) {
                *slot = true;
            }
        }
        here
    }

    fn chunk_path(&self, move_id: &str, index: u64) -> PathBuf {
        self.dir(move_id).join(CHUNKS_DIR).join(format!("{index:010}.chunk"))
    }

    /// Removes what has expired: an offer with no chunk after the offer time, anything older than the staging time, and
    /// the record of a move that registered its agent after its own, longer time. Called by every offer; also on its own at
    /// a start.
    pub fn sweep(&self, now_ms: i64) {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.sweep_locked(now_ms);
    }

    fn sweep_locked(&self, now_ms: i64) {
        let Ok(entries) = fs::read_dir(&self.root) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(id) = entry.file_name().to_str().map(str::to_string) else { continue };
            let drop_it = match self.read(&id) {
                // A move whose agent is being registered stays until the outcome is recorded.
                Ok(rec) if rec.state == MoveState::Committing => false,
                Ok(rec) if rec.state == MoveState::Committed => now_ms - rec.created_ms > self.quotas.committed_ttl_ms,
                Ok(rec) => {
                    now_ms - rec.created_ms > self.quotas.staging_ttl_ms || (rec.state == MoveState::Offered && now_ms - rec.created_ms > self.quotas.offer_ttl_ms)
                }
                // A directory with no readable record is not a move this area made: it is removed once it is old.
                Err(_) => fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_millis() as i64 > self.quotas.staging_ttl_ms),
            };
            if drop_it {
                let _ = fs::remove_dir_all(&path);
            }
        }
    }

    /// Commits begun longer ago than the staging time and never finished: `(move id, who filed it, the offer's summary)`.
    /// The sweep leaves them, because only the caller can take back what such a commit already placed.
    pub fn stale_commits(&self, now_ms: i64) -> Vec<(String, Counterpart, String)> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let stale = |r: &Record| r.state == MoveState::Committing && now_ms - r.created_ms > self.quotas.staging_ttl_ms;
        self.records().into_iter().filter(stale).map(|r| (r.move_id, r.counterpart, r.summary)).collect()
    }

    /// Ends a commit that was cut short, once what it placed is taken back: the move is over and its chunks go.
    pub fn abandon_commit(&self, move_id: &str, who: &Counterpart) -> Result<(), StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut rec = self.owned(move_id, who)?;
        if rec.state != MoveState::Committing {
            return Err(StageError::WrongState(rec.state));
        }
        rec.state = MoveState::Aborted;
        self.write(&rec)?;
        let _ = fs::remove_dir_all(self.dir(move_id).join(CHUNKS_DIR));
        let _ = fs::remove_file(self.dir(move_id).join(SCRATCH_FILE));
        Ok(())
    }

    /// Files an offer. An offer for a move already filed by the same counterpart with the same numbers is accepted again
    /// (a source that did not hear the first answer); a different one for the same move id is refused.
    pub fn offer(&self, offer: &Offer, now_ms: i64) -> Result<(), StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.sweep_locked(now_ms);
        check_offer(offer)?;
        // A move id already filed: the same offer again is accepted; a higher attempt by the same counterpart replaces the
        // earlier attempt (its chunks go once the new offer is accepted); anything else is refused.
        let mut replacing = false;
        if let Ok(existing) = self.read(&offer.move_id) {
            if existing.counterpart != offer.counterpart {
                return Err(StageError::NotYours);
            }
            let same = existing.manifest_hash == offer.manifest_hash && existing.attempt == offer.attempt && existing.total_chunks == offer.total_chunks && existing.total_bytes == offer.total_bytes;
            if same && existing.state.is_live() {
                return Ok(());
            }
            if offer.attempt <= existing.attempt || matches!(existing.state, MoveState::Committed | MoveState::Committing) {
                return Err(StageError::BadOffer("a move with this id is already filed with other numbers"));
            }
            replacing = true;
        }
        let live: Vec<Record> = self.records().into_iter().filter(|r| r.state.is_live() && r.move_id != offer.move_id).collect();
        if live.len() >= self.quotas.max_moves {
            return Err(StageError::Busy("too many moves are under way"));
        }
        let from_source: Vec<&Record> = live.iter().filter(|r| r.counterpart.source_install == offer.counterpart.source_install).collect();
        if from_source.len() >= self.quotas.max_per_source {
            return Err(StageError::Busy("a move from this computer is already under way"));
        }
        let held: u64 = from_source.iter().map(|r| r.total_bytes).sum();
        if held.saturating_add(offer.total_bytes) > self.quotas.max_bytes_per_source {
            return Err(StageError::Busy("this computer's staging quota for the source is used up"));
        }
        if replacing {
            let _ = fs::remove_dir_all(self.dir(&offer.move_id));
        }
        fs::create_dir_all(self.dir(&offer.move_id).join(CHUNKS_DIR)).map_err(io)?;
        self.write(&Record {
            move_id: offer.move_id.clone(),
            attempt: offer.attempt,
            counterpart: offer.counterpart.clone(),
            manifest_hash: offer.manifest_hash.clone(),
            total_chunks: offer.total_chunks,
            total_bytes: offer.total_bytes,
            state: MoveState::Offered,
            created_ms: now_ms,
            first_chunk_ms: None,
            consent: Consent::Pending,
            summary: offer.summary.clone(),
            route_shown: offer.route_shown.clone(),
        })
    }

    /// Keeps one sealed chunk. Idempotent: the same bytes again change nothing.
    pub fn put_chunk(&self, move_id: &str, who: &Counterpart, attempt: u32, index: u64, sealed: &[u8], now_ms: i64) -> Result<Status, StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut rec = self.owned(move_id, who)?;
        if !matches!(rec.state, MoveState::Offered | MoveState::Receiving) {
            return Err(StageError::WrongState(rec.state));
        }
        if rec.attempt != attempt {
            return Err(StageError::WrongAttempt { staged: rec.attempt });
        }
        if rec.consent != Consent::Granted {
            return Err(StageError::NotAllowed(rec.consent));
        }
        if rec.state == MoveState::Offered && now_ms - rec.created_ms > self.quotas.offer_ttl_ms {
            let _ = fs::remove_dir_all(self.dir(move_id));
            return Err(StageError::Expired);
        }
        check_chunk(&rec, index, sealed.len() as u64)?;
        let path = self.chunk_path(move_id, index);
        match fs::read(&path) {
            Ok(have) if have == sealed => {}
            Ok(_) => return Err(StageError::ChunkConflict(index)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => write_atomic(&path, sealed)?,
            Err(e) => return Err(io(e)),
        }
        if rec.state == MoveState::Offered {
            rec.state = MoveState::Receiving;
            rec.first_chunk_ms = Some(now_ms);
            self.write(&rec)?;
        }
        Ok(self.status_of(&rec))
    }

    fn status_of(&self, rec: &Record) -> Status {
        // An ended move keeps no chunks, which is not a reason to send them again: nothing is missing.
        match rec.state {
            MoveState::Committed => return Status { state: rec.state, consent: rec.consent, attempt: rec.attempt, total_chunks: rec.total_chunks, received: rec.total_chunks, missing: Vec::new() },
            MoveState::Aborted => return Status { state: rec.state, consent: rec.consent, attempt: rec.attempt, total_chunks: rec.total_chunks, received: 0, missing: Vec::new() },
            _ => {}
        }
        let present = self.present(rec);
        Status {
            state: rec.state,
            consent: rec.consent,
            attempt: rec.attempt,
            total_chunks: rec.total_chunks,
            received: present.iter().filter(|p| **p).count() as u64,
            missing: present.iter().enumerate().filter(|(_, p)| !**p).map(|(i, _)| i as u64).collect(),
        }
    }

    /// What the person was shown about the route, as the offer was filed.
    pub fn route_shown_of(&self, move_id: &str, who: &Counterpart) -> Result<String, StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        Ok(self.owned(move_id, who)?.route_shown)
    }

    /// The signed summary the offer was filed with.
    pub fn summary_of(&self, move_id: &str, who: &Counterpart) -> Result<String, StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        Ok(self.owned(move_id, who)?.summary)
    }

    /// Records the decision of the person at this computer on an offered move: `Granted` lets chunks in, `Refused` ends
    /// the move. A decision is made once, and only on the attempt the person was shown: an offer replaced by a higher
    /// attempt meanwhile (another summary) is not decided by an answer to the earlier one.
    pub fn decide(&self, move_id: &str, who: &Counterpart, attempt: u32, allow: bool) -> Result<(), StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut rec = self.owned(move_id, who)?;
        if rec.attempt != attempt {
            return Err(StageError::WrongAttempt { staged: rec.attempt });
        }
        if !matches!(rec.state, MoveState::Offered) || rec.consent != Consent::Pending {
            return Err(StageError::WrongState(rec.state));
        }
        if allow {
            rec.consent = Consent::Granted;
        } else {
            rec.consent = Consent::Refused;
            rec.state = MoveState::Aborted;
        }
        self.write(&rec)
    }

    /// Where the move stands, for a resume.
    pub fn status(&self, move_id: &str, who: &Counterpart) -> Result<Status, StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let rec = self.owned(move_id, who)?;
        Ok(self.status_of(&rec))
    }

    /// The sealed chunk `index`, for the verifier that opens and checks the archive.
    pub fn read_chunk(&self, move_id: &str, who: &Counterpart, index: u64) -> Result<Vec<u8>, StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let rec = self.owned(move_id, who)?;
        if index >= rec.total_chunks {
            return Err(StageError::BadChunk("index outside the move"));
        }
        fs::read(self.chunk_path(move_id, index)).map_err(io)
    }

    /// Where the opened archive is put to be read and checked: a file inside this move's own folder, which a finished or
    /// ended move does not keep.
    pub fn scratch_file(&self, move_id: &str, who: &Counterpart) -> Result<PathBuf, StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        self.owned(move_id, who)?;
        Ok(self.dir(move_id).join(SCRATCH_FILE))
    }

    /// Records that the archive of `verified_attempt` was verified: every chunk is here and the caller has checked the
    /// manifest, the hashes and the contents. Refused with a chunk missing, or when the staged attempt is another one.
    pub fn mark_staged(&self, move_id: &str, who: &Counterpart, verified_attempt: u32) -> Result<(), StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut rec = self.owned(move_id, who)?;
        // What was verified is the archive of one attempt: a verifier that read an earlier attempt cannot vouch for a later one.
        if rec.attempt != verified_attempt {
            return Err(StageError::WrongAttempt { staged: rec.attempt });
        }
        match rec.state {
            MoveState::Staged => return Ok(()),
            MoveState::Receiving => {}
            other => return Err(StageError::WrongState(other)),
        }
        let missing = self.present(&rec).iter().filter(|p| !**p).count() as u64;
        if missing > 0 {
            return Err(StageError::Incomplete { missing });
        }
        rec.state = MoveState::Staged;
        self.write(&rec)
    }

    /// Starts a commit: only a `staged` move may, and it is reserved for the commit until it ends (`mark_committed`, or
    /// `end_commit_failed` when the agent could not be registered). A commit that was begun and not finished (a restart in
    /// between) is begun again.
    pub fn begin_commit(&self, move_id: &str, who: &Counterpart, attempt: u32) -> Result<(), StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut rec = self.owned(move_id, who)?;
        if rec.attempt != attempt {
            return Err(StageError::WrongAttempt { staged: rec.attempt });
        }
        match rec.state {
            MoveState::Committing => Ok(()),
            MoveState::Staged => {
                rec.state = MoveState::Committing;
                self.write(&rec)
            }
            other => Err(StageError::WrongState(other)),
        }
    }

    /// The agent could not be registered: the move is `staged` again, and may be committed again or aborted.
    pub fn end_commit_failed(&self, move_id: &str, who: &Counterpart) -> Result<(), StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut rec = self.owned(move_id, who)?;
        match rec.state {
            MoveState::Staged => Ok(()),
            MoveState::Committing => {
                rec.state = MoveState::Staged;
                self.write(&rec)
            }
            other => Err(StageError::WrongState(other)),
        }
    }

    /// The agent is registered: the move is recorded as committed first, then its chunks are removed (chunks left by a stop
    /// in between are only leftovers). The record stays until it is swept.
    pub fn mark_committed(&self, move_id: &str, who: &Counterpart) -> Result<(), StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut rec = self.owned(move_id, who)?;
        match rec.state {
            MoveState::Committed => return Ok(()),
            MoveState::Committing => {}
            other => return Err(StageError::WrongState(other)),
        }
        rec.state = MoveState::Committed;
        self.write(&rec)?;
        let _ = fs::remove_dir_all(self.dir(move_id).join(CHUNKS_DIR));
        let _ = fs::remove_file(self.dir(move_id).join(SCRATCH_FILE));
        Ok(())
    }

    /// Ends the move and drops its chunks. A move being committed, or committed, cannot be aborted.
    pub fn abort(&self, move_id: &str, who: &Counterpart) -> Result<(), StageError> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut rec = self.owned(move_id, who)?;
        match rec.state {
            MoveState::Aborted => return Ok(()),
            MoveState::Committed | MoveState::Committing => return Err(StageError::WrongState(rec.state)),
            _ => {}
        }
        rec.state = MoveState::Aborted;
        self.write(&rec)?;
        let _ = fs::remove_dir_all(self.dir(move_id).join(CHUNKS_DIR));
        let _ = fs::remove_file(self.dir(move_id).join(SCRATCH_FILE));
        Ok(())
    }
}

/// A move id is 128 random bits as hex, or another short name made of letters, digits and dashes: never a path.
fn valid_move_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn check_offer(o: &Offer) -> Result<(), StageError> {
    if !valid_move_id(&o.move_id) {
        return Err(StageError::BadOffer("the move id is not a plain name"));
    }
    if o.counterpart.source_install.is_empty() || o.counterpart.requester.is_empty() || o.manifest_hash.is_empty() {
        return Err(StageError::BadOffer("the source, requester and manifest hash must be named"));
    }
    if o.total_chunks == 0 || o.total_bytes == 0 {
        return Err(StageError::BadOffer("an archive has at least one chunk"));
    }
    // The chunk count follows from the size: all chunks full but the last, which holds the rest.
    if o.total_bytes.div_ceil(CHUNK_BYTES) != o.total_chunks {
        return Err(StageError::BadOffer("the chunk count does not match the size"));
    }
    Ok(())
}

/// What a chunk's sealed size must be at `index`, from the offer's numbers.
fn check_chunk(rec: &Record, index: u64, sealed_len: u64) -> Result<(), StageError> {
    if index >= rec.total_chunks {
        return Err(StageError::BadChunk("index outside the move"));
    }
    let plain = if index + 1 == rec.total_chunks { rec.total_bytes - (rec.total_chunks - 1) * CHUNK_BYTES } else { CHUNK_BYTES };
    if sealed_len != plain + TAG_LEN {
        return Err(StageError::BadChunk("size does not match its place in the declared archive"));
    }
    Ok(())
}

/// Writes `bytes` to `path` so a reader never sees half a file: a temporary name in the same folder, then a rename.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StageError> {
    let tmp = path.with_extension("part");
    let mut file = fs::File::create(&tmp).map_err(io)?;
    file.write_all(bytes).map_err(io)?;
    file.sync_all().map_err(io)?;
    fs::rename(&tmp, path).map_err(io)
}

#[cfg(test)]
#[path = "staging_tests.rs"]
mod tests;
