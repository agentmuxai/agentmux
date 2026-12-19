//! Local Vertex estimate and reservation primitives.
//!
//! This module deliberately has no provider or network calls. The gate uses a
//! preflight estimate before sending an ACP prompt and settles it with the
//! usage reported after the turn.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

const MILLION: f64 = 1_000_000.0;
pub const DEFAULT_MONTHLY_CAP_USD: f64 = 150.0;
pub const SETTING_MONTHLY_CAP_USD: &str = "agy:vertex:monthly_cap_usd";
pub const SETTING_OWNER_CONFIRMED: &str = "agy:vertex:owner_confirmed";
pub const SETTING_CONFIRMED_PROJECT: &str = "agy:vertex:confirmed_project";

/// Source: https://cloud.google.com/model-garden/pricing (read 2026-12-18).
/// Maintained by the AgentMux model-catalog owner; a price change requires a
/// new source date and review before a model is added or updated.
pub const GOOGLE_VERTEX_PRICING_SOURCE: &str = "https://cloud.google.com/model-garden/pricing";
pub const GOOGLE_VERTEX_PRICING_READ_DATE: &str = "2026-12-18";

pub const GEMINI_4_NEON: &str = "gemini-4-neon";
pub const GEMINI_4_HYDROGEN: &str = "gemini-4-hydrogen";
pub const GEMINI_4_ARGON: &str = "gemini-4-argon";

#[derive(Clone, Debug, PartialEq)]
pub struct ModelPrice {
    pub model: String,
    pub input_usd_per_million: f64,
    pub output_usd_per_million: f64,
    pub max_output_tokens: u64,
}

impl ModelPrice {
    pub fn estimate_usd(&self, input_tokens: u64, output_tokens: u64) -> f64 {
        input_tokens as f64 * self.input_usd_per_million / MILLION
            + output_tokens as f64 * self.output_usd_per_million / MILLION
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PriceTable {
    models: HashMap<String, ModelPrice>,
}

impl PriceTable {
    pub fn google_vertex_global() -> Self {
        let mut table = Self::default();
        for (model, input_usd_per_million, output_usd_per_million) in [
            (GEMINI_4_NEON, 3.0, 15.0),
            (GEMINI_4_HYDROGEN, 1.5, 7.5),
            (GEMINI_4_ARGON, 4.0, 20.0),
        ] {
            table.insert(ModelPrice {
                model: model.to_string(),
                input_usd_per_million,
                output_usd_per_million,
                max_output_tokens: 1_000_000,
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

    pub fn estimate_usd(&self, model: &str, input_tokens: u64, output_tokens: u64) -> Option<f64> {
        self.get(model).map(|price| price.estimate_usd(input_tokens, output_tokens))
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
    let price = price_table.get(model)?;
    let context_tokens = previous_input_tokens.unwrap_or(startup_context_tokens);
    let input_tokens = context_tokens.saturating_add(prompt_tokens);
    Some(PreflightEstimate {
        input_tokens,
        output_tokens: price.max_output_tokens,
        estimated_usd: price.estimate_usd(input_tokens, price.max_output_tokens),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reservation {
    pub id: u64,
    pub project: String,
    pub month: String,
    pub estimate: PreflightEstimate,
}

#[derive(Clone, Debug, PartialEq)]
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
                "billing guardrails require owner confirmation; in Settings set agy:vertex:owner_confirmed=true and agy:vertex:confirmed_project to this project"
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

fn process_ledger() -> &'static Mutex<Ledger> {
    PROCESS_LEDGER.get_or_init(|| Mutex::new(Ledger::default()))
}

fn utc_month() -> String {
    chrono::Utc::now().format("%Y-%m").to_string()
}

pub fn install_config(config: Arc<crate::backend::wconfig::ConfigState>) {
    let _ = CONFIG.set(config);
}

/// Reserve the conservative preflight estimate for one agy Vertex prompt.
///
/// The process-local ledger is intentionally conservative: it prevents concurrent
/// panes in this AgentMux process from passing the cap together. Settings must
/// disclose that use of the same Google Cloud project outside this process is
/// not visible here.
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
    let confirmed = settings.extra.get(SETTING_OWNER_CONFIRMED).and_then(serde_json::Value::as_bool).unwrap_or(false);
    let confirmed_project = settings.extra.get(SETTING_CONFIRMED_PROJECT).and_then(serde_json::Value::as_str);
    if !(confirmed && confirmed_project == Some(project)) {
        return Err(ReserveError::OwnerConfirmationRequired.to_string());
    }
    let table = PriceTable::google_vertex_global();
    let model = table.get(model).map_or(GEMINI_4_ARGON, |_| model);
    let estimate = preflight_estimate(
        &table,
        model,
        prompt_tokens,
        context_tokens.unwrap_or_default(),
        (!first_prompt).then_some(context_tokens.unwrap_or_default()),
    )
    .ok_or_else(|| format!("Vertex spend estimate is unavailable for model {model}"))?;
    let mut ledger = process_ledger().lock().map_err(|_| "Vertex spend ledger is unavailable".to_string())?;
    ledger
        .reserve(project, &utc_month(), estimate, cap_usd)
        .map(|reservation| reservation.id)
        .map_err(|error| error.to_string())
}

/// Settle a reservation conservatively when ACP has ended a prompt but has not
/// exposed billable token usage to AgentMux.
pub fn settle_prompt(reservation_id: u64, model: &str) {
    if let Ok(mut ledger) = process_ledger().lock() {
        let table = PriceTable::google_vertex_global();
        let _ = ledger.settle(reservation_id, None, &table, model);
    }
}

pub fn release_prompt(reservation_id: u64) {
    if let Ok(mut ledger) = process_ledger().lock() {
        let _ = ledger.release(reservation_id);
    }
}

impl Ledger {
    pub fn reserve(
        &mut self,
        project: &str,
        month: &str,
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
        actual: Option<(u64, u64)>,
        price_table: &PriceTable,
        model: &str,
    ) -> Option<Settlement> {
        let reservation = self.reservations.remove(&reservation_id)?;
        let key = (reservation.project, reservation.month);
        let entry = self.entries.get_mut(&key)?;
        entry.active_usd -= reservation.estimate.estimated_usd;
        let settlement = match actual.and_then(|(input_tokens, output_tokens)| price_table.estimate_usd(model, input_tokens, output_tokens)) {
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
            output_usd_per_million: 2.0,
            max_output_tokens: 100,
        });
        table
    }

    #[test]
    fn preflight_uses_startup_context_for_the_first_prompt() {
        let estimate = preflight_estimate(&table(), "vertex-test", 25, 100, None).unwrap();
        assert_eq!((estimate.input_tokens, estimate.output_tokens), (125, 100));
        assert!((estimate.estimated_usd - 0.000325).abs() < f64::EPSILON);
    }

    #[test]
    fn preflight_uses_the_last_input_count_after_the_first_prompt() {
        let estimate = preflight_estimate(&table(), "vertex-test", 25, 100, Some(200)).unwrap();
        assert_eq!((estimate.input_tokens, estimate.output_tokens), (225, 100));
    }

    #[test]
    fn unknown_models_cannot_be_estimated() {
        assert!(preflight_estimate(&table(), "missing", 1, 1, None).is_none());
    }

    #[test]
    fn google_table_contains_only_verified_global_models() {
        let table = PriceTable::google_vertex_global();
        assert_eq!(table.get(GEMINI_4_NEON).unwrap().input_usd_per_million, 3.0);
        assert_eq!(table.get(GEMINI_4_NEON).unwrap().output_usd_per_million, 15.0);
        assert_eq!(table.get(GEMINI_4_HYDROGEN).unwrap().input_usd_per_million, 1.5);
        assert_eq!(table.get(GEMINI_4_HYDROGEN).unwrap().output_usd_per_million, 7.5);
        assert_eq!(table.get(GEMINI_4_ARGON).unwrap().input_usd_per_million, 4.0);
        assert_eq!(table.get(GEMINI_4_ARGON).unwrap().output_usd_per_million, 20.0);
        assert!(table.get("unverified-model").is_none());
        assert_eq!(GOOGLE_VERTEX_PRICING_READ_DATE, "2026-12-18");
        assert!(GOOGLE_VERTEX_PRICING_SOURCE.starts_with("https://"));
    }

    #[test]
    fn reservations_include_active_estimates_and_settle_actual_usage() {
        let mut ledger = Ledger::default();
        let estimate = preflight_estimate(&table(), "vertex-test", 25, 100, None).unwrap();
        let reservation = ledger.reserve("project-a", "2026-12", estimate, 0.0005).unwrap();
        assert!(ledger.reserve("project-a", "2026-12", estimate, 0.0005).is_err());
        assert!((ledger.entry("project-a", "2026-12").unwrap().active_usd - 0.000325).abs() < f64::EPSILON);
        assert_eq!(ledger.settle(reservation.id, Some((125, 50)), &table(), "vertex-test"), Some(Settlement::Actual { usd: 0.000225 }));
        let entry = ledger.entry("project-a", "2026-12").unwrap();
        assert_eq!(entry.active_usd, 0.0);
        assert!((entry.settled_usd - 0.000225).abs() < f64::EPSILON);
    }

    #[test]
    fn missing_usage_settles_conservatively_and_unknown_models_are_distinct() {
        let mut ledger = Ledger::default();
        let estimate = preflight_estimate(&table(), "vertex-test", 25, 100, None).unwrap();
        let no_usage = ledger.reserve("project-a", "2026-12", estimate, 0.001).unwrap();
        assert_eq!(ledger.settle(no_usage.id, None, &table(), "vertex-test"), Some(Settlement::Estimated { usd: 0.000325 }));
        let unknown_model = ledger.reserve("project-a", "2026-12", estimate, 0.001).unwrap();
        assert_eq!(
            ledger.settle(unknown_model.id, Some((125, 50)), &table(), "unknown-model"),
            Some(Settlement::UnknownModel { usd: 0.000325 })
        );
        assert!((ledger.entry("project-a", "2026-12").unwrap().settled_usd - 0.00065).abs() < f64::EPSILON);
    }

    #[test]
    fn empty_project_or_month_is_rejected() {
        let mut ledger = Ledger::default();
        let estimate = preflight_estimate(&table(), "vertex-test", 1, 1, None).unwrap();
        assert_eq!(ledger.reserve("", "2026-12", estimate, 1.0), Err(ReserveError::UnknownProject));
        assert_eq!(ledger.reserve("project-a", "", estimate, 1.0), Err(ReserveError::UnknownProject));
    }

    #[test]
    fn release_returns_a_failed_send_reservation_without_charging_it() {
        let mut ledger = Ledger::default();
        let estimate = preflight_estimate(&table(), "vertex-test", 25, 100, None).unwrap();
        let reservation = ledger.reserve("project-a", "2026-12", estimate, 0.001).unwrap();
        assert!(ledger.release(reservation.id).is_some());
        let entry = ledger.entry("project-a", "2026-12").unwrap();
        assert_eq!(entry.active_usd, 0.0);
        assert_eq!(entry.estimated_usd, 0.0);
        assert_eq!(entry.settled_usd, 0.0);
    }

    #[test]
    fn reservation_errors_explain_confirmation_and_cap_failures() {
        assert_eq!(
            ReserveError::OwnerConfirmationRequired.to_string(),
            "billing guardrails require owner confirmation; in Settings set agy:vertex:owner_confirmed=true and agy:vertex:confirmed_project to this project"
        );
        assert_eq!(
            ReserveError::CapExceeded { cap_usd: 1.0, used_usd: 0.5, requested_usd: 0.75 }.to_string(),
            "the local Vertex estimate would exceed the $1.00 monthly cap (used $0.50, requested $0.75)"
        );
    }
}
