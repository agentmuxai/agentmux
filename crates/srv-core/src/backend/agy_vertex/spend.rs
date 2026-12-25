//! Local Vertex estimate and reservation primitives.
//!
//! This module deliberately has no provider or network calls. The gate uses a
//! preflight estimate before sending an ACP prompt and settles it with the
//! usage reported after the turn.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use crate::backend::agy_vertex::usage::TurnUsage;
use crate::backend::storage::store::Store;

const MILLION: f64 = 1_000_000.0;
pub const DEFAULT_MONTHLY_CAP_USD: f64 = 150.0;
pub const SETTING_MONTHLY_CAP_USD: &str = "agy:vertex:monthly_cap_usd";
pub const SETTING_OWNER_CONFIRMED: &str = "agy:vertex:owner_confirmed";
pub const SETTING_CONFIRMED_PROJECT: &str = "agy:vertex:confirmed_project";

/// Source: https://cloud.google.com/vertex-ai/generative-ai/pricing (read 2026-12-25): the standard, global, text
/// prices, per million tokens, with reasoning billed as output. Maintained by the AgentMux model-catalog owner; a
/// price change requires a new source date and review before a model is added or updated.
pub const GOOGLE_VERTEX_PRICING_SOURCE: &str = "https://cloud.google.com/vertex-ai/generative-ai/pricing";
pub const GOOGLE_VERTEX_PRICING_READ_DATE: &str = "2026-12-25";
const PRICE_TABLE_VERSION: &str = "google-vertex-global-2026-12-25";
/// The first release of the gate booked every turn at one million output tokens and never settled it with what was used, so
/// what a ledger written under this version holds was never spend: a load drops it (see `load_persisted_from_connection`).
/// Rows of any other version are kept, so a later price update does not erase a month's real spend.
const DISCARDED_VERSION: &str = "google-vertex-global-2026-12-18";

pub const GEMINI_4_NEON: &str = "gemini-4-neon";
pub const GEMINI_4_HYDROGEN: &str = "gemini-4-hydrogen";
pub const GEMINI_4_ARGON: &str = "gemini-4-argon";

/// The model calls a turn is booked for before its real usage is known: an agent turn reads its conversation again
/// after each tool result.
const CALLS_PER_TURN: u64 = 3;
/// The tokens a turn is expected to write, thinking included.
const TURN_OUTPUT_TOKENS: u64 = 8_000;

/// Google's standard prices for what agy offers on Vertex, `(model, input, cached input, output)` in dollars per million
/// tokens. Gemini 3.6 to 3.8 Flash are at the price that holds from 2027-01-01 (half of it until then), and 3.1 Pro at its
/// price above 200K tokens of context, so a booking is not under the bill for them. Cache writes are not priced by the page
/// before 2027-01-12 (and for two models only): they are booked at the input price.
const PRICES: [(&str, f64, f64, f64); 14] = [
    (GEMINI_4_NEON, 3.0, 0.15, 15.0),
    (GEMINI_4_HYDROGEN, 1.5, 0.075, 7.5),
    (GEMINI_4_ARGON, 4.0, 0.20, 20.0),
    ("gemini-4-carbon", 4.0, 0.20, 20.0),
    ("gemini-helium", 1.5, 0.075, 7.5),
    ("gemini-3.8-flash", 1.5, 0.15, 7.5),
    ("gemini-3.7-flash", 1.5, 0.15, 7.5),
    ("gemini-3.6-flash", 1.5, 0.15, 7.5),
    ("gemini-3.5-flash", 1.5, 0.15, 9.0),
    ("gemini-3.5-flash-medium", 1.5, 0.15, 9.0),
    ("gemini-3.5-flash-low", 1.5, 0.15, 9.0),
    ("gemini-3.1-pro-low-thinking", 4.0, 0.40, 18.0),
    ("gemini-3.1-flash-lite", 0.25, 0.025, 1.5),
    ("gemini-3.1-flash-lite-preview", 0.25, 0.025, 1.5),
];

/// What a Gemini model without a listed price here is booked at, `(input, cached input, output)`: each the highest Google
/// lists for any Gemini model, so no listed model costs more in any part (input and output are Gemini Titanium's, cached
/// input is 3.1 Pro's). `gemini-3-flash-preview` (no standard output price on the page) and the orchestrator are two
/// models without one.
const UNLISTED_GEMINI_USD_PER_MILLION: (f64, f64, f64) = (6.0, 0.40, 30.0);

#[derive(Clone, Debug, PartialEq)]
pub struct ModelPrice {
    pub model: String,
    pub input_usd_per_million: f64,
    pub cached_input_usd_per_million: f64,
    pub output_usd_per_million: f64,
    /// The output a turn on this model is booked for.
    pub turn_output_tokens: u64,
}

impl ModelPrice {
    pub fn estimate_usd(&self, input_tokens: u64, output_tokens: u64) -> f64 {
        input_tokens as f64 * self.input_usd_per_million / MILLION
            + output_tokens as f64 * self.output_usd_per_million / MILLION
    }

    /// What a turn that used `usage` costs: fresh input and cache writes at the input price, cached reads at the cached
    /// price, output (reasoning included) at the output price.
    pub fn usage_usd(&self, usage: &TurnUsage) -> f64 {
        self.estimate_usd(usage.input_tokens.saturating_add(usage.cached_write_tokens), usage.output_tokens)
            + usage.cached_read_tokens as f64 * self.cached_input_usd_per_million / MILLION
    }
}

fn is_gemini(model: &str) -> bool {
    model.trim().to_ascii_lowercase().starts_with("gemini")
}

/// Whether a turn on `model` can be booked (a Gemini model), for a caller that picks a model.
pub fn can_price(model: &str) -> bool {
    PriceTable::google_vertex_global().can_price(model)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PriceTable {
    models: HashMap<String, ModelPrice>,
}

impl PriceTable {
    pub fn google_vertex_global() -> Self {
        let mut table = Self::default();
        for (model, input_usd_per_million, cached_input_usd_per_million, output_usd_per_million) in PRICES {
            table.insert(ModelPrice {
                model: model.to_string(),
                input_usd_per_million,
                cached_input_usd_per_million,
                output_usd_per_million,
                turn_output_tokens: TURN_OUTPUT_TOKENS,
            });
        }
        table
    }

    pub fn insert(&mut self, price: ModelPrice) {
        self.models.insert(price.model.clone(), price);
    }

    pub fn get(&self, model: &str) -> Option<&ModelPrice> {
        self.models.get(model)
    }

    /// The price a turn on `model` is booked at: its own, else (for a Gemini model Google lists no standard price
    /// for) the highest in the table. `None` for anything that is not a Gemini model: the credit does not cover
    /// third-party models.
    pub fn price_for(&self, model: &str) -> Option<ModelPrice> {
        if let Some(price) = self.get(model) {
            return Some(price.clone());
        }
        if !is_gemini(model) {
            return None;
        }
        tracing::warn!(model, "Vertex spend: no listed price for this Gemini model, booking it at the price of the dearest one Google lists");
        Some(ModelPrice {
            model: model.to_string(),
            input_usd_per_million: UNLISTED_GEMINI_USD_PER_MILLION.0,
            cached_input_usd_per_million: UNLISTED_GEMINI_USD_PER_MILLION.1,
            output_usd_per_million: UNLISTED_GEMINI_USD_PER_MILLION.2,
            turn_output_tokens: TURN_OUTPUT_TOKENS,
        })
    }

    /// What a turn on `model` that used `usage` costs.
    pub fn usage_usd(&self, model: &str, usage: &TurnUsage) -> Option<f64> {
        self.price_for(model).map(|price| price.usage_usd(usage))
    }

    /// Whether a turn on `model` can be booked at all, with no log line.
    pub fn can_price(&self, model: &str) -> bool {
        self.get(model).is_some() || is_gemini(model)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreflightEstimate {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_usd: f64,
}

pub fn preflight_estimate(
    price_table: &PriceTable,
    model: &str,
    prompt_tokens: u64,
    startup_context_tokens: u64,
    previous_input_tokens: Option<u64>,
) -> Option<PreflightEstimate> {
    let price = price_table.price_for(model)?;
    let context_tokens = previous_input_tokens.unwrap_or(startup_context_tokens);
    let input_tokens = context_tokens.saturating_add(prompt_tokens).saturating_mul(CALLS_PER_TURN);
    Some(PreflightEstimate {
        input_tokens,
        output_tokens: price.turn_output_tokens,
        estimated_usd: price.estimate_usd(input_tokens, price.turn_output_tokens),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reservation {
    pub id: u64,
    pub project: String,
    pub month: String,
    /// The model the turn runs on, which its real usage is priced at.
    pub model: String,
    pub estimate: PreflightEstimate,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LedgerEntry {
    pub estimated_usd: f64,
    pub settled_usd: f64,
    pub active_usd: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ReserveError {
    UnknownProject,
    OwnerConfirmationRequired,
    CapExceeded { cap_usd: f64, used_usd: f64, requested_usd: f64 },
}

impl fmt::Display for ReserveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownProject => write!(f, "Google Cloud project is unavailable"),
            Self::OwnerConfirmationRequired => write!(
                f,
                "billing guardrails require owner confirmation; in Settings set agy:vertex:owner_confirmed=true and add this project to agy:vertex:confirmed_project"
            ),
            Self::CapExceeded { cap_usd, used_usd, requested_usd } => write!(
                f,
                "the local Vertex estimate would exceed the ${cap_usd:.2} monthly cap (used ${used_usd:.2}, requested ${requested_usd:.2})"
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Settlement {
    Actual { usd: f64 },
    Estimated { usd: f64 },
    UnknownModel { usd: f64 },
}

#[derive(Debug, Default)]
pub struct Ledger {
    entries: HashMap<(String, String), LedgerEntry>,
    reservations: HashMap<u64, Reservation>,
    next_id: u64,
}

static PROCESS_LEDGER: OnceLock<Mutex<Ledger>> = OnceLock::new();
static CONFIG: OnceLock<Arc<crate::backend::wconfig::ConfigState>> = OnceLock::new();
static STORE: OnceLock<Arc<Store>> = OnceLock::new();
static PERSISTENCE_LOADED: OnceLock<()> = OnceLock::new();

fn process_ledger() -> &'static Mutex<Ledger> {
    PROCESS_LEDGER.get_or_init(|| Mutex::new(Ledger::default()))
}

fn utc_month() -> String {
    chrono::Utc::now().format("%Y-%m").to_string()
}

pub fn install_config(config: Arc<crate::backend::wconfig::ConfigState>) {
    let _ = CONFIG.set(config);
}

pub fn install_store(store: Option<Arc<Store>>) {
    if let Some(store) = store {
        let _ = STORE.set(store);
    }
}

fn ensure_schema(conn: &rusqlite::Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS db_agy_vertex_spend (
            project TEXT NOT NULL,
            month TEXT NOT NULL,
            estimated_usd REAL NOT NULL,
            settled_usd REAL NOT NULL,
            active_usd REAL NOT NULL,
            price_table_version TEXT NOT NULL,
            PRIMARY KEY (project, month)
        );
        CREATE TABLE IF NOT EXISTS db_agy_vertex_reservations (
            id INTEGER PRIMARY KEY,
            project TEXT NOT NULL,
            month TEXT NOT NULL,
            estimated_usd REAL NOT NULL,
            input_tokens INTEGER NOT NULL,
            output_tokens INTEGER NOT NULL,
            price_table_version TEXT NOT NULL
        );",
    )
}

fn load_persisted(ledger: &mut Ledger) -> Result<(), rusqlite::Error> {
    let Some(store) = STORE.get() else {
        return Err(rusqlite::Error::InvalidQuery);
    };
    let mut conn = store.conn().lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    load_persisted_from_connection(&mut conn, ledger)
}

fn load_persisted_from_connection(
    conn: &mut rusqlite::Connection,
    ledger: &mut Ledger,
) -> Result<(), rusqlite::Error> {
    ensure_schema(conn)?;
    let mut dropped = 0usize;
    for (project, month, entry, version) in stored_entries(conn)? {
        if version == DISCARDED_VERSION {
            dropped += 1;
        } else {
            ledger.entries.insert((project, month), entry);
        }
    }
    for (project, month, estimate, version) in stored_reservations(conn)? {
        if version == DISCARDED_VERSION {
            dropped += 1;
            continue;
        }
        let entry = ledger.entries.entry((project.clone(), month.clone())).or_default();
        entry.active_usd = (entry.active_usd - estimate.estimated_usd).max(0.0);
        entry.estimated_usd = (entry.estimated_usd - estimate.estimated_usd).max(0.0);
        entry.settled_usd += estimate.estimated_usd;
    }
    if dropped > 0 {
        tracing::warn!(dropped, version = DISCARDED_VERSION, "Vertex spend: bookings made at the full-output estimate were dropped");
    }
    persist_locked(conn, ledger)
}

type StoredEntry = (String, String, LedgerEntry, String);
type StoredReservation = (String, String, PreflightEstimate, String);

fn stored_entries(conn: &rusqlite::Connection) -> Result<Vec<StoredEntry>, rusqlite::Error> {
    let mut statement = conn.prepare(
        "SELECT project, month, estimated_usd, settled_usd, active_usd, price_table_version
         FROM db_agy_vertex_spend",
    )?;
    let rows = statement
        .query_map([], |row| {
            let entry = LedgerEntry { estimated_usd: row.get::<_, f64>(2)?, settled_usd: row.get::<_, f64>(3)?, active_usd: row.get::<_, f64>(4)? };
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, entry, row.get::<_, String>(5)?))
        })?
        .collect::<Result<Vec<_>, _>>();
    rows
}

fn stored_reservations(conn: &rusqlite::Connection) -> Result<Vec<StoredReservation>, rusqlite::Error> {
    let mut statement = conn.prepare(
        "SELECT project, month, estimated_usd, input_tokens, output_tokens, price_table_version
         FROM db_agy_vertex_reservations",
    )?;
    let rows = statement
        .query_map([], |row| {
            let tokens = |index: usize| u64::try_from(row.get::<_, i64>(index)?).map_err(|_| rusqlite::Error::InvalidQuery);
            let estimate = PreflightEstimate { input_tokens: tokens(3)?, output_tokens: tokens(4)?, estimated_usd: row.get::<_, f64>(2)? };
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, estimate, row.get::<_, String>(5)?))
        })?
        .collect::<Result<Vec<_>, _>>();
    rows
}

fn persist_locked(
    conn: &mut rusqlite::Connection,
    ledger: &Ledger,
) -> Result<(), rusqlite::Error> {
    ensure_schema(conn)?;
    let tx = conn.transaction()?;
    tx.execute_batch("DELETE FROM db_agy_vertex_spend; DELETE FROM db_agy_vertex_reservations;")?;
    for ((project, month), entry) in &ledger.entries {
        tx.execute(
            "INSERT INTO db_agy_vertex_spend
             (project, month, estimated_usd, settled_usd, active_usd, price_table_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                project,
                month,
                entry.estimated_usd,
                entry.settled_usd,
                entry.active_usd,
                PRICE_TABLE_VERSION
            ],
        )?;
    }
    for reservation in ledger.reservations.values() {
        let id = i64::try_from(reservation.id).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let input_tokens =
            i64::try_from(reservation.estimate.input_tokens).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let output_tokens =
            i64::try_from(reservation.estimate.output_tokens).map_err(|_| rusqlite::Error::InvalidQuery)?;
        tx.execute(
            "INSERT INTO db_agy_vertex_reservations
             (id, project, month, estimated_usd, input_tokens, output_tokens, price_table_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                id,
                reservation.project,
                reservation.month,
                reservation.estimate.estimated_usd,
                input_tokens,
                output_tokens,
                PRICE_TABLE_VERSION
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn persist(ledger: &Ledger) -> Result<(), rusqlite::Error> {
    let Some(store) = STORE.get() else {
        return Err(rusqlite::Error::InvalidQuery);
    };
    let mut conn = store.conn().lock().map_err(|_| rusqlite::Error::InvalidQuery)?;
    persist_locked(&mut conn, ledger)
}

fn ensure_loaded(ledger: &mut Ledger) -> bool {
    if PERSISTENCE_LOADED.get().is_some() {
        return true;
    }
    if PERSISTENCE_LOADED.get().is_none() {
        match load_persisted(ledger) {
            Ok(()) => {
                let _ = PERSISTENCE_LOADED.set(());
                return true;
            }
            Err(error) => tracing::error!(%error, "Vertex spend ledger could not be loaded"),
        }
    }
    false
}

/// Whether the person confirmed `project` for the billing guardrails: `get` reads one of the settings. The confirmed
/// projects are a list, so that agents billing two projects do not take each other's confirmation away; one name alone is
/// what an earlier build stored.
pub(crate) fn confirmed_for<'a>(get: impl Fn(&str) -> Option<&'a serde_json::Value>, project: &str) -> bool {
    let named = |value: &serde_json::Value| value.as_str() == Some(project);
    get(SETTING_OWNER_CONFIRMED).and_then(serde_json::Value::as_bool).unwrap_or(false)
        && get(SETTING_CONFIRMED_PROJECT).is_some_and(|stored| stored.as_array().map_or_else(|| named(stored), |all| all.iter().any(named)))
}

/// The refusal `reserve_prompt` would give a prompt billed to `project` because the guardrails are not confirmed for it, or
/// `None` when they are. For a prompt that is queued before it can be reserved (the session is not open yet): the sender is told
/// at once, not "delivered" and then refused when the queue flushes.
pub fn confirmation_error(project: &str) -> Option<String> {
    let confirmed = CONFIG.get().is_some_and(|config| {
        let settings = config.get_settings();
        confirmed_for(|key| settings.extra.get(key), project)
    });
    (!confirmed).then(|| unconfirmed(project))
}

fn unconfirmed(project: &str) -> String {
    format!("{} (the project is {project})", ReserveError::OwnerConfirmationRequired)
}

/// Reserve the conservative preflight estimate for one agy Vertex prompt.
///
/// The ledger is persisted in srv's SQLite store. Settings must still disclose
/// that use of the same Google Cloud project outside this installation is not
/// visible here.
pub fn reserve_prompt(
    project: &str,
    model: &str,
    prompt_tokens: u64,
    context_tokens: Option<u64>,
    first_prompt: bool,
) -> Result<u64, String> {
    let config = CONFIG.get().ok_or_else(|| ReserveError::OwnerConfirmationRequired.to_string())?;
    let settings = config.get_settings();
    let cap_usd = settings
        .extra
        .get(SETTING_MONTHLY_CAP_USD)
        .and_then(serde_json::Value::as_f64)
        .filter(|cap| cap.is_finite() && *cap >= 0.0)
        .unwrap_or(DEFAULT_MONTHLY_CAP_USD);
    if !confirmed_for(|key| settings.extra.get(key), project) {
        return Err(unconfirmed(project));
    }
    let table = PriceTable::google_vertex_global();
    let estimate = preflight_estimate(
        &table,
        model,
        prompt_tokens,
        context_tokens.unwrap_or_default(),
        (!first_prompt).then_some(context_tokens.unwrap_or_default()),
    )
    .ok_or_else(|| format!("Vertex spend estimate is unavailable for model {model}: the Google credit covers Gemini models only, so pick a Gemini model"))?;
    let mut ledger = process_ledger().lock().map_err(|_| "Vertex spend ledger is unavailable".to_string())?;
    if !ensure_loaded(&mut ledger) {
        return Err("Vertex spend ledger storage is unavailable".to_string());
    }
    let result = ledger
        .reserve(project, &utc_month(), model, estimate, cap_usd)
        .map(|reservation| reservation.id)
        .map_err(|error| error.to_string());
    if let Ok(reservation_id) = result {
        if let Err(error) = persist(&ledger) {
            let _ = ledger.release(reservation_id);
            tracing::error!(%error, "Vertex spend reservation could not be persisted");
            return Err("Vertex spend ledger storage is unavailable".to_string());
        }
        return Ok(reservation_id);
    }
    result
}

/// Settle a reservation with what the turn used (input and output tokens), or with its estimate when the harness
/// reported nothing (a turn that was ended from outside, an answer without usage).
pub fn settle_prompt(reservation_id: u64, usage: Option<TurnUsage>) {
    if let Ok(mut ledger) = process_ledger().lock() {
        if !ensure_loaded(&mut ledger) {
            tracing::error!("Vertex spend ledger unavailable while settling reservation");
            return;
        }
        let table = PriceTable::google_vertex_global();
        if let Some(settlement) = ledger.settle(reservation_id, usage, &table) {
            tracing::info!(?settlement, ?usage, "Vertex spend: a turn was settled");
        }
        if let Err(error) = persist(&ledger) {
            tracing::error!(%error, "Vertex spend settlement could not be persisted");
        }
    }
}

pub fn release_prompt(reservation_id: u64) {
    if let Ok(mut ledger) = process_ledger().lock() {
        if !ensure_loaded(&mut ledger) {
            tracing::error!("Vertex spend ledger unavailable while releasing reservation");
            return;
        }
        let _ = ledger.release(reservation_id);
        if let Err(error) = persist(&ledger) {
            tracing::error!(%error, "Vertex spend release could not be persisted");
        }
    }
}

impl Ledger {
    pub fn reserve(
        &mut self,
        project: &str,
        month: &str,
        model: &str,
        estimate: PreflightEstimate,
        cap_usd: f64,
    ) -> Result<Reservation, ReserveError> {
        if project.trim().is_empty() || month.trim().is_empty() {
            return Err(ReserveError::UnknownProject);
        }

        let key = (project.to_string(), month.to_string());
        let entry = self.entries.entry(key).or_insert(LedgerEntry {
            estimated_usd: 0.0,
            settled_usd: 0.0,
            active_usd: 0.0,
        });
        let used_usd = entry.settled_usd + entry.active_usd;
        if used_usd + estimate.estimated_usd > cap_usd {
            return Err(ReserveError::CapExceeded {
                cap_usd,
                used_usd,
                requested_usd: estimate.estimated_usd,
            });
        }
        self.next_id = self.next_id.saturating_add(1);
        let reservation = Reservation {
            id: self.next_id,
            project: project.to_string(),
            month: month.to_string(),
            model: model.to_string(),
            estimate,
        };
        entry.estimated_usd += estimate.estimated_usd;
        entry.active_usd += estimate.estimated_usd;
        self.reservations.insert(reservation.id, reservation.clone());
        Ok(reservation)
    }

    pub fn settle(
        &mut self,
        reservation_id: u64,
        actual: Option<TurnUsage>,
        price_table: &PriceTable,
    ) -> Option<Settlement> {
        let reservation = self.reservations.remove(&reservation_id)?;
        let key = (reservation.project, reservation.month);
        let entry = self.entries.get_mut(&key)?;
        entry.active_usd -= reservation.estimate.estimated_usd;
        let settlement = match actual.and_then(|usage| price_table.usage_usd(&reservation.model, &usage)) {
            Some(usd) => Settlement::Actual { usd },
            None if actual.is_some() => Settlement::UnknownModel { usd: reservation.estimate.estimated_usd },
            None => Settlement::Estimated { usd: reservation.estimate.estimated_usd },
        };
        entry.settled_usd += match settlement {
            Settlement::Actual { usd } | Settlement::Estimated { usd } | Settlement::UnknownModel { usd } => usd,
        };
        Some(settlement)
    }

    pub fn release(&mut self, reservation_id: u64) -> Option<Reservation> {
        let reservation = self.reservations.remove(&reservation_id)?;
        let key = (reservation.project.clone(), reservation.month.clone());
        let entry = self.entries.get_mut(&key)?;
        entry.active_usd -= reservation.estimate.estimated_usd;
        entry.estimated_usd -= reservation.estimate.estimated_usd;
        Some(reservation)
    }

    pub fn entry(&self, project: &str, month: &str) -> Option<&LedgerEntry> {
        self.entries.get(&(project.to_string(), month.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> PriceTable {
        let mut table = PriceTable::default();
        table.insert(ModelPrice {
            model: "vertex-test".to_string(),
            input_usd_per_million: 1.0,
            cached_input_usd_per_million: 0.1,
            output_usd_per_million: 2.0,
            turn_output_tokens: 100,
        });
        table
    }

    /// A turn on `vertex-test` with 125 tokens in one pass: booked for three passes and 100 tokens out, $0.000575.
    fn estimate() -> PreflightEstimate {
        preflight_estimate(&table(), "vertex-test", 25, 100, None).unwrap()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    fn usage(input: u64, cached_read: u64, output: u64) -> TurnUsage {
        TurnUsage { input_tokens: input, cached_read_tokens: cached_read, cached_write_tokens: 0, output_tokens: output }
    }

    #[test]
    fn preflight_uses_startup_context_for_the_first_prompt_and_books_a_turn_not_a_million_tokens() {
        let estimate = estimate();
        assert_eq!((estimate.input_tokens, estimate.output_tokens), (125 * CALLS_PER_TURN, 100));
        assert!(near(estimate.estimated_usd, 0.000575));
        let real = preflight_estimate(&PriceTable::google_vertex_global(), GEMINI_4_ARGON, 1_000, 40_000, None).unwrap();
        assert_eq!(real.output_tokens, TURN_OUTPUT_TOKENS, "not the model's whole output limit");
        assert!(real.estimated_usd < 1.0, "a 40K-token turn on the dearest model is under a dollar: {}", real.estimated_usd);
    }

    #[test]
    fn preflight_uses_the_last_input_count_after_the_first_prompt() {
        let estimate = preflight_estimate(&table(), "vertex-test", 25, 100, Some(200)).unwrap();
        assert_eq!((estimate.input_tokens, estimate.output_tokens), (225 * CALLS_PER_TURN, 100));
    }

    #[test]
    fn models_that_are_not_gemini_cannot_be_estimated() {
        assert!(preflight_estimate(&table(), "missing", 1, 1, None).is_none());
        let google = PriceTable::google_vertex_global();
        for model in ["claude-opus-5-5", "claude-sonnet-5-5", ""] {
            assert!(!google.can_price(model), "{model:?} is not covered by the credit");
            assert!(preflight_estimate(&google, model, 1, 1, None).is_none());
        }
    }

    #[test]
    fn every_gemini_model_agy_offers_on_vertex_is_priced() {
        let google = PriceTable::google_vertex_global();
        let offered = [
            "gemini-4-carbon", "gemini-4-neon", "gemini-4-hydrogen", "gemini-4-argon", "gemini-3.8-flash", "gemini-3.7-flash",
            "gemini-3.6-flash", "gemini-3.5-flash-medium", "gemini-3.5-flash", "gemini-3.5-flash-low", "gemini-3.1-pro-low-thinking",
            "gemini-3.1-flash-lite-preview", "gemini-3.1-flash-lite", "gemini-helium",
        ];
        for model in offered {
            assert!(google.get(model).is_some(), "{model} has a listed price");
        }
        assert!(near(google.get("gemini-4-carbon").unwrap().output_usd_per_million, 20.0), "Carbon: $4 and $20 from December 1");
        assert!(near(google.get("gemini-3.5-flash").unwrap().input_usd_per_million, 1.5));
        assert!(near(google.get("gemini-3.1-flash-lite-preview").unwrap().output_usd_per_million, 1.5));
        assert!(near(google.get("gemini-3.1-flash-lite").unwrap().input_usd_per_million, 0.25), "not the dearest price");
        assert!(near(google.get("gemini-helium").unwrap().output_usd_per_million, 7.5));
    }

    #[test]
    fn a_gemini_model_without_a_listed_price_is_booked_at_the_highest_price_not_refused() {
        let google = PriceTable::google_vertex_global();
        for model in ["gemini-3-flash-preview", "gemini-pro-orchestrator", "Gemini-9-new"] {
            assert!(google.can_price(model));
            let price = google.price_for(model).unwrap();
            assert!(near(price.input_usd_per_million, UNLISTED_GEMINI_USD_PER_MILLION.0), "{model}");
            assert!(near(price.output_usd_per_million, 30.0), "{model}: Gemini Titanium's price, the dearest Google lists");
            assert!(preflight_estimate(&google, model, 10, 10, None).is_some());
        }
        for (model, _, _, _) in PRICES {
            let listed = google.get(model).unwrap();
            assert!(listed.input_usd_per_million <= UNLISTED_GEMINI_USD_PER_MILLION.0, "{model}");
            assert!(listed.cached_input_usd_per_million <= UNLISTED_GEMINI_USD_PER_MILLION.1, "{model}");
            assert!(listed.output_usd_per_million <= UNLISTED_GEMINI_USD_PER_MILLION.2, "{model}");
        }
    }

    #[test]
    fn google_table_keeps_its_source_and_the_first_three_prices() {
        let table = PriceTable::google_vertex_global();
        assert_eq!(table.get(GEMINI_4_NEON).unwrap().input_usd_per_million, 3.0);
        assert_eq!(table.get(GEMINI_4_NEON).unwrap().output_usd_per_million, 15.0);
        assert_eq!(table.get(GEMINI_4_HYDROGEN).unwrap().input_usd_per_million, 1.5);
        assert_eq!(table.get(GEMINI_4_HYDROGEN).unwrap().output_usd_per_million, 7.5);
        assert_eq!(table.get(GEMINI_4_ARGON).unwrap().input_usd_per_million, 4.0);
        assert_eq!(table.get(GEMINI_4_ARGON).unwrap().output_usd_per_million, 20.0);
        assert!(table.get("unverified-model").is_none());
        assert_eq!(GOOGLE_VERTEX_PRICING_READ_DATE, "2026-12-25");
        assert!(GOOGLE_VERTEX_PRICING_SOURCE.starts_with("https://"));
    }

    #[test]
    fn reservations_include_active_estimates_and_settle_actual_usage() {
        let mut ledger = Ledger::default();
        let estimate = estimate();
        let reservation = ledger.reserve("project-a", "2026-12", "vertex-test", estimate, 0.001).unwrap();
        assert!(ledger.reserve("project-a", "2026-12", "vertex-test", estimate, 0.001).is_err());
        assert!(near(ledger.entry("project-a", "2026-12").unwrap().active_usd, 0.000575));
        assert_eq!(ledger.settle(reservation.id, Some(usage(125, 0, 50)), &table()), Some(Settlement::Actual { usd: 0.000225 }));
        let entry = ledger.entry("project-a", "2026-12").unwrap();
        assert_eq!(entry.active_usd, 0.0);
        assert!(near(entry.settled_usd, 0.000225), "what was used, not what was booked");
    }

    #[test]
    fn a_turns_real_usage_is_priced_at_the_model_it_ran_on() {
        let google = PriceTable::google_vertex_global();
        let mut ledger = Ledger::default();
        let est = preflight_estimate(&google, "gemini-3.1-flash-lite-preview", 100, 1_000, None).unwrap();
        let booking = ledger.reserve("project-a", "2026-12", "gemini-3.1-flash-lite-preview", est, 100.0).unwrap();
        let settled = ledger.settle(booking.id, Some(usage(1_000_000, 0, 100_000)), &google);
        assert!(matches!(settled, Some(Settlement::Actual { usd }) if near(usd, 0.25 + 0.15)), "{settled:?}");
    }

    #[test]
    fn cached_reads_are_priced_at_the_cached_price_and_a_live_turn_costs_cents() {
        // The turn agy 1.6.1 reported on Gemini 4 Argon: 38926 fresh input, 36315 read from the cache, 603 output.
        let live = usage(38_926, 36_315, 603);
        let google = PriceTable::google_vertex_global();
        let cost = google.usage_usd(GEMINI_4_ARGON, &live).unwrap();
        let expected = 38_926.0 * 4.0 / 1e6 + 36_315.0 * 0.20 / 1e6 + 603.0 * 20.0 / 1e6;
        assert!(near(cost, expected), "{cost} against {expected}");
        assert!(cost < 0.25, "the booking was $20: {cost}");
        let all_fresh = google.usage_usd(GEMINI_4_ARGON, &usage(38_926 + 36_315, 0, 603)).unwrap();
        assert!(cost < all_fresh, "a cached read costs less than a fresh one");
        let written = TurnUsage { cached_write_tokens: 1_000, ..usage(0, 0, 0) };
        assert!(near(google.usage_usd(GEMINI_4_ARGON, &written).unwrap(), 1_000.0 * 4.0 / 1e6), "cache writes are booked at the input price");
    }

    #[test]
    fn missing_usage_settles_at_the_estimate_and_a_model_that_cannot_be_priced_is_distinct() {
        let mut ledger = Ledger::default();
        let estimate = estimate();
        let no_usage = ledger.reserve("project-a", "2026-12", "vertex-test", estimate, 0.01).unwrap();
        assert_eq!(ledger.settle(no_usage.id, None, &table()), Some(Settlement::Estimated { usd: estimate.estimated_usd }));
        let unknown_model = ledger.reserve("project-a", "2026-12", "unknown-model", estimate, 0.01).unwrap();
        assert_eq!(
            ledger.settle(unknown_model.id, Some(usage(125, 0, 50)), &table()),
            Some(Settlement::UnknownModel { usd: estimate.estimated_usd })
        );
        assert!(near(ledger.entry("project-a", "2026-12").unwrap().settled_usd, 2.0 * estimate.estimated_usd));
    }

    #[test]
    fn many_agents_at_once_cannot_book_past_the_cap() {
        let mut ledger = Ledger::default();
        let estimate = estimate();
        let cap = 2.5 * estimate.estimated_usd;
        let granted = (0..10).filter(|_| ledger.reserve("project-a", "2026-12", "vertex-test", estimate, cap).is_ok()).count();
        assert_eq!(granted, 2, "the active bookings of the agents count against the cap");
    }

    #[test]
    fn empty_project_or_month_is_rejected() {
        let mut ledger = Ledger::default();
        let estimate = preflight_estimate(&table(), "vertex-test", 1, 1, None).unwrap();
        assert_eq!(ledger.reserve("", "2026-12", "vertex-test", estimate, 1.0), Err(ReserveError::UnknownProject));
        assert_eq!(ledger.reserve("project-a", "", "vertex-test", estimate, 1.0), Err(ReserveError::UnknownProject));
    }

    #[test]
    fn release_returns_a_failed_send_reservation_without_charging_it() {
        let mut ledger = Ledger::default();
        let reservation = ledger.reserve("project-a", "2026-12", "vertex-test", estimate(), 0.001).unwrap();
        assert!(ledger.release(reservation.id).is_some());
        let entry = ledger.entry("project-a", "2026-12").unwrap();
        assert_eq!(entry.active_usd, 0.0);
        assert_eq!(entry.estimated_usd, 0.0);
        assert_eq!(entry.settled_usd, 0.0);
    }

    #[test]
    fn persisted_reservation_is_conservatively_settled_after_store_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vertex-ledger.db");
        let mut ledger = Ledger::default();
        let reservation = ledger.reserve("project-a", "2026-12", "vertex-test", estimate(), 1.0).unwrap();

        {
            let store = crate::backend::storage::store::Store::open(&path).unwrap();
            let mut conn = store.conn().lock().unwrap();
            persist_locked(&mut conn, &ledger).unwrap();
        }

        let reopened = crate::backend::storage::store::Store::open(&path).unwrap();
        let mut conn = reopened.conn().lock().unwrap();
        let mut restored = Ledger::default();
        load_persisted_from_connection(&mut conn, &mut restored).unwrap();
        let entry = restored.entry("project-a", "2026-12").unwrap();
        assert_eq!(restored.reservations.len(), 0);
        assert_eq!(entry.active_usd, 0.0);
        assert_eq!(entry.estimated_usd, 0.0);
        assert_eq!(entry.settled_usd, reservation.estimate.estimated_usd);
    }

    #[test]
    fn only_bookings_made_at_the_full_output_estimate_are_dropped_on_load_and_other_versions_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::backend::storage::store::Store::open(&dir.path().join("vertex-ledger.db")).unwrap();
        let mut conn = store.conn().lock().unwrap();
        ensure_schema(&conn).unwrap();
        // What the first release of the gate left: a month booked at full output, and a booking still open. Beside it a
        // month settled with real usage under a later table.
        conn.execute_batch(
            "INSERT INTO db_agy_vertex_spend VALUES ('project-a', '2026-12', 20.14, 0.0, 20.14, 'google-vertex-global-2026-12-18');
             INSERT INTO db_agy_vertex_spend VALUES ('project-a', '2026-11', 3.0, 3.0, 0.0, 'google-vertex-global-2026-12-18');
             INSERT INTO db_agy_vertex_spend VALUES ('project-a', '2027-01', 1.5, 1.5, 0.0, 'google-vertex-global-2027-01-01');
             INSERT INTO db_agy_vertex_reservations VALUES (1, 'project-a', '2026-12', 20.14, 36797, 1000000, 'google-vertex-global-2026-12-18');",
        )
        .unwrap();
        let mut restored = Ledger::default();
        load_persisted_from_connection(&mut conn, &mut restored).unwrap();
        assert!(restored.entry("project-a", "2026-12").is_none(), "no inflated booking is carried into the month");
        assert!(restored.entry("project-a", "2026-11").is_none());
        assert!(restored.reservations.is_empty());
        let kept = restored.entry("project-a", "2027-01").expect("real spend under another table is kept");
        assert!(near(kept.settled_usd, 1.5));
        let left: i64 = conn.query_row("SELECT COUNT(*) FROM db_agy_vertex_spend WHERE month != '2027-01'", [], |r| r.get(0)).unwrap();
        let open: i64 = conn.query_row("SELECT COUNT(*) FROM db_agy_vertex_reservations", [], |r| r.get(0)).unwrap();
        assert_eq!((left, open), (0, 0), "the store holds nothing of the full-output bookings after the load");
    }

    #[test]
    fn the_guardrails_are_confirmed_only_for_the_project_the_person_confirmed() {
        let settings = |confirmed: Option<bool>, project: Option<&str>| {
            let mut map = serde_json::Map::new();
            if let Some(confirmed) = confirmed {
                map.insert(SETTING_OWNER_CONFIRMED.into(), serde_json::json!(confirmed));
            }
            if let Some(project) = project {
                map.insert(SETTING_CONFIRMED_PROJECT.into(), serde_json::json!(project));
            }
            map
        };
        let is = |map: &serde_json::Map<String, serde_json::Value>, project: &str| confirmed_for(|key| map.get(key), project);
        assert!(is(&settings(Some(true), Some("p1")), "p1"));
        assert!(!is(&settings(Some(true), Some("p1")), "p2"), "another project is not confirmed");
        assert!(!is(&settings(Some(false), Some("p1")), "p1"), "a cleared confirmation is not one");
        assert!(!is(&settings(Some(true), None), "p1"), "no project confirmed");
        assert!(!is(&settings(None, None), "p1"), "nothing set");
        let mut two = settings(Some(true), None);
        two.insert(SETTING_CONFIRMED_PROJECT.into(), serde_json::json!(["p1", "p2"]));
        assert!(is(&two, "p1") && is(&two, "p2") && !is(&two, "p3"), "each confirmed project, and no other");
    }

    #[test]
    fn reservation_errors_explain_confirmation_and_cap_failures() {
        assert_eq!(
            ReserveError::OwnerConfirmationRequired.to_string(),
            "billing guardrails require owner confirmation; in Settings set agy:vertex:owner_confirmed=true and add this project to agy:vertex:confirmed_project"
        );
        assert_eq!(
            ReserveError::CapExceeded { cap_usd: 1.0, used_usd: 0.5, requested_usd: 0.75 }.to_string(),
            "the local Vertex estimate would exceed the $1.00 monthly cap (used $0.50, requested $0.75)"
        );
    }
}
