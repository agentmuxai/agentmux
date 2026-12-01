// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The request and response of `POST /api/v1/ui/screenshot` (the `UI` tool's `screenshot`). Re-exported by `api_types`,
//! where the rest of the UI requests are.

use serde::{Deserialize, Serialize};

use crate::api_types::UiAutomationAuth;

/// `POST /api/v1/ui/screenshot`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiScreenshotRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`
    /// (SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §3). srv checks it
    /// against its owner map; absent = the caller's own pane, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// A browser pane's whole page, beyond what the viewport shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_page: Option<bool>,
    /// Only this part of a browser pane's page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<ScreenshotRegion>,
    /// One canvas of a browser pane's page, by its reference from the last snapshot, at the size it was drawn at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<String>,
    /// Pixels of the image for each CSS pixel of the page, for `full_page`, `region` or `canvas`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
}

/// A part of a page, in CSS pixels from its top left.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScreenshotRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Response for `POST /api/v1/ui/screenshot`. `path` is a file already
/// written to disk (openable in the Editor, `Pane` open); `png_base64` is the
/// same image inline, for a caller that can render an MCP `ImageContent`
/// block directly without a second round trip.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiScreenshotResponse {
    pub path: String,
    pub png_base64: String,
    /// Something to tell the agent about the image (a page cut at the size limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}
