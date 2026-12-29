// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What applying a dream's proposal, or reverting it, would do to a memory's files (SPEC_DREAMS §2.6, §9).
//!
//! A pure plan over the proposal's operations and the files' heads as they are now. It reads nothing and writes nothing:
//! the caller (srv) reads the heads, runs the steps as ordinary versioned writes with `source = dream`, and moves the
//! dream. The plan is all or nothing: if any file a step touches is not as the pass read it, no step is returned and the
//! files that changed are named, so a pass never overwrites a newer version.

use crate::backend::storage::agent_native_memory_versions::content_hash;
use crate::backend::storage::dreams::{op, DreamOp};

/// What a file must be like for a step to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    /// The file does not exist.
    Absent,
    /// The file exists and its content hashes to this.
    Hash(String),
}

/// What a step does to its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Write(String),
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The operation this step belongs to: the one whose `applied_version_id` a write notes.
    pub op_id: String,
    pub file: String,
    pub expect: Expect,
    pub change: Change,
    /// What the file is like once the step has run. A file already like this is left out of the plan, so an apply or a
    /// revert that stopped half way is finished by running it again. An apply also asks for proof that this dream ran
    /// the step ([`Ran`]): the text alone may be someone else's.
    pub target: Expect,
}

/// Whether this dream is the one that left a file the way a step would leave it.
pub type Ran<'a> = &'a dyn Fn(&Step) -> bool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Every step may run, in this order.
    Ready(Vec<Step>),
    /// These files are not as the pass read them (or, for a revert, as the dream left them): nothing runs.
    Stale(Vec<String>),
    /// The record cannot be planned from (unreadable lists, a file named twice, a merge with no record of a file it
    /// removes): nothing runs.
    Malformed(String),
}

/// A file's content hash now, or `None` when it does not exist.
pub type Heads<'a> = &'a dyn Fn(&str) -> Option<String>;

struct MergedBase {
    file: String,
    hash: String,
    text: String,
}

fn merged_bases(o: &DreamOp) -> Result<Vec<MergedBase>, String> {
    let names: Vec<String> = serde_json::from_str(&o.merged_from).map_err(|e| format!("{}: merged_from: {e}", o.id))?;
    let bases: Vec<serde_json::Value> =
        serde_json::from_str(&o.merged_bases).map_err(|e| format!("{}: merged_bases: {e}", o.id))?;
    let mut out = Vec::new();
    for name in &names {
        let b = bases
            .iter()
            .find(|b| b["file"].as_str() == Some(name.as_str()))
            .ok_or_else(|| format!("{}: no record of {name}, which the merge removes", o.id))?;
        out.push(MergedBase {
            file: name.clone(),
            hash: b["hash"].as_str().unwrap_or_default().to_string(),
            text: b["text"].as_str().unwrap_or_default().to_string(),
        });
    }
    Ok(out)
}

fn expect_base(hash: &str) -> Expect {
    if hash.is_empty() {
        Expect::Absent
    } else {
        Expect::Hash(hash.to_string())
    }
}

fn step(o: &DreamOp, file: &str, expect: Expect, change: Change) -> Step {
    let target = match &change {
        Change::Write(text) => Expect::Hash(content_hash(text)),
        Change::Delete => Expect::Absent,
    };
    Step { op_id: o.id.clone(), file: file.to_string(), expect, change, target }
}

fn holds(now: &Option<String>, e: &Expect) -> bool {
    match e {
        Expect::Absent => now.is_none(),
        Expect::Hash(h) => now.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(h)),
    }
}

/// The steps of applying one operation.
fn apply_steps(o: &DreamOp) -> Result<Vec<Step>, String> {
    let write_new = || Change::Write(o.new_text.clone());
    Ok(match o.op.as_str() {
        op::ADD => vec![step(o, &o.filename, Expect::Absent, write_new())],
        op::REWRITE => vec![step(o, &o.filename, expect_base(&o.base_hash), write_new())],
        op::REMOVE => vec![step(o, &o.filename, expect_base(&o.base_hash), Change::Delete)],
        op::MERGE => {
            let bases = merged_bases(o)?;
            let mut steps = vec![step(o, &o.filename, expect_base(&o.base_hash), write_new())];
            steps.extend(bases.iter().map(|b| step(o, &b.file, Expect::Hash(b.hash.clone()), Change::Delete)));
            steps
        }
        other => return Err(format!("{}: unknown operation {other:?}", o.id)),
    })
}

/// The steps of undoing one operation: a step for each file its apply touches.
fn revert_steps(o: &DreamOp) -> Result<Vec<Step>, String> {
    let left = Expect::Hash(content_hash(&o.new_text));
    let back = || Change::Write(o.base_text.clone());
    Ok(match o.op.as_str() {
        op::ADD => vec![step(o, &o.filename, left, Change::Delete)],
        op::REWRITE => vec![step(o, &o.filename, left, back())],
        op::REMOVE => vec![step(o, &o.filename, Expect::Absent, back())],
        op::MERGE => {
            let bases = merged_bases(o)?;
            let destination = if o.base_hash.is_empty() { Change::Delete } else { back() };
            let mut steps = vec![step(o, &o.filename, left, destination)];
            steps.extend(bases.into_iter().map(|b| step(o, &b.file, Expect::Absent, Change::Write(b.text))));
            steps
        }
        other => return Err(format!("{}: unknown operation {other:?}", o.id)),
    })
}

/// The steps that apply `ops`, if every file they touch is as the pass read it, or as this dream already left it (`ran`).
pub fn plan_apply(ops: &[DreamOp], heads: Heads, ran: Ran) -> Plan {
    let mut steps = Vec::new();
    for o in ops {
        match apply_steps(o) {
            Ok(s) => steps.extend(s),
            Err(e) => return Plan::Malformed(e),
        }
    }
    settle(steps, heads, ran)
}

/// The steps that undo what `ops` applied, if every file is still as the dream left it. Only an operation that was
/// applied (it noted the version it wrote) is undone.
pub fn plan_revert(ops: &[DreamOp], heads: Heads) -> Plan {
    plan_take_back(ops, &[], heads, &|_| false)
}

/// `plan_revert`, for an apply that stopped part way: an operation in `unfinished` noted nothing, so only its files that
/// this dream left as the apply leaves them (`ran`) are undone. A file the apply had not reached, edited since or not, is
/// left alone, and so is one that someone else gave the same text. A removal writes no proof of its own: once the apply had
/// begun, a file someone else removed counts as removed by it and comes back.
pub fn plan_take_back(ops: &[DreamOp], unfinished: &[DreamOp], heads: Heads, ran: Ran) -> Plan {
    let mut steps = Vec::new();
    for o in ops.iter().filter(|o| !o.applied_version_id.is_empty()) {
        match revert_steps(o) {
            Ok(s) => steps.extend(s),
            Err(e) => return Plan::Malformed(e),
        }
    }
    for o in unfinished {
        let (did, back) = match (apply_steps(o), revert_steps(o)) {
            (Ok(did), Ok(back)) => (did, back),
            (Err(e), _) | (_, Err(e)) => return Plan::Malformed(e),
        };
        let done = |file: &str| did.iter().any(|d| d.file == file && holds(&heads(file), &d.target) && ran(d));
        steps.extend(back.into_iter().filter(|b| done(&b.file)));
    }
    // A revert step already done changes nothing, whoever did it.
    settle(steps, heads, &|_| true)
}

/// The steps that put every file an applied operation changed back as the pass read it, whatever the files are now: a
/// revert that does not stop at a file edited since (a person has seen the difference and chose it). Each step expects the
/// file as it is now; a file already as the pass read it is left out. Only an applied operation is restored.
pub fn plan_restore(ops: &[DreamOp], heads: Heads) -> Plan {
    let mut changes: Vec<(&DreamOp, String, Change)> = Vec::new();
    for o in ops.iter().filter(|o| !o.applied_version_id.is_empty()) {
        match o.op.as_str() {
            op::ADD => changes.push((o, o.filename.clone(), Change::Delete)),
            op::REWRITE | op::REMOVE => changes.push((o, o.filename.clone(), Change::Write(o.base_text.clone()))),
            op::MERGE => {
                let back = if o.base_hash.is_empty() { Change::Delete } else { Change::Write(o.base_text.clone()) };
                changes.push((o, o.filename.clone(), back));
                match merged_bases(o) {
                    Ok(bases) => changes.extend(bases.into_iter().map(|b| (o, b.file, Change::Write(b.text)))),
                    Err(e) => return Plan::Malformed(e),
                }
            }
            other => return Plan::Malformed(format!("{}: unknown operation {other:?}", o.id)),
        }
    }
    let steps = changes
        .into_iter()
        .map(|(o, file, change)| {
            let expect = match heads(&file) {
                Some(h) => Expect::Hash(h),
                None => Expect::Absent,
            };
            step(o, &file, expect, change)
        })
        .collect();
    settle(steps, heads, &|_| true)
}

/// Check the steps against the heads: a file named twice is malformed, a step already done (`ran`) is left out, and a
/// file that is not as the step expects is stale.
fn settle(steps: Vec<Step>, heads: Heads, ran: Ran) -> Plan {
    let mut seen: Vec<&str> = Vec::new();
    for s in &steps {
        if seen.contains(&s.file.as_str()) {
            return Plan::Malformed(format!("{} is touched by more than one step", s.file));
        }
        seen.push(&s.file);
    }
    let mut todo = Vec::new();
    let mut stale = Vec::new();
    for s in steps {
        let now = heads(&s.file);
        // Already as the step leaves it: nothing to write when it was so to begin with, or when this dream did it.
        if holds(&now, &s.target) && (holds(&now, &s.expect) || ran(&s)) {
            continue;
        }
        if holds(&now, &s.expect) {
            todo.push(s);
        } else {
            stale.push(s.file);
        }
    }
    if stale.is_empty() {
        Plan::Ready(todo)
    } else {
        Plan::Stale(stale)
    }
}

#[cfg(test)]
#[path = "dream_apply_tests.rs"]
mod tests;
