// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The pairing sessions of this machine and their limits (`SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE` sections 4.1 and 4.2): each session is a
//! small state machine, and the registry holds every open one, the hellos waiting for a person, and what each address has done.
//!
//! No I/O here and no clock: every call is given `now`. The routes (`server::lan_pairing`) carry the messages; this decides what each
//! one does.
//!
//! The limits: at most eight hellos pend, each for two minutes; an address's hellos are answered five a minute; a code lives two minutes,
//! is single use and ends its session on the third wrong try; an address that two sessions failed with is refused for ten minutes. A failed
//! session stays in the list for a while, with its reason, so a failed attempt is never silent.

use std::collections::HashMap;
use std::net::IpAddr;

use serde::Serialize;

use super::code::{self, Nonce, Party};
use crate::backend::storage::wan_identity::pairings::Relation;

/// Hellos waiting for a person at once.
pub const MAX_PENDING: usize = 8;
/// How long a hello waits for the person to press Pair.
pub const PENDING_SECS: i64 = 120;
/// Hellos answered for one address in a minute.
pub const HELLOS_PER_MINUTE: usize = 5;
/// How long a code lives, from the moment it is known.
pub const CODE_SECS: i64 = 120;
/// Wrong codes that end a session.
pub const MAX_WRONG: u8 = 3;
/// Failed sessions with one address that block it.
pub const FAILURES_TO_BLOCK: usize = 2;
/// How long an address is refused after that.
pub const BLOCK_SECS: i64 = 600;
/// How long a session may take, from the code to the last message (the people answer on their own screens).
pub const SESSION_SECS: i64 = 600;
/// How long a failed session stays in the list.
pub const FAILED_KEPT_SECS: i64 = 600;

/// Which side of a pairing this machine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// My person pressed Pair on a listed machine.
    Asking,
    /// Another machine sent a hello.
    Asked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Asking: the hello is sent. Asked: the hello waits for my person.
    Hello,
    /// Asked: Pair pressed, my nonce sent, waiting for the other side's.
    Exchange,
    /// The code is known. Asking: shown, waiting for the other side's answer. Asked: waiting for it to be typed or compared.
    Code,
    /// The code matched: waiting for my person's "my own" or "another person's".
    Relation,
    /// I answered: waiting for the other side's last message.
    Sealing,
    Done,
    Failed,
}

/// How the person on the asked side checks the code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeMode {
    /// The default: the code is typed. A code that has to be read is read, and a "yes" is pressed without looking.
    Type,
    /// "Show it here instead": the same code is shown and the person says whether it is the same.
    Compare,
}

/// The other machine, as its signed messages showed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub install_id: String,
    pub key: [u8; 32],
    pub person_id: String,
    pub name: String,
    pub host: String,
    /// Its sealing key, checked against its install key.
    pub seal_pub: [u8; 32],
    pub seal_pub_b64: String,
    pub seal_sig_b64: String,
    /// Whether it proved, in its hello or accept, that it holds the same account as this machine (`person::account_proof`). Its person id alone
    /// proves nothing: that is announced to the whole network.
    pub same_account: bool,
}

/// Why a call did nothing. `reason` is a sentence the person can read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Two failed sessions with this address.
    Blocked,
    RateLimited,
    Full,
    /// A session with that peer is already open, or this id is in use.
    Busy,
    /// No such session, or the message is not from the peer it belongs to.
    Unknown,
    /// The session is not at the step this call is for.
    OutOfOrder,
    /// The session ended with this reason.
    Ended(String),
    /// A wrong code; the number of tries left.
    Wrong(u8),
}

impl Refusal {
    pub fn reason(&self) -> String {
        match self {
            Refusal::Blocked => "too many pairings with this machine failed: try again in ten minutes".into(),
            Refusal::RateLimited => "this machine is asking to pair too often".into(),
            Refusal::Full => "too many pairing requests are waiting".into(),
            Refusal::Busy => "a pairing with this machine is already open".into(),
            Refusal::Unknown => "there is no such pairing".into(),
            Refusal::OutOfOrder => "that is not the next step of this pairing".into(),
            Refusal::Ended(why) => why.clone(),
            Refusal::Wrong(left) => format!("that is not the code ({left} tries left)"),
        }
    }
}

/// One pairing session.
#[derive(Clone, Debug)]
pub struct Session {
    pub sid: String,
    pub role: Role,
    pub phase: Phase,
    pub peer_install: String,
    pub peer: Option<Peer>,
    pub ip: Option<IpAddr>,
    pub started: i64,
    pub deadline: i64,
    pub mode: CodeMode,
    pub wrong: u8,
    pub my_relation: Option<Relation>,
    pub their_relation: Option<Relation>,
    pub failed: Option<String>,
    /// The name my person gave the other machine, until the pairing is made (never sent).
    pub nickname: String,
    my_id: String,
    proof: String,
    my_nonce: Nonce,
    their_commit: Option<String>,
    code: Option<String>,
    code_until: i64,
}

/// What a session looks like to the person's panels. The code is in it only where the person is meant to read it off this screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub sid: String,
    pub role: Role,
    pub phase: Phase,
    pub install_id: String,
    pub person_id: String,
    pub name: String,
    pub host: String,
    /// The other machine proved it holds this machine's account (see `Peer::same_account`).
    pub same_account: bool,
    pub mode: CodeMode,
    pub code: Option<String>,
    pub tries_left: u8,
    pub my_relation: Option<Relation>,
    pub their_relation: Option<Relation>,
    pub failed: Option<String>,
    pub expires_at: i64,
}

impl Session {
    fn summary(&self) -> Summary {
        let shown = match (self.role, self.phase) {
            (Role::Asking, Phase::Code) => true,
            (Role::Asked, Phase::Code) => self.mode == CodeMode::Compare,
            _ => false,
        };
        let (person_id, name, host) = self.peer.as_ref().map(|p| (p.person_id.clone(), p.name.clone(), p.host.clone())).unwrap_or_default();
        let same_account = self.peer.as_ref().is_some_and(|p| p.same_account);
        Summary {
            sid: self.sid.clone(),
            role: self.role,
            phase: self.phase,
            install_id: self.peer_install.clone(),
            person_id,
            name,
            host,
            same_account,
            mode: self.mode,
            code: if shown { self.code.clone() } else { None },
            tries_left: MAX_WRONG.saturating_sub(self.wrong),
            my_relation: self.my_relation,
            their_relation: self.their_relation,
            failed: self.failed.clone(),
            expires_at: if self.phase == Phase::Code { self.code_until.min(self.deadline) } else { self.deadline },
        }
    }

    fn is_open(&self) -> bool {
        !matches!(self.phase, Phase::Done | Phase::Failed)
    }
}

/// How the reason of a call that never got through to the other machine starts. The panels read it.
pub const UNREACHED: &str = "couldn't reach that machine:";
/// Why a pairing this machine asked for ended when nothing came back. The panels read it.
pub const NO_ANSWER: &str = "no answer within two minutes";

/// Why a session ended when its code was not used in time. The panels read it.
pub const CODE_RAN_OUT: &str = "the code ran out before it was entered";

/// Every session and what each address has done.
#[derive(Default)]
pub struct Registry {
    sessions: HashMap<String, Session>,
    hellos: HashMap<IpAddr, Vec<i64>>,
    failures: HashMap<IpAddr, Vec<i64>>,
    blocked_until: HashMap<IpAddr, i64>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    fn blocked(&self, ip: Option<IpAddr>, now: i64) -> bool {
        ip.and_then(|ip| self.blocked_until.get(&ip)).is_some_and(|until| now < *until)
    }

    /// Whether a session with `install_id` is open (call `sweep` first: a session past its time is open until then).
    pub fn open_with(&self, install_id: &str) -> bool {
        self.sessions.values().any(|s| s.is_open() && s.peer_install == install_id)
    }

    /// Cancel every open session with one of `installs`, or with a machine that announced one of `persons`.
    pub fn cancel_with(&mut self, installs: &[String], persons: &[String], why: &str, now: i64) {
        let theirs = |s: &&Session| installs.contains(&s.peer_install) || s.peer.as_ref().is_some_and(|p| persons.contains(&p.person_id));
        let sids: Vec<String> = self.sessions.values().filter(|s| s.is_open()).filter(theirs).map(|s| s.sid.clone()).collect();
        for sid in sids {
            self.cancel(&sid, why, now);
        }
    }

    /// End `sid` with `why`. A session that failed because the other machine did not show the right nonce or the person did not get the code
    /// right counts against its address (`counts`); one the person cancelled or ignored, or that ran out of time, does not.
    fn fail(&mut self, sid: &str, why: &str, counts: bool, now: i64) -> Refusal {
        if let Some(s) = self.sessions.get_mut(sid) {
            s.phase = Phase::Failed;
            s.failed = Some(why.to_string());
            s.deadline = now + FAILED_KEPT_SECS;
            if counts {
                if let Some(ip) = s.ip {
                    let list = self.failures.entry(ip).or_default();
                    list.retain(|t| now - *t < BLOCK_SECS);
                    list.push(now);
                    if list.len() >= FAILURES_TO_BLOCK {
                        list.clear();
                        self.blocked_until.insert(ip, now + BLOCK_SECS);
                    }
                }
            }
        }
        Refusal::Ended(why.to_string())
    }

    /// Drop what has run out: a hello nobody answered, a session past its time (it fails, with the reason), and failed sessions that were kept long enough.
    pub fn sweep(&mut self, now: i64) {
        let out_of_code = |s: &Session| s.phase == Phase::Code && now >= s.code_until;
        let late: Vec<String> = self.sessions.values().filter(|s| s.is_open() && (now >= s.deadline || out_of_code(s))).map(|s| s.sid.clone()).collect();
        for sid in late {
            let pending = self.sessions.get(&sid).is_some_and(|s| s.role == Role::Asked && s.phase == Phase::Hello);
            if pending {
                self.sessions.remove(&sid);
            } else {
                let why = match self.sessions.get(&sid) {
                    Some(s) if s.role == Role::Asking && s.phase == Phase::Hello => NO_ANSWER,
                    Some(s) if now < s.deadline => CODE_RAN_OUT,
                    _ => "the pairing took too long",
                };
                self.fail(&sid, why, false, now);
            }
        }
        self.sessions.retain(|_, s| !(matches!(s.phase, Phase::Failed | Phase::Done) && now >= s.deadline));
        self.hellos.retain(|_, v| {
            v.retain(|t| now - *t < 60);
            !v.is_empty()
        });
        self.blocked_until.retain(|_, until| now < *until);
    }

    /// Why this side could not connect back to the machine that asked in `sid`, for that machine to hear while it waits. Nothing else about a
    /// session is told to it: an ignored request stays unanswered.
    pub fn unreached(&self, sid: &str, from: &str) -> Option<String> {
        let s = self.sessions.get(sid).filter(|s| s.role == Role::Asked && s.peer_install == from)?;
        s.failed.clone().filter(|why| why.starts_with(UNREACHED))
    }

    /// The sessions, newest first, for the panels.
    pub fn list(&self, now: i64) -> Vec<Summary> {
        let mut all: Vec<&Session> = self.sessions.values().filter(|s| s.phase != Phase::Done || now < s.deadline).collect();
        all.sort_by_key(|s| std::cmp::Reverse(s.started));
        all.into_iter().map(Session::summary).collect()
    }

    pub fn get(&self, sid: &str) -> Option<Summary> {
        self.sessions.get(sid).map(Session::summary)
    }

    /// What this side records once both people answered: the lower of the two answers.
    pub fn relation_of(&self, sid: &str) -> Option<Relation> {
        let s = self.sessions.get(sid)?;
        Some(s.my_relation?.lower(s.their_relation?))
    }

    /// The name my person gave the other machine.
    pub fn set_nickname(&mut self, sid: &str, nickname: &str) {
        if let Some(s) = self.sessions.get_mut(sid) {
            s.nickname = nickname.trim().to_string();
        }
    }

    pub fn nickname_of(&self, sid: &str) -> String {
        self.sessions.get(sid).map(|s| s.nickname.clone()).unwrap_or_default()
    }

    /// The other machine's install id for `sid`, if the session exists.
    pub fn peer_of(&self, sid: &str) -> Option<String> {
        self.sessions.get(sid).map(|s| s.peer_install.clone())
    }

    /// The machine this session is with, once it is known.
    pub fn peer(&self, sid: &str) -> Option<Peer> {
        self.sessions.get(sid)?.peer.clone()
    }

    /// Whether `ip` is refused at the moment.
    pub fn is_blocked(&self, ip: Option<IpAddr>, now: i64) -> bool {
        self.blocked(ip, now)
    }

    // ---- the asking side ----

    /// My person pressed Pair: a session with `peer_install`, and the nonce its hello commits to.
    pub fn ask(&mut self, now: i64, sid: String, peer_install: &str, ip: Option<IpAddr>, nonce: Nonce) -> Result<Nonce, Refusal> {
        self.sweep(now);
        if self.blocked(ip, now) {
            return Err(Refusal::Blocked);
        }
        if self.open_with(peer_install) || self.sessions.contains_key(&sid) {
            return Err(Refusal::Busy);
        }
        self.sessions.insert(sid.clone(), Session {
            sid,
            role: Role::Asking,
            phase: Phase::Hello,
            peer_install: peer_install.to_string(),
            peer: None,
            ip,
            started: now,
            deadline: now + PENDING_SECS,
            mode: CodeMode::Type,
            wrong: 0,
            my_relation: None,
            their_relation: None,
            failed: None,
            nickname: String::new(),
            my_id: String::new(),
            proof: String::new(),
            my_nonce: nonce,
            their_commit: None,
            code: None,
            code_until: 0,
        });
        Ok(nonce)
    }

    /// The other machine's person pressed Pair: its nonce arrived. The code is known now; returns this side's nonce, to reveal.
    pub fn on_accept(&mut self, sid: &str, peer: Peer, theirs: Nonce, me: Party<'_>, now: i64) -> Result<Nonce, Refusal> {
        let s = self.sessions.get_mut(sid).ok_or(Refusal::Unknown)?;
        if s.role != Role::Asking || s.peer_install != peer.install_id {
            return Err(Refusal::Unknown);
        }
        if s.phase != Phase::Hello {
            return Err(if let Some(why) = s.failed.clone() { Refusal::Ended(why) } else { Refusal::OutOfOrder });
        }
        let code = code::code(me, Party { id: &peer.install_id, key: &peer.key }, &s.my_nonce, &theirs);
        s.peer = Some(peer);
        s.code = Some(code);
        s.my_id = me.id.to_string();
        s.code_until = now + CODE_SECS;
        s.deadline = now + SESSION_SECS;
        s.phase = Phase::Code;
        Ok(s.my_nonce)
    }

    /// The asked side's person typed or confirmed the code and answered: its relation arrived while this side shows the code, with the proof that
    /// it took part in the exchange that made it (`code::proof`). An answer without it ends the session.
    pub fn on_their_answer(&mut self, sid: &str, from: &str, relation: Relation, proof: &str, now: i64) -> Result<(), Refusal> {
        let s = self.sessions.get_mut(sid).ok_or(Refusal::Unknown)?;
        if s.role != Role::Asking || s.peer_install != from {
            return Err(Refusal::Unknown);
        }
        if s.phase != Phase::Code || now >= s.code_until {
            return Err(if s.phase == Phase::Code { self.fail(sid, CODE_RAN_OUT, true, now) } else { Refusal::OutOfOrder });
        }
        if !code::proof_ok(s.code.as_deref().unwrap_or_default(), &s.sid, &s.my_id, &s.peer_install, proof) {
            return Err(self.fail(sid, "the other machine's answer did not come from the exchange that made the code", true, now));
        }
        s.their_relation = Some(relation);
        s.phase = Phase::Relation;
        Ok(())
    }

    /// What the asked side sends with its answer, once its person got the code right.
    pub fn proof_of(&self, sid: &str) -> String {
        self.sessions.get(sid).map(|s| s.proof.clone()).unwrap_or_default()
    }

    // ---- the asked side ----

    /// A hello arrived from `ip`: a pending session for my person to answer, within the limits.
    pub fn on_hello(&mut self, now: i64, sid: String, ip: Option<IpAddr>, peer: Peer, commit: String) -> Result<(), Refusal> {
        self.sweep(now);
        if self.blocked(ip, now) {
            return Err(Refusal::Blocked);
        }
        if let Some(ip) = ip {
            let list = self.hellos.entry(ip).or_default();
            list.retain(|t| now - *t < 60);
            if list.len() >= HELLOS_PER_MINUTE {
                return Err(Refusal::RateLimited);
            }
            list.push(now);
        }
        let pending = self.sessions.values().filter(|s| s.role == Role::Asked && s.phase == Phase::Hello).count();
        if pending >= MAX_PENDING {
            return Err(Refusal::Full);
        }
        if self.open_with(&peer.install_id) || self.sessions.contains_key(&sid) {
            return Err(Refusal::Busy);
        }
        self.sessions.insert(sid.clone(), Session {
            sid,
            role: Role::Asked,
            phase: Phase::Hello,
            peer_install: peer.install_id.clone(),
            peer: Some(peer),
            ip,
            started: now,
            deadline: now + PENDING_SECS,
            mode: CodeMode::Type,
            wrong: 0,
            my_relation: None,
            their_relation: None,
            failed: None,
            nickname: String::new(),
            my_id: String::new(),
            proof: String::new(),
            my_nonce: [0; 16],
            their_commit: Some(commit),
            code: None,
            code_until: 0,
        });
        Ok(())
    }

    /// My person pressed Pair on a pending hello: this side's nonce, to send.
    pub fn accept(&mut self, sid: &str, nonce: Nonce, now: i64) -> Result<Nonce, Refusal> {
        let s = self.sessions.get_mut(sid).ok_or(Refusal::Unknown)?;
        if s.role != Role::Asked || s.phase != Phase::Hello {
            return Err(Refusal::OutOfOrder);
        }
        if now >= s.deadline {
            self.sessions.remove(sid);
            return Err(Refusal::Unknown);
        }
        s.my_nonce = nonce;
        s.phase = Phase::Exchange;
        s.deadline = now + PENDING_SECS;
        Ok(nonce)
    }

    /// My person pressed Ignore: nothing was started, and it counts against nobody.
    pub fn ignore(&mut self, sid: &str) -> bool {
        self.sessions.get(sid).is_some_and(|s| s.role == Role::Asked && s.phase == Phase::Hello) && self.sessions.remove(sid).is_some()
    }

    /// The asking side revealed its nonce. A nonce that does not open the commitment ends the session; otherwise the code is known.
    pub fn on_reveal(&mut self, sid: &str, from: &str, na: Nonce, me: Party<'_>, now: i64) -> Result<(), Refusal> {
        let s = self.sessions.get_mut(sid).ok_or(Refusal::Unknown)?;
        if s.role != Role::Asked || s.peer_install != from {
            return Err(Refusal::Unknown);
        }
        if s.phase != Phase::Exchange {
            return Err(Refusal::OutOfOrder);
        }
        let commit = s.their_commit.clone().unwrap_or_default();
        let (Some(peer), true) = (s.peer.clone(), code::opens(&commit, &na)) else {
            return Err(self.fail(sid, "the other machine did not reveal the value it committed to", true, now));
        };
        s.code = Some(code::code(Party { id: &peer.install_id, key: &peer.key }, me, &na, &s.my_nonce));
        s.my_id = me.id.to_string();
        s.code_until = now + CODE_SECS;
        s.deadline = now + SESSION_SECS;
        s.phase = Phase::Code;
        Ok(())
    }

    /// "Show it here instead": the code is shown on this side and the person says whether it is the same. The code to show.
    pub fn show_here(&mut self, sid: &str, now: i64) -> Result<String, Refusal> {
        let s = self.sessions.get_mut(sid).ok_or(Refusal::Unknown)?;
        if s.role != Role::Asked || s.phase != Phase::Code {
            return Err(Refusal::OutOfOrder);
        }
        if now >= s.code_until {
            return Err(self.fail(sid, CODE_RAN_OUT, true, now));
        }
        s.mode = CodeMode::Compare;
        Ok(s.code.clone().unwrap_or_default())
    }

    /// The person typed `typed`. A right code (once: the session moves on) or a wrong one; the third wrong code ends the session.
    pub fn type_code(&mut self, sid: &str, typed: &str, now: i64) -> Result<(), Refusal> {
        let s = self.sessions.get_mut(sid).ok_or(Refusal::Unknown)?;
        if s.role != Role::Asked || s.phase != Phase::Code || s.mode != CodeMode::Type {
            return Err(Refusal::OutOfOrder);
        }
        if now >= s.code_until {
            return Err(self.fail(sid, CODE_RAN_OUT, true, now));
        }
        if code::matches(s.code.as_deref().unwrap_or_default(), typed) {
            s.proof = code::proof(s.code.as_deref().unwrap_or_default(), &s.sid, &s.my_id, &s.peer_install);
            s.code = None;
            s.phase = Phase::Relation;
            return Ok(());
        }
        s.wrong += 1;
        if s.wrong >= MAX_WRONG {
            return Err(self.fail(sid, "the code was wrong three times", true, now));
        }
        Err(Refusal::Wrong(MAX_WRONG - s.wrong))
    }

    /// In "show it here" mode the person says the two screens show the same code, or not.
    pub fn confirm_compare(&mut self, sid: &str, same: bool, now: i64) -> Result<(), Refusal> {
        let s = self.sessions.get_mut(sid).ok_or(Refusal::Unknown)?;
        if s.role != Role::Asked || s.phase != Phase::Code || s.mode != CodeMode::Compare {
            return Err(Refusal::OutOfOrder);
        }
        if now >= s.code_until {
            return Err(self.fail(sid, CODE_RAN_OUT, true, now));
        }
        if !same {
            return Err(self.fail(sid, "the two screens did not show the same code", true, now));
        }
        s.proof = code::proof(s.code.as_deref().unwrap_or_default(), &s.sid, &s.my_id, &s.peer_install);
        s.code = None;
        s.phase = Phase::Relation;
        Ok(())
    }

    // ---- both sides ----

    /// My person answered "my own machine" or "another person's". Asked: the answer is sent and the other side answers next. Asking: the lower of
    /// the two is the relation, and the sealing record goes with the answer. Returns the relation to record, once both answers are known.
    pub fn my_answer(&mut self, sid: &str, relation: Relation, now: i64) -> Result<Option<Relation>, Refusal> {
        let s = self.sessions.get_mut(sid).ok_or(Refusal::Unknown)?;
        if s.phase != Phase::Relation {
            return Err(Refusal::OutOfOrder);
        }
        if now >= s.deadline {
            return Err(self.fail(sid, "the pairing took too long", false, now));
        }
        s.my_relation = Some(relation);
        s.phase = Phase::Sealing;
        Ok(s.their_relation.map(|theirs| theirs.lower(relation)))
    }

    /// The asking side's answer reached the asked side, which then knows both: the relation to record.
    pub fn on_final_answer(&mut self, sid: &str, from: &str, relation: Relation) -> Result<Relation, Refusal> {
        let s = self.sessions.get_mut(sid).ok_or(Refusal::Unknown)?;
        if s.role != Role::Asked || s.peer_install != from {
            return Err(Refusal::Unknown);
        }
        let (Phase::Sealing, Some(mine)) = (s.phase, s.my_relation) else { return Err(Refusal::OutOfOrder) };
        s.their_relation = Some(relation);
        Ok(relation.lower(mine))
    }

    /// The pairing is made on this side. What failed before with that machine is over, so its lines go.
    pub fn done(&mut self, sid: &str, now: i64) {
        if let Some(s) = self.sessions.get_mut(sid) {
            s.phase = Phase::Done;
            s.code = None;
            s.deadline = now + FAILED_KEPT_SECS;
            let machine = s.peer_install.clone();
            self.sessions.retain(|_, other| !(other.phase == Phase::Failed && other.peer_install == machine));
        }
    }

    /// Cancel a session, from either side: by my person, or by the other machine's abort. Counts against nobody.
    pub fn cancel(&mut self, sid: &str, why: &str, now: i64) -> bool {
        if self.sessions.get(sid).is_some_and(Session::is_open) {
            self.fail(sid, why, false, now);
            return true;
        }
        false
    }

    /// The other machine's abort for `sid`, only from the peer the session is with.
    pub fn on_abort(&mut self, sid: &str, from: &str, why: &str, now: i64) -> bool {
        if self.sessions.get(sid).is_some_and(|s| s.peer_install == from) {
            return self.cancel(sid, why, now);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_ME: [u8; 32] = [1; 32];
    const KEY_THEM: [u8; 32] = [2; 32];
    static NA: std::sync::LazyLock<Nonce> = std::sync::LazyLock::new(code::fresh_nonce);
    static NB: std::sync::LazyLock<Nonce> = std::sync::LazyLock::new(code::fresh_nonce);

    fn me() -> Party<'static> {
        Party { id: "amx-me", key: &KEY_ME }
    }

    fn peer(id: &str) -> Peer {
        Peer { install_id: id.into(), key: KEY_THEM, person_id: "loc:p".into(), name: "Pat".into(), host: "pat-laptop".into(), seal_pub: [3; 32], seal_pub_b64: String::new(), seal_sig_b64: String::new(), same_account: false }
    }

    fn ip(n: u8) -> Option<IpAddr> {
        Some(IpAddr::from([192, 0, 2, n]))
    }

    /// The code the asked side (installs "amx-them", this machine "amx-me") works out for a hello that committed to NA.
    fn asked_with_code(r: &mut Registry, sid: &str, now: i64) -> String {
        r.on_hello(now, sid.into(), ip(5), peer("amx-them"), code::commitment(&NA)).unwrap();
        r.accept(sid, *NB, now).unwrap();
        r.on_reveal(sid, "amx-them", *NA, me(), now).unwrap();
        code::code(Party { id: "amx-them", key: &KEY_THEM }, me(), &NA, &NB)
    }

    /// A code that is not `code`.
    fn other_than(code: &str, by: u32) -> String {
        format!("{:06}", (code.parse::<u32>().unwrap() + by) % 1_000_000)
    }

    #[test]
    fn a_hello_waits_for_the_person_and_nothing_happens_until_they_press_pair() {
        let mut r = Registry::new();
        r.on_hello(0, "s1".into(), ip(5), peer("amx-them"), code::commitment(&NA)).unwrap();
        let list = r.list(1);
        assert_eq!((list.len(), list[0].phase, list[0].role), (1, Phase::Hello, Role::Asked));
        assert_eq!(list[0].code, None);
        // Nothing can be revealed to a session the person has not accepted.
        assert_eq!(r.on_reveal("s1", "amx-them", *NA, me(), 2).unwrap_err(), Refusal::OutOfOrder);
        // Ignore removes it and counts against nobody.
        assert!(r.ignore("s1"));
        assert!(r.list(3).is_empty());
        assert!(!r.is_blocked(ip(5), 3));
    }

    #[test]
    fn at_most_eight_hellos_pend_and_each_lasts_two_minutes() {
        let mut r = Registry::new();
        for i in 0..MAX_PENDING {
            r.on_hello(0, format!("s{i}"), ip(10 + i as u8), peer(&format!("amx-{i}")), "c".into()).unwrap();
        }
        assert_eq!(r.on_hello(1, "sx".into(), ip(99), peer("amx-x"), "c".into()).unwrap_err(), Refusal::Full);
        // A hello that waited its two minutes is gone and its place is free.
        assert!(r.on_hello(PENDING_SECS + 1, "sy".into(), ip(98), peer("amx-y"), "c".into()).is_ok());
        assert_eq!(r.list(PENDING_SECS + 2).len(), 1);
    }

    #[test]
    fn an_address_is_answered_five_hellos_a_minute() {
        let mut r = Registry::new();
        for i in 0..HELLOS_PER_MINUTE {
            r.on_hello(i as i64, format!("s{i}"), ip(5), peer(&format!("amx-{i}")), "c".into()).unwrap();
            r.ignore(&format!("s{i}"));
        }
        assert_eq!(r.on_hello(10, "s9".into(), ip(5), peer("amx-9"), "c".into()).unwrap_err(), Refusal::RateLimited);
        assert!(r.on_hello(10, "s9".into(), ip(6), peer("amx-9"), "c".into()).is_ok(), "another address is not limited by it");
        assert!(r.on_hello(70, "s10".into(), ip(5), peer("amx-10"), "c".into()).is_ok(), "a minute later it is answered again");
    }

    #[test]
    fn a_nonce_that_does_not_open_the_commitment_ends_the_session() {
        let mut r = Registry::new();
        r.on_hello(0, "s1".into(), ip(5), peer("amx-them"), code::commitment(&NA)).unwrap();
        r.accept("s1", *NB, 1).unwrap();
        assert!(matches!(r.on_reveal("s1", "amx-them", code::fresh_nonce(), me(), 2), Err(Refusal::Ended(_))));
        assert_eq!(r.get("s1").unwrap().phase, Phase::Failed);
        assert!(r.get("s1").unwrap().failed.is_some(), "a failed pairing is never silent");
    }

    #[test]
    fn a_message_from_another_install_is_not_a_message_of_the_session() {
        let mut r = Registry::new();
        r.on_hello(0, "s1".into(), ip(5), peer("amx-them"), code::commitment(&NA)).unwrap();
        r.accept("s1", *NB, 1).unwrap();
        assert_eq!(r.on_reveal("s1", "amx-other", *NA, me(), 2).unwrap_err(), Refusal::Unknown);
        assert_eq!(r.get("s1").unwrap().phase, Phase::Exchange);
    }

    #[test]
    fn the_right_code_moves_on_once_and_the_third_wrong_one_ends_the_session() {
        let mut r = Registry::new();
        let code = asked_with_code(&mut r, "s1", 0);
        assert_eq!(r.get("s1").unwrap().code, None, "typing is the default: the code is not shown here");
        assert_eq!(r.type_code("s1", &other_than(&code, 1), 1).unwrap_err(), Refusal::Wrong(2));
        assert_eq!(r.type_code("s1", &other_than(&code, 2), 2).unwrap_err(), Refusal::Wrong(1));
        assert!(matches!(r.type_code("s1", &other_than(&code, 3), 3), Err(Refusal::Ended(_))), "the third wrong code ends it");
        assert_eq!(r.type_code("s1", &code, 4).unwrap_err(), Refusal::OutOfOrder, "and the right code after that is too late");

        let mut r = Registry::new();
        let code = asked_with_code(&mut r, "s1", 0);
        r.type_code("s1", &format!("{} {}", &code[..3], &code[3..]), 1).unwrap();
        assert_eq!(r.get("s1").unwrap().phase, Phase::Relation);
        assert_eq!(r.type_code("s1", &code, 2).unwrap_err(), Refusal::OutOfOrder, "a code is single use");
    }

    #[test]
    fn a_code_lives_two_minutes() {
        let mut r = Registry::new();
        let code = asked_with_code(&mut r, "s1", 0);
        assert!(matches!(r.type_code("s1", &code, CODE_SECS), Err(Refusal::Ended(_))));
    }

    #[test]
    fn two_failed_sessions_with_one_address_block_it_for_ten_minutes() {
        let mut r = Registry::new();
        for (i, sid) in ["s1", "s2"].iter().enumerate() {
            let code = asked_with_code(&mut r, sid, i as i64);
            // The person types wrong codes until it ends.
            for t in 0..MAX_WRONG {
                let _ = r.type_code(sid, &other_than(&code, 1), i as i64 + t as i64 + 1);
            }
            r.sweep(i as i64 + 5);
        }
        assert!(r.is_blocked(ip(5), 20));
        assert_eq!(r.on_hello(21, "s3".into(), ip(5), peer("amx-new"), "c".into()).unwrap_err(), Refusal::Blocked);
        assert!(!r.is_blocked(ip(5), 20 + BLOCK_SECS), "ten minutes later it is let in again");
        assert!(r.on_hello(30, "s4".into(), ip(6), peer("amx-new"), "c".into()).is_ok(), "another address was never blocked");
    }

    #[test]
    fn the_person_can_compare_instead_and_a_no_ends_it() {
        let mut r = Registry::new();
        let code = asked_with_code(&mut r, "s1", 0);
        assert_eq!(r.show_here("s1", 1).unwrap(), code);
        assert_eq!(r.get("s1").unwrap().code, Some(code.clone()));
        assert_eq!(r.type_code("s1", &code, 2).unwrap_err(), Refusal::OutOfOrder);
        r.confirm_compare("s1", true, 3).unwrap();
        assert_eq!(r.get("s1").unwrap().phase, Phase::Relation);

        let mut r = Registry::new();
        asked_with_code(&mut r, "s1", 0);
        r.show_here("s1", 1).unwrap();
        assert!(matches!(r.confirm_compare("s1", false, 2), Err(Refusal::Ended(_))));
    }

    #[test]
    fn the_asking_side_shows_the_code_and_both_answers_make_the_lower_relation() {
        let mut r = Registry::new();
        let sent = r.ask(0, "s1".into(), "amx-them", ip(5), *NA).unwrap();
        assert_eq!(sent, *NA);
        assert_eq!(r.get("s1").unwrap().code, None, "no code before the other side accepted");
        let revealed = r.on_accept("s1", peer("amx-them"), *NB, me(), 1).unwrap();
        assert_eq!(revealed, *NA);
        let shown = r.get("s1").unwrap().code.unwrap();
        assert_eq!(shown, code::code(me(), Party { id: "amx-them", key: &KEY_THEM }, &NA, &NB));
        // The other side typed the code and answered "another person's".
        let proof = code::proof(&shown, "s1", "amx-me", "amx-them");
        assert!(matches!(r.on_their_answer("s1", "amx-them", Relation::Other, "", 2), Err(Refusal::Ended(_))), "an answer with no proof of the code ends the session");
        let mut r = Registry::new();
        r.ask(0, "s1".into(), "amx-them", ip(5), *NA).unwrap();
        r.on_accept("s1", peer("amx-them"), *NB, me(), 1).unwrap();
        r.on_their_answer("s1", "amx-them", Relation::Other, &proof, 2).unwrap();
        assert_eq!(r.my_answer("s1", Relation::Own, 3).unwrap(), Some(Relation::Other), "the lower answer is recorded");
        r.done("s1", 4);
        assert_eq!(r.get("s1").unwrap().phase, Phase::Done);
        assert_eq!(r.get("s1").unwrap().code, None, "a code is not kept after use");
    }

    #[test]
    fn two_own_answers_make_an_own_pairing_and_the_asked_side_learns_the_relation_last() {
        let mut r = Registry::new();
        asked_with_code(&mut r, "s1", 0);
        r.type_code("s1", &code::code(Party { id: "amx-them", key: &KEY_THEM }, me(), &NA, &NB), 1).unwrap();
        assert_eq!(r.my_answer("s1", Relation::Own, 2).unwrap(), None, "the asked side waits for the asking side's answer");
        assert_eq!(r.on_final_answer("s1", "amx-them", Relation::Own).unwrap(), Relation::Own);

        let mut r = Registry::new();
        asked_with_code(&mut r, "s1", 0);
        r.type_code("s1", &code::code(Party { id: "amx-them", key: &KEY_THEM }, me(), &NA, &NB), 1).unwrap();
        r.my_answer("s1", Relation::Own, 2).unwrap();
        assert_eq!(r.on_final_answer("s1", "amx-them", Relation::Other).unwrap(), Relation::Other);
    }

    #[test]
    fn a_code_not_used_in_time_ends_on_its_own_on_both_sides() {
        let mut asked = Registry::new();
        asked_with_code(&mut asked, "s1", 0);
        let mut asking = Registry::new();
        asking.ask(0, "s1".into(), "amx-them", ip(5), *NA).unwrap();
        asking.on_accept("s1", peer("amx-them"), *NB, me(), 0).unwrap();
        for r in [&mut asked, &mut asking] {
            r.sweep(CODE_SECS - 1);
            assert_eq!(r.get("s1").unwrap().phase, Phase::Code);
            r.sweep(CODE_SECS);
            let view = r.get("s1").unwrap();
            assert_eq!((view.phase, view.code, view.failed.as_deref()), (Phase::Failed, None, Some(CODE_RAN_OUT)));
        }
    }

    #[test]
    fn a_pairing_that_is_made_takes_the_earlier_failures_with_that_machine_away() {
        let mut r = Registry::new();
        r.ask(0, "s1".into(), "amx-them", ip(5), *NA).unwrap();
        r.cancel("s1", "no", 1);
        r.ask(2, "s2".into(), "amx-other", ip(6), *NA).unwrap();
        r.cancel("s2", "no", 3);
        r.ask(4, "s3".into(), "amx-them", ip(5), *NA).unwrap();
        r.done("s3", 5);
        assert!(r.get("s1").is_none(), "that machine's old line is gone");
        assert_eq!(r.get("s2").unwrap().phase, Phase::Failed, "another machine's stays");
        assert_eq!(r.get("s3").unwrap().phase, Phase::Done);
    }

    #[test]
    fn only_one_pairing_with_a_machine_is_open_at_a_time() {
        let mut r = Registry::new();
        r.ask(0, "s1".into(), "amx-them", ip(5), *NA).unwrap();
        assert_eq!(r.ask(1, "s2".into(), "amx-them", ip(5), *NA).unwrap_err(), Refusal::Busy);
        assert_eq!(r.on_hello(1, "s3".into(), ip(5), peer("amx-them"), "c".into()).unwrap_err(), Refusal::Busy);
        assert!(r.cancel("s1", "cancelled", 2));
        assert!(r.ask(3, "s4".into(), "amx-them", ip(5), *NA).is_ok(), "after it ended, one can be made again");
    }

    #[test]
    fn a_session_that_takes_too_long_fails_with_its_reason_and_stays_listed_for_a_while() {
        let mut r = Registry::new();
        asked_with_code(&mut r, "s1", 0);
        r.sweep(SESSION_SECS + 1);
        let view = r.get("s1").unwrap();
        assert_eq!((view.phase, view.failed.as_deref()), (Phase::Failed, Some("the pairing took too long")));
        r.sweep(SESSION_SECS + 1 + FAILED_KEPT_SECS + 1);
        assert!(r.get("s1").is_none());
    }
}
