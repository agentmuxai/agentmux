// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Initiatives (`SPEC_SWARM_SUPERVISOR_INITIATIVES_2026_12_24.md`): a lasting aim of an agent's, which its Supervisor
//! reminds it of when the aim has slipped. Here: what one is, who may change it, when a look at it is due and when a
//! reminder may go. The judge's part is `initiative_judge`; carrying it out is `watcher::initiatives`.
//!
//! An initiative belongs to the agent. It is set by the person, a lead or the agent itself, and a lower rank cannot alter
//! what a higher one set (`control::Rank`). A reminder is AgentMux's note, never anyone's words.

use serde::{Deserialize, Serialize};

use crate::backend::storage::store::Store;

use super::control::{Rank, SetBy};

pub const NAME_MAX: usize = 60;
pub const AIM_MAX: usize = 300;
pub const SIGNS_MAX: usize = 300;
/// The most initiatives an agent has active at once.
pub const ACTIVE_MAX: usize = 3;
/// The most looks at one agent's initiatives in a day, inside the daily caps and the hourly budget.
pub const LOOKS_PER_DAY: u32 = 24;
/// The longest the wait to the next idle look grows to.
const IDLE_WAIT_MAX_MS: u64 = 240 * MINUTE_MS;
/// The least time between two reminders of one initiative.
pub const REMIND_GAP_MS: u64 = 4 * 60 * MINUTE_MS;
/// Reminders in a row that led to no work before they stop for that initiative.
pub const UNPRODUCTIVE_MAX: u32 = 2;
/// The tool calls, not status, board or messages, that make the turn after a reminder real work.
pub const WORK_CALLS: i64 = 2;
const MINUTE_MS: u64 = 60_000;

/// Whether an initiative is being kept to. An ended one stays ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "snake_case")]
pub enum InitiativeState {
    #[default]
    Active,
    Paused,
    Ended,
}

/// What a look found about one initiative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/", rename = "InitiativeFinding")]
#[serde(rename_all = "snake_case")]
pub enum Finding {
    OnCourse,
    Slipped,
    Unknown,
}

impl Finding {
    pub fn word(self) -> &'static str {
        match self {
            Finding::OnCourse => "on course",
            Finding::Slipped => "slipped",
            Finding::Unknown => "cannot tell",
        }
    }
}

/// One initiative, as it is stored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Initiative {
    pub id: String,
    /// The agent it belongs to (its definition id).
    pub agent_id: String,
    pub name: String,
    /// What should stay true, and why it matters.
    pub aim: String,
    /// How one can tell it is on course; empty when not said.
    #[serde(default)]
    pub signs: String,
    /// When it ends by itself; 0 for never.
    #[serde(default)]
    pub until_ms: u64,
    #[serde(default)]
    pub state: InitiativeState,
    /// Who added it, and when. Never edited.
    pub set_by: SetBy,
    /// The highest rank that has written it: only that rank or a higher one changes it.
    pub held: Rank,
    /// Who last rewrote its words, when that was not who set it.
    #[serde(default)]
    pub changed_by: Option<SetBy>,
    /// The rank whose Pause it is under, while it is paused: a lower one may not resume it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_by: Option<Rank>,
    #[serde(default)]
    pub finding: Option<Finding>,
    /// The judge's sentence about a slipped aim.
    #[serde(default)]
    pub finding_why: String,
    #[serde(default)]
    pub finding_at_ms: u64,
    #[serde(default)]
    pub reminded_at_ms: u64,
    /// The agent has finished a turn since the last reminder.
    #[serde(default)]
    pub ran_since_reminder: bool,
    /// Reminders in a row whose turn did no real work.
    #[serde(default)]
    pub unproductive: u32,
}

impl Initiative {
    /// Whether it is looked at: active and not past its end.
    pub fn live(&self, now_ms: u64) -> bool {
        self.state == InitiativeState::Active && (self.until_ms == 0 || self.until_ms > now_ms)
    }

    /// Whether reminders of it have stopped because the last ones led to no work.
    pub fn reminders_paused(&self) -> bool {
        self.unproductive >= UNPRODUCTIVE_MAX
    }

    /// Whether a look could lead to a reminder of it now: a look that could not is not worth a judge call.
    pub fn may_remind(&self, now_ms: u64) -> bool {
        if !self.live(now_ms) || self.reminders_paused() {
            return false;
        }
        self.reminded_at_ms == 0 || (self.ran_since_reminder && now_ms.saturating_sub(self.reminded_at_ms) >= REMIND_GAP_MS)
    }

    /// A reminder of it waits for a turn of the agent's.
    pub fn awaits_turn(&self) -> bool {
        self.reminded_at_ms > 0 && !self.ran_since_reminder
    }

    /// Reminded and not yet answered with a turn.
    pub fn slipped_unanswered(&self) -> bool {
        self.finding == Some(Finding::Slipped) && self.awaits_turn()
    }

    /// Whether it says the same as `other`, in all that the judge is given of it (`initiative_judge::material`): what a look
    /// found holds only while it does.
    pub fn same_words(&self, other: &Initiative) -> bool {
        (&self.name, &self.aim, &self.signs) == (&other.name, &other.aim, &other.signs)
    }

    pub fn note_finding(&mut self, finding: Finding, why: &str, now_ms: u64) {
        self.finding = Some(finding);
        self.finding_why = if finding == Finding::Slipped { why.to_string() } else { String::new() };
        self.finding_at_ms = now_ms;
    }

    pub fn note_reminded(&mut self, now_ms: u64) {
        self.reminded_at_ms = now_ms;
        self.ran_since_reminder = false;
    }

    /// The agent finished a turn that did `work_calls` of real work. When it was the first since a reminder, the reminder
    /// is judged by it. Whether that is what stopped its reminders.
    pub fn note_turn(&mut self, work_calls: i64) -> bool {
        if self.reminded_at_ms == 0 || self.ran_since_reminder {
            self.ran_since_reminder = true;
            return false;
        }
        self.ran_since_reminder = true;
        if work_calls >= WORK_CALLS {
            self.unproductive = 0;
            return false;
        }
        self.unproductive += 1;
        self.unproductive == UNPRODUCTIVE_MAX
    }

    /// The turn was cut off, by the person or otherwise: it answers a reminder, and says nothing of whether reminders lead to
    /// work.
    pub fn note_stopped(&mut self) {
        self.ran_since_reminder = true;
    }

    /// Without what the last look found, which was about a conversation here: what another computer is given. The record of
    /// reminders goes with it, so their gap and a stop of them still hold there.
    fn forgetting_finding(mut self) -> Self {
        (self.finding, self.finding_at_ms) = (None, 0);
        self.finding_why.clear();
        self
    }

    /// Who set it, and who rewrote it since, as the agent is told: it must never read as the person's words. To an agent
    /// the person is "the operator".
    fn set_by_words(&self) -> String {
        let who = |by: &SetBy| match by.rank {
            Rank::Person => "the operator".to_string(),
            Rank::Lead => format!("your lead, {}", plain(&by.by)),
            Rank::Own => "you".to_string(),
        };
        let set = format!("set by {}", who(&self.set_by));
        match &self.changed_by {
            Some(by) => format!("{set}, rewritten by {}", who(by)),
            None => set,
        }
    }

    /// The note that reminds the agent of it (spec I4). Who set it comes first; what was typed, and what the judge said of
    /// it, follow as [`plain`] text, so none of it reads as AgentMux saying who set it.
    pub fn reminder(&self) -> String {
        let why = plain(&self.finding_why);
        let why = why.trim_end_matches(['.', ' ']);
        let slipped = if why.is_empty() { "it seems to have slipped" } else { why };
        let text = format!(
            "An initiative {}: \"{}\". The last look found: {slipped}. {REMINDER_ASKS} If something else comes first, carry on and say so.",
            self.set_by_words(),
            plain(&self.name)
        );
        format!("[AgentMux] {}", crate::backend::reactive::sanitize::quote_in_system_note(&text))
    }
}

/// The sentence every reminder holds, by which its own line is found in the agent's record.
pub const REMINDER_ASKS: &str = "If that is still the course, pick it up.";

/// One initiative as the app and the Supervisor tool show it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SupervisorInitiative {
    pub id: String,
    pub name: String,
    pub aim: String,
    pub signs: String,
    #[ts(type = "number")]
    pub until_ms: u64,
    pub state: InitiativeState,
    pub set_by: String,
    pub set_by_name: String,
    #[ts(type = "number")]
    pub set_at_ms: u64,
    // The rank of another than the setter that last reworded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub changed_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub finding: Option<Finding>,
    pub finding_why: String,
    #[ts(type = "number")]
    pub finding_at_ms: u64,
    #[ts(type = "number")]
    pub reminded_at_ms: u64,
    pub reminders_paused: bool,
}

/// An agent's initiatives that have not ended, and why it is not being looked at (empty when it is).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct SupervisorInitiatives {
    pub initiatives: Vec<SupervisorInitiative>,
    pub paused: String,
}

impl From<Initiative> for SupervisorInitiative {
    fn from(i: Initiative) -> Self {
        let reminders_paused = i.reminders_paused();
        SupervisorInitiative {
            id: i.id,
            name: i.name,
            aim: i.aim,
            signs: i.signs,
            until_ms: i.until_ms,
            state: i.state,
            set_by: i.set_by.rank.name().to_string(),
            set_by_name: i.set_by.by,
            set_at_ms: i.set_by.at_ms,
            changed_by: i.changed_by.map(|by| by.rank.name().to_string()),
            finding: i.finding,
            finding_why: i.finding_why,
            finding_at_ms: i.finding_at_ms,
            reminded_at_ms: i.reminded_at_ms,
            reminders_paused,
        }
    }
}

/// What is shown of an agent's initiatives at `now_ms`.
pub fn view(store: &Store, agent_id: &str, now_ms: u64) -> SupervisorInitiatives {
    let shown = list(store, agent_id).into_iter().filter(|i| i.state != InitiativeState::Ended && (i.until_ms == 0 || i.until_ms > now_ms));
    SupervisorInitiatives { initiatives: shown.map(SupervisorInitiative::from).collect(), paused: clock(store, agent_id).paused }
}

/// The line per active initiative that follows a compaction, or `None` when there is none.
pub fn standing_lines(initiatives: &[Initiative], now_ms: u64) -> Option<String> {
    let line = |i: &Initiative| format!("- {}: \"{}\": \"{}\"", i.set_by_words(), plain(&i.name), plain(&i.aim));
    let lines: Vec<String> = initiatives.iter().filter(|i| i.live(now_ms)).map(line).collect();
    (!lines.is_empty()).then(|| format!("The lasting aims you keep to:\n{}", lines.join("\n")))
}

/// The wait before the next idle look, doubling with each look since the agent last ran a turn.
pub fn idle_wait_ms(quiet_minutes: u64, backoff: u32) -> u64 {
    let quiet = quiet_minutes.saturating_mul(MINUTE_MS);
    quiet.saturating_mul(1u64 << backoff.min(16)).min(IDLE_WAIT_MAX_MS.max(quiet))
}

/// One agent's look clock.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookClock {
    #[serde(default)]
    pub last_look_ms: u64,
    /// Looks since the agent last ran a turn.
    #[serde(default)]
    pub backoff: u32,
    /// The day `looks` counts (`caps::day_of`).
    #[serde(default)]
    pub day: i64,
    #[serde(default)]
    pub looks: u32,
    /// Why there are no looks now, for the chip; empty when there are.
    #[serde(default)]
    pub paused: String,
    /// The person stopped its last turn: no look of its own until it runs another.
    #[serde(default)]
    pub stopped: bool,
    /// When a verdict's call was last asked about them and said nothing. It is no look, so the idle waits do not count it;
    /// a busy agent does, so that a judge which leaves them out does not have every turn end judged at once.
    #[serde(default)]
    pub asked_ms: u64,
    /// A look found an aim slipped and nothing could be said: from this time a busy agent's turn end looks again, without
    /// waiting out the hours. Zero when nothing waits for that.
    #[serde(default)]
    pub again_ms: u64,
}

impl LookClock {
    /// Whether another look fits in `day`.
    pub fn has_room(&self, day: i64) -> bool {
        self.day != day || self.looks < LOOKS_PER_DAY
    }

    /// A look was taken at `now_ms`.
    pub fn took(&mut self, now_ms: u64, day: i64) {
        if self.day != day {
            (self.day, self.looks) = (day, 0);
        }
        self.looks += 1;
        self.looked(now_ms);
    }

    /// Its initiatives were asked about at `now_ms`, in a call that does not count toward the day's looks (a verdict's).
    pub fn looked(&mut self, now_ms: u64) {
        self.last_look_ms = now_ms;
        self.backoff = self.backoff.saturating_add(1);
        self.paused.clear();
        self.again_ms = 0;
    }

    /// Whether an idle agent is due a look. `since_ms` is when its last turn ended, or when this AgentMux started if it
    /// has seen none, so a restart takes no look at once. `quiet_minutes` 0 turns idle looks off.
    pub fn idle_due(&self, now_ms: u64, since_ms: u64, quiet_minutes: u64) -> bool {
        if quiet_minutes == 0 {
            return false;
        }
        let from = since_ms.max(self.last_look_ms);
        now_ms.saturating_sub(from) >= idle_wait_ms(quiet_minutes, self.backoff)
    }

    /// Whether an agent that keeps taking turns is due a look at this turn's end: none for `busy_minutes` (0 turns these
    /// off). `since_ms` is when this AgentMux started, or when the first initiative was set if that is later.
    pub fn busy_due(&self, now_ms: u64, since_ms: u64, busy_minutes: u64) -> bool {
        let asked = self.last_look_ms.max(self.asked_ms);
        let from = asked.max(since_ms);
        // The early one after a finding that went unsaid: once, whether or not its call answers.
        let again = self.again_ms > since_ms.max(asked) && now_ms >= self.again_ms;
        busy_minutes > 0 && (again || now_ms.saturating_sub(from) >= busy_minutes.saturating_mul(MINUTE_MS))
    }
}

/// Whether `actor` may change an initiative held at `held`.
pub fn may_change(held: Rank, actor: Rank) -> Result<(), String> {
    if held > actor {
        return Err(format!("SET_BY_HIGHER: {} set this initiative, so only that rank or a higher one can change it", held.word()));
    }
    Ok(())
}

/// One line of at most `max` characters; `Err` names the field.
fn field(value: &str, what: &str, max: usize, needed: bool) -> Result<String, String> {
    let line = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if needed && line.is_empty() {
        return Err(format!("INVALID_ARG: {what} is required"));
    }
    if line.chars().count() > max {
        return Err(format!("INVALID_ARG: {what} is longer than {max} characters"));
    }
    Ok(line)
}

/// The quotes and brackets a note to an agent is written with.
const NOTE_MARKS: &str = "\"“”„‟«»‹›＂()[]{}<>（）［］｛｝⟨⟩【】〔〕「」『』";

/// Words someone typed, as a note to an agent carries them: one line, without quotes or brackets, so that they can neither
/// close the quotes AgentMux puts around them nor look like its own words about who set an initiative.
pub fn plain(text: &str) -> String {
    let kept: String = text.chars().filter(|c| !NOTE_MARKS.contains(*c)).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a change asks for; a field left out stays.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub name: Option<String>,
    pub aim: Option<String>,
    pub signs: Option<String>,
    pub until_ms: Option<u64>,
    pub state: Option<InitiativeState>,
}

/// The initiatives of an agent, oldest first. A row this build cannot read is left out.
pub fn list(store: &Store, agent_id: &str) -> Vec<Initiative> {
    store.supervisor_initiative_list(agent_id).unwrap_or_default().iter().filter_map(|body| serde_json::from_str(body).ok()).collect()
}

fn save(store: &Store, initiative: &Initiative) -> Result<(), String> {
    let body = serde_json::to_string(initiative).map_err(|e| e.to_string())?;
    store.supervisor_initiative_put(&initiative.id, &initiative.agent_id, &body).map_err(|e| e.to_string())
}

/// Change the stored initiative `id` as it is now, in one step: what another writer did in the meantime is kept. What a
/// look or a turn found out is written this way, since the person or an agent may end or rewrite one while it is looked at.
pub fn update(store: &Store, id: &str, edit: impl FnOnce(&mut Initiative)) {
    let done = store.supervisor_initiative_update(id, |body| {
        let mut initiative: Initiative = serde_json::from_str(body).ok()?;
        edit(&mut initiative);
        serde_json::to_string(&initiative).ok()
    });
    if let Err(e) = done {
        tracing::warn!(id = %id, error = %e, "supervisor: could not update an initiative");
    }
}

/// Store an initiative whole, over what is stored.
pub fn keep(store: &Store, initiative: &Initiative) {
    if let Err(e) = save(store, initiative) {
        tracing::warn!(agent = %initiative.agent_id, error = %e, "supervisor: could not store an initiative");
    }
}

fn active_count(all: &[Initiative], now_ms: u64) -> usize {
    all.iter().filter(|i| i.live(now_ms)).count()
}

/// An end time that has passed would hide the initiative the moment it is saved, with a success for an answer: it is most
/// often one given in seconds. Zero is no end.
fn ends_later(until_ms: u64, now_ms: u64) -> Result<u64, String> {
    if until_ms != 0 && until_ms <= now_ms {
        return Err("INVALID_ARG: until_ms is in the past; it is a time in unix milliseconds, or 0 for no end".to_string());
    }
    Ok(until_ms)
}

/// Add an initiative to `agent_id`, set by `actor`.
pub fn add(store: &Store, agent_id: &str, actor: SetBy, change: Change) -> Result<Initiative, String> {
    let now_ms = actor.at_ms;
    let initiative = Initiative {
        id: uuid::Uuid::new_v4().to_string(),
        agent_id: agent_id.to_string(),
        name: field(change.name.as_deref().unwrap_or(""), "name", NAME_MAX, true)?,
        aim: field(change.aim.as_deref().unwrap_or(""), "aim", AIM_MAX, true)?,
        signs: field(change.signs.as_deref().unwrap_or(""), "signs", SIGNS_MAX, false)?,
        until_ms: ends_later(change.until_ms.unwrap_or(0), now_ms)?,
        state: InitiativeState::Active,
        held: actor.rank,
        changed_by: None,
        paused_by: None,
        set_by: actor,
        finding: None,
        finding_why: String::new(),
        finding_at_ms: 0,
        reminded_at_ms: 0,
        ran_since_reminder: false,
        unproductive: 0,
    };
    if active_count(&list(store, agent_id), now_ms) >= ACTIVE_MAX {
        return Err(format!("LIMIT: an agent has at most {ACTIVE_MAX} active initiatives; pause or end one first"));
    }
    save(store, &initiative)?;
    Ok(initiative)
}

/// Change, pause, resume or end the initiative `id` of `agent_id`.
pub fn change(store: &Store, agent_id: &str, id: &str, actor: &SetBy, change: Change) -> Result<Initiative, String> {
    let all = list(store, agent_id);
    let mut initiative = all.iter().find(|i| i.id == id).cloned().ok_or_else(|| "NOT_FOUND: that agent has no initiative with this id".to_string())?;
    may_change(initiative.held, actor.rank)?;
    // What a higher rank paused stays where it can be seen: a lower one may not resume it, end it or give it an end.
    let above = initiative.paused_by.filter(|by| initiative.state == InitiativeState::Paused && *by > actor.rank);
    let lifts = change.state.is_some_and(|state| state != InitiativeState::Paused);
    let ends = change.until_ms.is_some_and(|until| until != 0 && until != initiative.until_ms);
    if let Some(by) = above.filter(|_| lifts || ends) {
        return Err(format!("SET_BY_HIGHER: {} paused this initiative, so only that rank or a higher one can resume or end it", by.word()));
    }
    if initiative.state == InitiativeState::Ended {
        return Err("INVALID_ARG: it has ended; add a new one".to_string());
    }
    let now_ms = actor.at_ms;
    let was_live = initiative.live(now_ms);
    let words = |i: &Initiative| (i.name.clone(), i.aim.clone(), i.signs.clone());
    let was = words(&initiative);
    let until_was = initiative.until_ms;
    if let Some(name) = &change.name {
        initiative.name = field(name, "name", NAME_MAX, true)?;
    }
    if let Some(aim) = &change.aim {
        initiative.aim = field(aim, "aim", AIM_MAX, true)?;
    }
    if let Some(signs) = &change.signs {
        initiative.signs = field(signs, "signs", SIGNS_MAX, false)?;
    }
    // A save that carries the stored end time unchanged says nothing new about it.
    if let Some(until_ms) = change.until_ms.filter(|until| *until != initiative.until_ms) {
        initiative.until_ms = ends_later(until_ms, now_ms)?;
    }
    if let Some(state) = change.state {
        let paused = initiative.state == InitiativeState::Paused;
        initiative.paused_by = (state == InitiativeState::Paused).then(|| initiative.paused_by.filter(|_| paused).map_or(actor.rank, |by| by.max(actor.rank)));
        initiative.state = state;
    }
    if !was_live && initiative.live(now_ms) && active_count(&all, now_ms) >= ACTIVE_MAX {
        return Err(format!("LIMIT: an agent has at most {ACTIVE_MAX} active initiatives; pause or end one first"));
    }
    // New words or a new end make it the actor's to hold, and so does ending it. Pausing or resuming does not.
    let rewritten = words(&initiative) != was || initiative.until_ms != until_was;
    if rewritten {
        let another = actor.rank != initiative.set_by.rank || actor.by != initiative.set_by.by;
        initiative.changed_by = another.then(|| actor.clone());
    }
    // A change is a fresh start: what was found about the old words, and the reminders they got, no longer count.
    (initiative.finding, initiative.finding_at_ms, initiative.unproductive) = (None, 0, 0);
    initiative.finding_why.clear();
    if rewritten || change.state == Some(InitiativeState::Ended) {
        initiative.held = initiative.held.max(actor.rank);
    }
    save(store, &initiative)?;
    Ok(initiative)
}

/// The part of an agent's archive that carries its initiatives, so a move takes them.
pub const ARCHIVE_PART: &str = "initiatives.json";

/// What an archive of the agent carries: those that have not ended, without what the last look found here. `None` for an agent
/// that never had one; empty when all it had have ended, which the arriving side has to hear too.
pub fn carried(store: &Store, agent_id: &str) -> Option<Vec<Initiative>> {
    let all = list(store, agent_id);
    (!all.is_empty()).then(|| all.into_iter().filter(|i| i.state != InitiativeState::Ended).map(Initiative::forgetting_finding).collect())
}

/// Keep what an archive carried for the agent that arrived. One kept here from before and not in it has ended since. The
/// limits hold here too.
pub fn arrive(store: &Store, agent_id: &str, body: &[u8], now_ms: u64) -> Result<(), String> {
    let mut carried: Vec<Initiative> = serde_json::from_slice(body).map_err(|e| format!("they could not be read: {e}"))?;
    // All of it is checked before anything here changes.
    for one in &mut carried {
        one.name = field(&one.name, "name", NAME_MAX, true)?;
        one.aim = field(&one.aim, "aim", AIM_MAX, true)?;
        one.signs = field(&one.signs, "signs", SIGNS_MAX, false)?;
    }
    for mut stale in list(store, agent_id).into_iter().filter(|i| !carried.iter().any(|c| c.id == i.id)) {
        stale.state = InitiativeState::Ended;
        save(store, &stale)?;
    }
    let mut active = 0;
    for one in carried {
        let mut one = one.forgetting_finding();
        // By the other computer's clock: never later than now by this one.
        one.reminded_at_ms = one.reminded_at_ms.min(now_ms);
        one.agent_id = agent_id.to_string();
        if one.live(now_ms) {
            active += 1;
            if active > ACTIVE_MAX {
                one.state = InitiativeState::Paused;
            }
        }
        save(store, &one)?;
    }
    Ok(())
}

pub fn clock(store: &Store, agent_id: &str) -> LookClock {
    store.supervisor_initiative_look(agent_id).ok().flatten().and_then(|body| serde_json::from_str(&body).ok()).unwrap_or_default()
}

pub fn keep_clock(store: &Store, agent_id: &str, clock: &LookClock) {
    let Ok(body) = serde_json::to_string(clock) else { return };
    if let Err(e) = store.supervisor_initiative_look_put(agent_id, &body) {
        tracing::warn!(agent = %agent_id, error = %e, "supervisor: could not store its look clock");
    }
}

#[cfg(test)]
#[path = "initiative_tests.rs"]
mod tests;
