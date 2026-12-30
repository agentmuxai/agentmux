// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! srv's informational `[AgentMux]` notes wait for the agent's next turn
//! instead of starting one. A note sent as input is a turn of its own: when
//! MuxBus and the model API went down together, every agent spent minutes
//! retrying a turn for a note that asked nothing of it, and the user's own
//! messages queued behind those turns.
//!
//! A held note goes with the next message the agent's pane is given by
//! anything else (the user's input, a jekt, a broadcast, a scheduled prompt),
//! after that message's own text ([`attach`], taken by
//! `blockcontroller::deliver_agent_message_from` and
//! `agent_handlers::run_agent_turn_joining`). A pane holds one note per key,
//! a newer one replacing the older, and at most [`MAX_PER_PANE`]. A terminal
//! agent typed into by keystrokes is never given held notes.
//!
//! A note the agent must get now (a worker's report to its leader, the answer
//! to its own request) goes through `Handler::deliver_system_note` instead.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard};

use super::handler::{Handler, ReactiveHandler, TargetResolution};

/// Notes one pane holds at most; the oldest goes first.
pub const MAX_PER_PANE: usize = 8;
/// Panes with held notes at most; the one held for longest goes first (its
/// pane is most likely closed).
pub const MAX_PANES: usize = 512;
/// How long a note taken for a message that has not gone counts as on its way. Past it the message is taken to be lost
/// (its queue went with the agent's process), and the note may be held again.
const OUT_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);

/// Between a message and the notes that go with it.
pub(crate) const SEPARATOR: &str = "\n\n";

/// Notes for agents that are not running, by agent id, until one registers again. Bounded as the panes' notes are.
static WAITING: LazyLock<Mutex<HeldNotes>> = LazyLock::new(Default::default);

fn waiting() -> MutexGuard<'static, HeldNotes> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The notes that waited for the agent `uid`, now registered at `block_id`.
pub(super) fn adopt_waiting(uid: &str, block_id: &str) {
    let Some(pane) = waiting().panes.remove(uid) else { return };
    let mut held = held();
    pane.notes.iter().for_each(|(key, text)| held.hold(block_id, key, text));
}

/// Held notes, per pane (block id): `(key, text)`, oldest first.
#[derive(Debug, Default)]
pub struct HeldNotes {
    panes: HashMap<String, Pane>,
    clock: u64,
}

#[derive(Debug, Default)]
struct Pane {
    notes: Vec<(String, String)>,
    /// Keys invalidated since they were last held. A note can be out of the
    /// set while a message carries it (it is taken on attach); if that message
    /// is later dropped, [`HeldNotes::put_back`] must not resurrect a note its
    /// own invalidation (`forget_key`/`replace`) has since removed.
    forgotten: HashSet<String>,
    /// Keys taken for a message that has not gone yet, and when.
    out: HashMap<String, std::time::Instant>,
    touched: u64,
}

impl HeldNotes {
    fn pane(&mut self, block_id: &str) -> &mut Pane {
        self.clock += 1;
        if !self.panes.contains_key(block_id) && self.panes.len() >= MAX_PANES {
            if let Some(oldest) = self.panes.iter().min_by_key(|(_, p)| p.touched).map(|(b, _)| b.clone()) {
                self.panes.remove(&oldest);
            }
        }
        let pane = self.panes.entry(block_id.to_string()).or_default();
        pane.touched = self.clock;
        pane
    }

    /// Hold `text` for `block_id` under `key`, replacing a note held under it.
    pub fn hold(&mut self, block_id: &str, key: &str, text: &str) {
        let text = super::sanitize::with_system_note_marker(text);
        let pane = self.pane(block_id);
        pane.notes.retain(|(k, _)| k != key);
        // A fresh note under this key supersedes any earlier invalidation.
        pane.forgotten.remove(key);
        pane.notes.push((key.to_string(), text.into_owned()));
        if pane.notes.len() > MAX_PER_PANE {
            pane.notes.remove(0);
        }
    }

    /// Hold `text` under `key` in place of the note held under `old_key`.
    /// `false`, holding nothing, when no note is held under `old_key`.
    pub fn replace(&mut self, block_id: &str, old_key: &str, key: &str, text: &str) -> bool {
        let pane = self.pane(block_id);
        let before = pane.notes.len();
        pane.notes.retain(|(k, _)| k != old_key);
        // Even when the old note is out with a queued message, its key is now
        // invalidated and must not come back if that message is dropped (#3894
        // follow-up).
        pane.forgotten.insert(old_key.to_string());
        let replaced = pane.notes.len() != before;
        if replaced {
            self.hold(block_id, key, text);
        }
        replaced
    }

    /// Drop the note held for `block_id` under `key`, if any.
    pub fn forget_key(&mut self, block_id: &str, key: &str) {
        let pane = self.pane(block_id);
        pane.notes.retain(|(k, _)| k != key);
        // Recorded even when nothing is held: the note may be out with a
        // message that is waiting, and must not return if that message is
        // dropped (#3894 follow-up).
        pane.forgotten.insert(key.to_string());
    }

    /// Whether a note is held for `block_id` under `key`.
    pub fn holds(&self, block_id: &str, key: &str) -> bool {
        self.panes.get(block_id).is_some_and(|p| p.notes.iter().any(|(k, _)| k == key))
    }

    /// Every note held for `block_id`, oldest first; none are held after. The
    /// pane stays, with the keys invalidated while a message carries its
    /// notes, so a later [`Self::put_back`] still sees them (#3894 follow-up).
    pub fn take(&mut self, block_id: &str) -> Vec<(String, String)> {
        let Some(pane) = self.panes.get_mut(block_id) else { return Vec::new() };
        let now = std::time::Instant::now();
        pane.out.extend(pane.notes.iter().map(|(k, _)| (k.clone(), now)));
        std::mem::take(&mut pane.notes)
    }

    /// The note taken under `key` went with its message.
    fn sent(&mut self, block_id: &str, key: &str) {
        if let Some(pane) = self.panes.get_mut(block_id) {
            pane.out.remove(key);
        }
    }

    /// Whether nothing is to be done to hold `text` under `key`: that text is already held, or the note under `key` is out
    /// with a message that has not gone yet (holding another now would give the agent the same words twice).
    fn waits_as(&self, block_id: &str, key: &str, text: &str) -> bool {
        self.panes.get(block_id).is_some_and(|p| {
            p.notes.iter().any(|(k, t)| k == key && t == text) || p.out.get(key).is_some_and(|at| at.elapsed() < OUT_LIMIT)
        })
    }

    /// `notes`, taken for a message that didn't go, are held again ahead of
    /// any held since, except where a newer note took their key.
    pub fn put_back(&mut self, block_id: &str, notes: Vec<(String, String)>) {
        if notes.is_empty() {
            return;
        }
        let pane = self.pane(block_id);
        for (key, _) in &notes {
            pane.out.remove(key);
        }
        // Not a note its own invalidation removed while the message waited
        // (#3894 follow-up), and not one a newer note has since taken.
        let mut all: Vec<(String, String)> = notes
            .into_iter()
            .filter(|(k, _)| !pane.forgotten.contains(k) && !pane.notes.iter().any(|(newer, _)| newer == k))
            .collect();
        all.append(&mut pane.notes);
        let excess = all.len().saturating_sub(MAX_PER_PANE);
        pane.notes = all.split_off(excess);
    }
}

static HELD: LazyLock<Mutex<HeldNotes>> = LazyLock::new(Default::default);

type BeforeTake = Box<dyn Fn(&str) + Send + Sync>;
static BEFORE_TAKE: std::sync::OnceLock<BeforeTake> = std::sync::OnceLock::new();

/// Run for a pane each time its notes are about to be taken for a message, so that a note which is due only now (the
/// factory rules) goes with that message. The first one set stays. It may ask the pane's controller for its status, so
/// no caller of [`attach`] may hold that controller's lock: one that does uses [`before_take`] and [`attach_under_lock`].
pub fn set_before_take(run: impl Fn(&str) + Send + Sync + 'static) {
    let _ = BEFORE_TAKE.set(Box::new(run));
}

fn held() -> MutexGuard<'static, HeldNotes> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Hold `text` for the pane `block_id` under `key`, replacing a note held
/// under it. For a caller that already knows the pane; an agent's name or
/// UID goes through [`ReactiveHandler::hold_system_note`].
pub fn hold(block_id: &str, key: &str, text: &str) {
    held().hold(block_id, key, text);
}

/// Notes that went on a message srv then dropped (a deferred jekt that
/// expired before the process could take it): hold them again for the agent's
/// next message, under their original keys. They are not the jekt's to lose —
/// a `[AgentMux]` note about the app's own state outlives the sender's
/// deadline (#3894) — and the keys are what a later `replace` or `forget_key`
/// for the same note acts on, so a restored note can still be superseded.
pub fn put_back(block_id: &str, notes: Vec<(String, String)>) {
    held().put_back(block_id, notes);
}

/// Drop the note held for `block_id` under `key`, if any (it went stale).
pub fn forget_key(block_id: &str, key: &str) {
    held().forget_key(block_id, key);
}

/// Whether a note is held for `block_id` under `key` (a caller that has just held one, or a test).
pub fn holds(block_id: &str, key: &str) -> bool {
    held().holds(block_id, key)
}

type WhenDelivered = Box<dyn FnOnce() + Send>;

/// What waits for a note to reach its agent, by pane and key. A note that never does (dropped for a newer one, or gone with a restart)
/// leaves its entry unrun.
static WHEN_DELIVERED: LazyLock<Mutex<HashMap<(String, String), (String, WhenDelivered)>>> = LazyLock::new(Default::default);

/// Run `then` once the note `text` for `block_id` under `key` has gone to the agent. A later call for the same note takes this one's place.
pub fn when_delivered(block_id: &str, key: &str, text: &str, then: impl FnOnce() + Send + 'static) {
    let waiting: (String, WhenDelivered) = (super::sanitize::with_system_note_marker(text).into_owned(), Box::new(then));
    WHEN_DELIVERED.lock().unwrap_or_else(|e| e.into_inner()).insert((block_id.to_string(), key.to_string()), waiting);
}

/// The note `text` for `block_id` under `key` has gone to the agent: held and taken by a message ([`Attached::delivered`]), or joined to a
/// turn. What waits for a newer note under that key still waits.
pub fn note_delivered(block_id: &str, key: &str, text: &str) {
    held().sent(block_id, key);
    let waiting = {
        let mut all = WHEN_DELIVERED.lock().unwrap_or_else(|e| e.into_inner());
        let at = (block_id.to_string(), key.to_string());
        let went = super::sanitize::with_system_note_marker(text);
        if all.get(&at).is_some_and(|(waited, _)| *waited == *went) { all.remove(&at) } else { None }
    };
    if let Some((_, then)) = waiting {
        then();
    }
}

/// `prompt` was written to the agent in `block_id`: what waits for the notes in it runs. For a controller that queues messages as
/// text, without the keys of the notes they carry.
pub fn written_in(block_id: &str, prompt: &str) {
    // Words reached the agent: what waited after a failed try goes.
    super::start_wait::end(block_id);
    let written: Vec<(String, String)> = {
        let waiting = WHEN_DELIVERED.lock().unwrap_or_else(|e| e.into_inner());
        let here = waiting.iter().filter(|((block, _), (text, _))| block == block_id && prompt.contains(text.as_str()));
        here.map(|((_, key), (text, _))| (key.clone(), text.clone())).collect()
    };
    for (key, text) in written {
        note_delivered(block_id, &key, &text);
    }
}

/// [`written_in`] for a controller that kept a queued message's notes beside its words.
pub fn written_with(block_id: &str, notes: &[String]) {
    if !notes.is_empty() {
        written_in(block_id, &notes.join("\n"));
    }
}

/// `message`, then the notes held for its pane, one per line.
pub fn with_notes(message: &str, notes: &[(String, String)]) -> String {
    if notes.is_empty() {
        return message.to_string();
    }
    let notes = notes.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>().join("\n");
    if message.trim().is_empty() { notes } else { format!("{message}{SEPARATOR}{notes}") }
}

/// What a person wrote in a message that may carry held notes: the text
/// before notes srv attached to it ([`AttachedLog`]). Text that only looks
/// like attached notes, a pasted note say, is kept.
pub fn strip_attached(text: &str) -> &str {
    let mut log = ATTACHED.lock().unwrap_or_else(|e| e.into_inner());
    strip_logged(text, &mut log)
}

fn strip_logged<'a>(text: &'a str, log: &mut AttachedLog) -> &'a str {
    // What srv attaches starts with its own note marker or, for a bulletin, the bulletin's.
    let note = format!("{SEPARATOR}{} ", crate::muxbus::delivery_status::notes::NOTE_MARKER);
    let bulletin = format!("{SEPARATOR}[BULLETIN:");
    let mut starts: Vec<usize> = text.match_indices(&note).chain(text.match_indices(&bulletin)).map(|(at, _)| at).collect();
    starts.sort_unstable();
    starts.into_iter().find(|&at| log.contains(&text[at..])).map_or(text, |at| &text[..at])
}

/// The exact text srv appended to messages that went (the separator and the
/// notes), as hashes, so input history takes off exactly that and never
/// what a person wrote ([`strip_attached`]). Kept in the channel folder, one
/// hash a line: history is read from past conversations, across restarts.
#[derive(Debug, Default)]
struct AttachedLog {
    path: Option<PathBuf>,
    /// Read from `path` on first use.
    hashes: Option<(VecDeque<String>, HashSet<String>)>,
}

/// The file [`AttachedLog`] is kept in.
const ATTACHED_FILE: &str = "held-notes-attached.txt";
/// Hashes [`AttachedLog`] keeps; the file is cut back to this many once it
/// holds twice as many.
const ATTACHED_KEPT: usize = 2000;

fn suffix_hash(suffix: &str) -> String {
    use sha2::Digest;
    hex::encode(&sha2::Sha256::digest(suffix.as_bytes())[..16])
}

impl AttachedLog {
    fn loaded(&mut self) -> &mut (VecDeque<String>, HashSet<String>) {
        let path = self.path.clone();
        self.hashes.get_or_insert_with(|| {
            let lines: Vec<String> = path
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|t| t.lines().map(str::to_string).collect())
                .unwrap_or_default();
            let order: VecDeque<String> = lines.into_iter().rev().take(ATTACHED_KEPT).rev().collect();
            let set = order.iter().cloned().collect();
            (order, set)
        })
    }

    fn contains(&mut self, suffix: &str) -> bool {
        self.loaded().1.contains(&suffix_hash(suffix))
    }

    fn record(&mut self, suffix: &str) {
        let hash = suffix_hash(suffix);
        let (order, set) = self.loaded();
        if !set.insert(hash.clone()) {
            return;
        }
        order.push_back(hash.clone());
        let mut rewrite = false;
        if order.len() > ATTACHED_KEPT {
            if let Some(old) = order.pop_front() {
                set.remove(&old);
            }
            rewrite = true;
        }
        let Some(path) = &self.path else { return };
        let written = if rewrite && std::fs::metadata(path).is_ok_and(|m| m.len() > (ATTACHED_KEPT as u64) * 2 * 33) {
            let all: String = self.hashes.iter().flat_map(|(o, _)| o.iter()).map(|h| format!("{h}\n")).collect();
            std::fs::write(path, all)
        } else {
            std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| writeln!(f, "{hash}"))
        };
        if let Err(e) = written {
            tracing::warn!(path = %path.display(), error = %e, "held notes: couldn't record attached notes");
        }
    }
}

static ATTACHED: LazyLock<Mutex<AttachedLog>> = LazyLock::new(|| {
    let path = if cfg!(any(test, feature = "test-support")) {
        None
    } else {
        agentmux_common::DataPaths::from_env().map(|p| p.instance_dir.join(ATTACHED_FILE))
    };
    Mutex::new(AttachedLog { path, hashes: None })
});

/// The notes taken for one message: held again when this is dropped, unless
/// the message went ([`Attached::delivered`]).
#[must_use = "call `delivered` once the message has gone, or the notes are held again"]
pub struct Attached {
    block_id: String,
    notes: Vec<(String, String)>,
    /// What was appended to the message's own text, if it had any.
    suffix: Option<String>,
}

impl Attached {
    /// The texts of the notes taken for the message, oldest first.
    pub fn note_texts(&self) -> Vec<String> {
        self.notes.iter().map(|(_, text)| text.clone()).collect()
    }

    /// The notes taken for the message with their original keys, so a message
    /// that is dropped can put them back exactly as they were (the keys are
    /// what [`HeldNotes::replace`] and [`HeldNotes::forget_key`] act on).
    pub fn keyed_notes(&self) -> Vec<(String, String)> {
        self.notes.clone()
    }

    /// The message carrying the notes went to the agent.
    pub fn delivered(self) {
        for (key, text) in &self.notes {
            note_delivered(&self.block_id, key, text);
        }
        self.queued();
    }

    /// The message carrying the notes was taken to be written later: they go with it, and what waits for their delivery runs when
    /// it is written ([`note_delivered`]).
    pub fn queued(mut self) {
        if !self.notes.is_empty() {
            let keys = self.notes.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>().join(", ");
            let tokens = crate::backend::context_reading::tokens_now(&self.block_id);
            tracing::info!(block_id = %self.block_id, notes = %keys, tokens, "held notes: went to the agent with a message");
        }
        self.notes.clear();
        if let Some(suffix) = self.suffix.take() {
            ATTACHED.lock().unwrap_or_else(|e| e.into_inner()).record(&suffix);
        }
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        if !self.notes.is_empty() {
            held().put_back(&self.block_id, std::mem::take(&mut self.notes));
        }
    }
}

/// [`attach`], except that a slash command goes as written: a note after it would become part of it, and Codex compacts
/// only on exactly `/compact`. The notes wait for the next message.
pub fn attach_unless_command(block_id: &str, message: &str) -> (String, Attached) {
    if message.trim_start().starts_with('/') {
        return (message.to_string(), Attached { block_id: block_id.to_string(), notes: Vec::new(), suffix: None });
    }
    attach(block_id, message)
}

/// `message` with the notes held for `block_id` after it, and the guard that
/// holds them again if the message doesn't go.
///
/// A command the CLI runs carries none, and they stay held for the next
/// message: after it they would be read as its arguments, and Codex compacts
/// only on exactly `/compact`
/// (SPEC_AGENT_SELF_COMPACTION_2026_10_23.md §3.3).
pub fn attach(block_id: &str, message: &str) -> (String, Attached) {
    before_take(block_id);
    attach_under_lock(block_id, message)
}

/// Run what [`set_before_take`] set for the pane: for a caller of [`attach_under_lock`], before it locks.
pub fn before_take(block_id: &str) {
    if let Some(run) = BEFORE_TAKE.get() {
        run(block_id);
    }
}

/// [`attach`] without [`before_take`], which the caller has run before taking its controller's lock.
pub fn attach_under_lock(block_id: &str, message: &str) -> (String, Attached) {
    if crate::backend::message_origin::is_cli_command(message) {
        return (message.to_string(), Attached { block_id: block_id.to_string(), notes: Vec::new(), suffix: None });
    }
    let notes = held().take(block_id);
    let full = with_notes(message, &notes);
    let suffix = (!notes.is_empty() && !message.trim().is_empty()).then(|| full[message.len()..].to_string());
    (full, Attached { block_id: block_id.to_string(), notes, suffix })
}

impl Handler {
    /// The block a system note for `target_agent` goes to.
    pub(super) fn note_target(&mut self, target_agent: &str) -> Result<String, String> {
        match self.resolve_target(target_agent) {
            TargetResolution::Uid(b) | TargetResolution::Name(b) | TargetResolution::FormerSlug { block: b, .. } => Ok(b),
            TargetResolution::Ambiguous(candidates) => {
                Err(format!("ambiguous agent name: '{target_agent}' is held by {} live agents", candidates.len()))
            }
            TargetResolution::NotFound => Err(format!("agent not found: {target_agent}")),
        }
    }

    /// Deliver one of srv's own `[AgentMux]` system notes to `target_agent`
    /// now, which starts a turn if none is running; an informational note
    /// waits for the next one instead (`held_notes`). Not a jekt: no marker
    /// block, tier or trust label, because nothing but srv wrote the text,
    /// and no jekt or forwarded text can carry the marker
    /// (`sanitize::neutralize_markers`).
    /// Routed like a jekt: the controller's structured channel, else
    /// keystrokes. Audited as `system_note` from `agentmux`.
    pub fn deliver_system_note(&mut self, target_agent: &str, text: &str) -> Result<(), String> {
        self.system_note(target_agent, text).map(|_| ())
    }

    /// [`Self::deliver_system_note`], saying whether the note is written to the agent now (`true`) or its process holds it,
    /// in memory, for when it can take it (`false`).
    fn system_note(&mut self, target_agent: &str, text: &str) -> Result<bool, String> {
        let block_id = self.note_target(target_agent)?;
        let result = self.send_to_block(&block_id, text);
        let request_id = uuid::Uuid::new_v4().to_string();
        self.log_audit(
            Some("agentmux"),
            target_agent,
            &block_id,
            text,
            result.is_ok(),
            result.as_ref().err().map(String::as_str),
            &request_id,
            Some("system_note"),
            None,
        );
        result
    }

    fn audit_note(&mut self, target_agent: &str, block_id: &str, text: &str, outcome: &str) {
        let request_id = uuid::Uuid::new_v4().to_string();
        self.log_audit(Some("agentmux"), target_agent, block_id, text, true, None, &request_id, Some(outcome), None);
    }
}

impl ReactiveHandler {
    /// Hold srv's own note `text` for `target_agent`'s next turn, under `key`
    /// (a note held under it is replaced). Never input of its own: see the
    /// module doc. Audited as `system_note_held` from `agentmux`.
    pub fn hold_system_note(&self, target_agent: &str, key: &str, text: &str) -> Result<(), String> {
        let mut handler = self.inner.lock();
        let block_id = handler.note_target(target_agent)?;
        held().hold(&block_id, key, text);
        handler.audit_note(target_agent, &block_id, text, "system_note_held");
        Ok(())
    }

    /// [`Self::hold_system_note`] for the agent whose id is `uid`, running or not: for one that is not, the note waits
    /// until it registers.
    pub fn hold_system_note_for_agent(&self, uid: &str, key: &str, text: &str) {
        // Under the handler's lock, so a registration can't come between the look and the hold.
        let mut handler = self.inner.lock();
        match handler.note_target(uid) {
            Ok(block_id) => {
                held().hold(&block_id, key, text);
                handler.audit_note(uid, &block_id, text, "system_note_held");
            }
            Err(_) => waiting().hold(uid, key, text),
        }
    }

    /// [`Self::hold_system_note`], and run `then` once the note has gone to the agent: a note that only waits can be lost
    /// with a restart, or pushed out by newer ones. The caller asks again until `then` has run; nothing changes while
    /// [`HeldNotes::waits_as`] says the note is already waiting or on its way.
    pub fn hold_system_note_until_sent(&self, target_agent: &str, key: &str, text: &str, then: impl FnOnce() + Send + 'static) -> Result<(), String> {
        let text = super::sanitize::with_system_note_marker(text);
        let mut handler = self.inner.lock();
        let block_id = handler.note_target(target_agent)?;
        {
            let mut held = held();
            if held.waits_as(&block_id, key, &text) {
                return Ok(());
            }
            // Registered before the note can be taken.
            when_delivered(&block_id, key, &text, then);
            held.hold(&block_id, key, &text);
        }
        handler.audit_note(target_agent, &block_id, &text, "system_note_held");
        Ok(())
    }

    /// [`Self::hold_system_note`] in place of the note held under `old_key`;
    /// `Ok(false)`, holding nothing, when none is held under it any more.
    pub fn replace_held_system_note(&self, target_agent: &str, old_key: &str, key: &str, text: &str) -> Result<bool, String> {
        let mut handler = self.inner.lock();
        let block_id = handler.note_target(target_agent)?;
        let replaced = held().replace(&block_id, old_key, key, text);
        if replaced {
            handler.audit_note(target_agent, &block_id, text, "system_note_held");
        }
        Ok(replaced)
    }

    /// Audit a note `block_id` was given without this handler
    /// (`blockcontroller::system_note_into_turn_or_hold`): as `system_note`
    /// when it joined the running turn, else as `system_note_held`.
    pub fn audit_system_note(&self, target_agent: &str, block_id: &str, text: &str, joined: bool) {
        let outcome = if joined { "system_note" } else { "system_note_held" };
        self.inner.lock().audit_note(target_agent, block_id, text, outcome);
    }

    /// [`Self::deliver_system_note`], saying whether it was written to the agent (`true`) or only queued for it (`false`).
    pub fn tell_system_note(&self, target_agent: &str, text: &str) -> Result<bool, String> {
        self.inner.lock().system_note(target_agent, &super::sanitize::with_system_note_marker(text))
    }

    /// Whether a note is held for `target_agent` under `key`.
    pub fn holds_system_note(&self, target_agent: &str, key: &str) -> bool {
        let block_id = self.inner.lock().note_target(target_agent);
        block_id.is_ok_and(|b| held().holds(&b, key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::reactive::types::SenderDelivery;
    use std::sync::Arc;

    #[test]
    fn a_command_the_cli_runs_carries_no_notes_and_they_stay_held() {
        let b = format!("hn-{}", uuid::Uuid::new_v4());
        hold(&b, "compact-hint", "[AgentMux] Your context is 512K");
        // Whoever sends it, the person or AgentMux.
        for message in ["/compact", "/compact keep: PR #5401", "/context"] {
            let (sent, guard) = attach(&b, message);
            assert_eq!(sent, message, "Codex compacts only on exactly /compact");
            guard.delivered();
            assert!(held().holds(&b, "compact-hint"), "kept for the next turn");
        }
        let (sent, guard) = attach(&b, "hello");
        assert!(sent.contains("[AgentMux] Your context is 512K"));
        guard.delivered();
    }

    #[test]
    fn a_stale_note_can_be_dropped_by_its_key() {
        let b = format!("hn-{}", uuid::Uuid::new_v4());
        hold(&b, "compact-hint", "old size");
        hold(&b, "other", "keep me");
        forget_key(&b, "compact-hint");
        assert!(!held().holds(&b, "compact-hint") && held().holds(&b, "other"));
        let _ = held().take(&b);
    }

    fn texts(notes: &[(String, String)]) -> Vec<&str> {
        notes.iter().map(|(_, t)| t.as_str()).collect()
    }

    #[test]
    fn a_note_is_held_once_per_key_the_newer_replacing_the_older() {
        let mut h = HeldNotes::default();
        h.hold("b", "paused", "[AgentMux] paused since 03:12");
        h.hold("b", "other", "[AgentMux] other");
        h.hold("b", "paused", "[AgentMux] paused since 03:12");
        assert_eq!(texts(&h.take("b")), ["[AgentMux] other", "[AgentMux] paused since 03:12"], "no duplicate");
        assert!(h.take("b").is_empty(), "taken once");
    }

    #[test]
    fn a_replacement_needs_the_note_it_replaces_still_held() {
        let mut h = HeldNotes::default();
        assert!(!h.replace("b", "paused", "outage", "x"));
        assert!(h.take("b").is_empty(), "nothing held in its place");
        h.hold("b", "paused", "[AgentMux] paused");
        assert!(h.holds("b", "paused"));
        assert!(h.replace("b", "paused", "outage", "[AgentMux] were paused"));
        assert!(!h.holds("b", "paused"));
        assert_eq!(texts(&h.take("b")), ["[AgentMux] were paused"]);
    }

    /// #3894 follow-up: while a message waits (the controller's deferred
    /// queue), the notes it took are out of the held set; an invalidation in
    /// that window must still reach them, so a dropped message cannot restore
    /// a note that has been superseded.
    #[test]
    fn a_note_invalidated_while_a_message_waits_is_not_put_back() {
        let mut h = HeldNotes::default();
        h.hold("b", "paused", "[AgentMux] cloud delivery paused");
        let waiting = h.take("b");
        h.forget_key("b", "paused");
        h.put_back("b", waiting);
        assert!(!h.holds("b", "paused"), "the invalidation wins over the dropped message");
    }

    #[test]
    fn a_note_replaced_while_a_message_waits_is_not_put_back() {
        let mut h = HeldNotes::default();
        h.hold("b", "paused", "[AgentMux] cloud delivery paused");
        let waiting = h.take("b");
        assert!(!h.replace("b", "paused", "outage", "[AgentMux] still paused"), "nothing held to replace");
        h.hold("b", "resumed", "[AgentMux] resumed");
        h.put_back("b", waiting);
        assert_eq!(texts(&h.take("b")), ["[AgentMux] resumed"]);
    }

    /// A second message taking the same pane must not clear the invalidation
    /// the first one's wait recorded.
    #[test]
    fn an_invalidation_survives_a_later_take_of_the_same_pane() {
        let mut h = HeldNotes::default();
        h.hold("b", "paused", "[AgentMux] paused");
        let first = h.take("b");
        h.forget_key("b", "paused");
        assert!(h.take("b").is_empty(), "the second message takes nothing");
        h.put_back("b", first);
        assert!(!h.holds("b", "paused"), "the invalidation still wins");
    }

    /// A dropped message's note still comes back when nothing invalidated it.
    #[test]
    fn a_note_untouched_while_the_message_waited_is_put_back() {
        let mut h = HeldNotes::default();
        h.hold("b", "other", "[AgentMux] other");
        let waiting = h.take("b");
        h.put_back("b", waiting);
        assert!(h.holds("b", "other"));
    }

    #[test]
    fn the_queue_is_bounded_per_pane_and_in_panes() {
        let mut h = HeldNotes::default();
        for i in 0..MAX_PER_PANE + 3 {
            h.hold("b", &format!("k{i}"), &format!("[AgentMux] n{i}"));
        }
        let notes = h.take("b");
        assert_eq!(notes.len(), MAX_PER_PANE);
        assert_eq!(notes[0].1, "[AgentMux] n3", "the oldest went first");
        for i in 0..MAX_PANES + 1 {
            h.hold(&format!("pane{i}"), "k", "n");
        }
        assert_eq!(h.panes.len(), MAX_PANES);
        assert!(!h.holds("pane0", "k"), "the pane held for longest went");
        assert!(h.holds(&format!("pane{MAX_PANES}"), "k"));
    }

    #[test]
    fn notes_put_back_go_ahead_of_newer_ones_unless_a_newer_one_took_their_key() {
        let mut h = HeldNotes::default();
        h.hold("b", "a", "old a");
        h.hold("b", "c", "c");
        let taken = h.take("b");
        h.hold("b", "a", "new a");
        h.put_back("b", taken);
        assert_eq!(texts(&h.take("b")), ["[AgentMux] c", "[AgentMux] new a"]);
    }

    #[test]
    fn held_notes_follow_the_message_and_never_lead_it() {
        let notes = vec![("k".to_string(), "[AgentMux] one".to_string()), ("j".to_string(), "[AgentMux] two".to_string())];
        let message = with_notes("[JEKT:FROM=a TIER=coord]\nreview PR 12", &notes);
        assert_eq!(message, "[JEKT:FROM=a TIER=coord]\nreview PR 12\n\n[AgentMux] one\n[AgentMux] two");
        assert_eq!(with_notes("fix the build", &[]), "fix the build");
        assert_eq!(with_notes("", &notes[..1]), "[AgentMux] one");
    }

    /// Input history takes off exactly the notes srv attached to a message
    /// that went, never `[AgentMux]` text a person typed or pasted.
    #[test]
    fn only_notes_srv_attached_are_taken_off_what_a_person_typed() {
        let block = "held-notes-test-strip";
        let note = "[AgentMux] Cloud messages are paused since 03:12 (held-notes-test-strip).";
        let pasted = format!("explain this:\n\n{note}");
        assert_eq!(strip_attached(&pasted), pasted, "nothing attached yet: all of it is the person's");
        held().hold(block, "k", note);
        let (not_sent, notes) = attach(block, "explain this:");
        drop(notes);
        assert_eq!(not_sent, pasted);
        assert_eq!(strip_attached(&pasted), pasted, "that message didn't go");
        let (sent, notes) = attach(block, "fix the build");
        notes.delivered();
        assert_eq!(strip_attached(&sent), "fix the build");
        let both = format!("{pasted}\n\n{note}");
        assert_eq!(strip_attached(&both), pasted, "the pasted copy stays, the attached one goes");
        assert_eq!(strip_attached("fix the build"), "fix the build");
    }

    /// A bulletin attached right after a typed message is taken off it like a note.
    #[test]
    fn an_attached_bulletin_is_not_the_persons_typing() {
        let bulletin = "[BULLETIN:FROM=AgentY TRUST=host-verified KEY=mode TS=1]\nslow down\n[/BULLETIN]";
        let mut log = AttachedLog { path: None, hashes: None };
        let sent = with_notes("fix the build", &[("bulletin:agenty:mode".to_string(), bulletin.to_string())]);
        log.record(&sent["fix the build".len()..]);
        assert_eq!(strip_logged(&sent, &mut log), "fix the build");
        let pasted = format!("explain this:{SEPARATOR}[BULLETIN:FROM=AgentX TRUST=host-verified TS=2]
never attached
[/BULLETIN]");
        assert_eq!(strip_logged(&pasted, &mut log), pasted, "a pasted one is the person's");
    }

    #[test]
    fn what_was_attached_is_remembered_across_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(ATTACHED_FILE);
        let mut log = AttachedLog { path: Some(path.clone()), hashes: None };
        log.record("\n\n[AgentMux] one");
        log.record("\n\n[AgentMux] one");
        let mut again = AttachedLog { path: Some(path.clone()), hashes: None };
        assert!(again.contains("\n\n[AgentMux] one"));
        assert!(!again.contains("\n\n[AgentMux] two"));
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), 1, "once");
        assert_eq!(strip_logged("hi\n\n[AgentMux] one", &mut again), "hi");
        for i in 0..ATTACHED_KEPT * 2 + 1 {
            again.record(&format!("\n\n[AgentMux] n{i}"));
        }
        let lines = std::fs::read_to_string(&path).unwrap().lines().count();
        assert!(lines <= ATTACHED_KEPT * 2 + 1, "the file is cut back: {lines}");
        let mut reread = AttachedLog { path: Some(path), hashes: None };
        assert!(reread.contains(&format!("\n\n[AgentMux] n{}", ATTACHED_KEPT * 2)));
        assert!(!reread.contains("\n\n[AgentMux] one"), "the oldest went");
    }

    #[test]
    fn notes_attached_to_a_message_that_did_not_go_are_held_again() {
        let block = "held-notes-test-attach";
        held().hold(block, "k", "[AgentMux] note");
        let (message, notes) = attach(block, "hi");
        assert_eq!(message, "hi\n\n[AgentMux] note");
        assert!(!held().holds(block, "k"), "taken while the message is on its way");
        drop(notes);
        assert!(held().holds(block, "k"), "held again: the message didn't go");
        let (_, notes) = attach(block, "hi again");
        notes.delivered();
        assert!(held().take(block).is_empty(), "gone with the message");
        let (message, notes) = attach(block, "nothing held");
        assert_eq!(message, "nothing held");
        notes.delivered();
    }

    /// A held note is never input: no structured message and no keystrokes
    /// reach the agent, so it starts no turn. It goes with the next message.
    #[test]
    fn holding_a_note_sends_the_agent_nothing() {
        let sent = Arc::new(Mutex::new(0usize));
        let handler = ReactiveHandler::new();
        let (s1, s2) = (sent.clone(), sent.clone());
        handler.set_message_sender(Arc::new(move |_: &str, _: &str, _: &[serde_json::Value], _origin: &crate::backend::message_origin::MessageOrigin, _expires_at_ms: Option<i64>| {
            *s1.lock().unwrap() += 1;
            Ok(SenderDelivery::Delivered)
        }));
        handler.set_input_sender(Arc::new(move |_: &str, _: &[u8]| {
            *s2.lock().unwrap() += 1;
            Ok(())
        }));
        let block = "held-notes-test-handler";
        handler.register_agent("noteagent", block, None).unwrap();
        let note = "[AgentMux] Cloud messages are paused since 14:22 (MuxBus needs a sign-in).";
        handler.hold_system_note("NoteAgent", "muxbus:paused", note).unwrap();
        assert_eq!(*sent.lock().unwrap(), 0, "nothing was sent");
        assert!(handler.holds_system_note("noteagent", "muxbus:paused"));
        assert_eq!(handler.get_audit_log(1)[0].outcome.as_deref(), Some("system_note_held"));
        assert!(handler.hold_system_note("nobody", "k", note).unwrap_err().contains("agent not found"));
        assert_eq!(handler.replace_held_system_note("noteagent", "muxbus:paused", "muxbus:outage", "[AgentMux] were"), Ok(true));
        assert_eq!(handler.replace_held_system_note("noteagent", "muxbus:paused", "muxbus:outage", "[AgentMux] x"), Ok(false));
        let (message, notes) = attach(block, "what's next?");
        notes.delivered();
        assert_eq!(message, "what's next?\n\n[AgentMux] were");
    }

    #[test]
    fn an_older_note_going_out_does_not_count_as_the_newer_one() {
        let block = "held-notes-replaced-while-out";
        let seen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        hold(block, "mode", "[AgentMux] older");
        let (_, older) = attach(block, "first");
        // The note is replaced while the message that carries the older text waits to be written.
        let flag = seen.clone();
        when_delivered(block, "mode", "[AgentMux] newer", move || flag.store(true, std::sync::atomic::Ordering::SeqCst));
        hold(block, "mode", "[AgentMux] newer");
        older.delivered();
        assert!(!seen.load(std::sync::atomic::Ordering::SeqCst), "only the older text was written");
        let (message, newer) = attach(block, "second");
        assert_eq!(message, "second\n\n[AgentMux] newer");
        newer.delivered();
        assert!(seen.load(std::sync::atomic::Ordering::SeqCst), "the newer text was written");
    }

    #[test]
    fn a_held_note_without_the_marker_gets_it() {
        let block = "held-notes-marker-test";
        hold(block, "unmarked", "Task #5 can start");
        hold(block, "marked", "[AgentMux] already marked");
        let (message, notes) = attach(block, "go");
        notes.delivered();
        assert_eq!(message, "go\n\n[AgentMux] Task #5 can start\n[AgentMux] already marked");
    }
}
