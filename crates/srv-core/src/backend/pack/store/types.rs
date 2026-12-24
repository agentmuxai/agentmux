// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a window sees of packs.

use serde::{Deserialize, Serialize};

use crate::backend::widget::signature::WidgetSignatureInfo;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum PackState {
    Ok,
    Broken,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum PackChange {
    Install,
    Update,
    Downgrade,
    /// The same files again.
    Reinstall,
}

/// What a version does to one of its widgets.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum PackWidgetChange {
    Added,
    Updated,
    Unchanged,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum SourceProblem {
    /// The folder it was installed from is gone.
    Missing,
    /// That folder now holds a different pack, or one that would be refused.
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackWidgetInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
    /// Null when what it saved could not be read.
    pub has_data: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackSkillInfo {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackPlanInfo {
    pub name: String,
    pub seats: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub summary: String,
    /// A Font Awesome name the pack gave; null when it gave none.
    pub icon: Option<String>,
    pub hash: String,
    pub state: PackState,
    pub error: Option<String>,
    pub signature: WidgetSignatureInfo,
    /// Under a name nobody can be told to own: say so, and offer no keeping of data.
    pub unknown_maker: bool,
    /// Whether removing it can keep what its widgets saved, for the same maker, by the key recorded at install. Null
    /// when that record can't be read: the data is then kept.
    pub can_keep_data: Option<bool>,
    pub widgets: Vec<PackWidgetInfo>,
    pub skills: Vec<PackSkillInfo>,
    pub plan: Option<PackPlanInfo>,
    /// The version that can be gone back to.
    pub previous: Option<String>,
    /// The folder it was installed from.
    pub source: String,
    pub source_problem: Option<SourceProblem>,
    /// The higher version that folder holds now.
    pub newer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackAskWidget {
    pub id: String,
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
    /// Against what the installed widget was let do; empty for a new pack, where all of them are new.
    pub added_permissions: Vec<String>,
    pub dropped_permissions: Vec<String>,
    /// Null when what it saved could not be read.
    pub has_data: Option<bool>,
    pub change: PackWidgetChange,
    /// Installed by hand until now: it moves into the pack and keeps its data.
    pub replaces_installed_widget: bool,
}

/// What `packs.stage` and `packs.rollback` answer: the question to put to the person.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackStageResult {
    pub ask: PackAsk,
}

/// The question the person answers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct PackAsk {
    /// This question's own id, which the answer names.
    pub question: String,
    pub id: String,
    pub name: String,
    pub version: String,
    pub summary: String,
    pub icon: Option<String>,
    pub hash: String,
    pub signature: WidgetSignatureInfo,
    pub unknown_maker: bool,
    pub change: PackChange,
    pub from_version: Option<String>,
    pub rollback: bool,
    pub widgets: Vec<PackAskWidget>,
    /// The names of widgets installed now and not in this version; their data is kept while the pack is installed.
    pub removed_widgets: Vec<String>,
    pub skills: Vec<PackSkillInfo>,
    pub plan: Option<PackPlanInfo>,
    pub other_files: Vec<String>,
    pub skipped: Vec<String>,
    pub source: String,
    /// The agent that asked, when one did.
    pub staged_by: Option<String>,
}
