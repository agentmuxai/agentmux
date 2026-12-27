// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The request types of the Browser actions that take back, take, give up and report on control of a pane (`retake`,
//! `take_control`, `release`, `handoff_status`), zoom a pane (`zoom`) and find what is at a point of a screenshot (`locate`). Re-exported by `api_types`, where the rest of the browser requests are.

use serde::{Deserialize, Serialize};

use crate::api_types::UiAutomationAuth;

/// What the host answers when a click went to the page and the page has not replied, as when its own "Are you
/// sure?" is open. srv passes it on as it is: the click must not read as one that wasn't made.
pub const CLICK_UNANSWERED: &str =
    "the click was sent, but the page has not answered: check the page (a snapshot) before repeating it";

/// `POST /api/v1/ui/browser/retake` — backs Browser's `retake`: the agent drives again a browser pane it lost to the
/// person's Take over, once they gave it back. `pane` is required: it names the pane that was lost.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserRetakeRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
}

/// `POST /api/v1/ui/browser/take_control` — backs Browser's `take_control`: the agent drives a browser pane it did not open
/// (found with Pane layout). `pane` is required. `allowed_origins` limits it to those sites, as `open` does; without it the
/// pane is limited to the site it is on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserTakeControlRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_origins: Option<Vec<String>>,
}

/// `POST /api/v1/ui/browser/release` — backs Browser's `release`: the agent stops driving a pane, which then has no driver.
/// `pane` is required.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserReleaseRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
}

/// `POST /api/v1/ui/browser/handoff_status` — backs Browser's `handoff_status`: what became of a hand-off the agent asked
/// the person for. By `handoff_id` (the hand-off's answer carries it), or the newest one on `pane`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserHandoffStatusRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_id: Option<String>,
}

/// `POST /api/v1/ui/browser/request` — backs Browser's `request_status` and `cancel_request`: what became of a request
/// the agent got "waiting for the person" for (docs/specs/SPEC_WAITING_CALLS_RETURN_AND_FREE_THE_TURN_2026_11_10.md),
/// or take it down. By `request` (the waiting answer carries it), or the newest one on `pane`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserRequestRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// Take the request down instead of reading it.
    #[serde(default)]
    pub cancel: bool,
}

/// `POST /api/v1/ui/browser/zoom` — zoom a browser pane the agent drives, or put it back
/// (docs/specs/SPEC_BROWSER_PANE_AGENT_ZOOM_2026_11_10.md). Exactly one of `factor`, `width`, `fit` and
/// `reset`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserZoomRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened or took control of; absent = the caller's own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// 0.25 to 2.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub factor: Option<f64>,
    /// A desktop viewport this many CSS pixels wide, scaled to fit the pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset: Option<bool>,
}

/// `POST /api/v1/ui/browser/locate` — backs Browser's `locate` and `click_at`: what a click at a point of
/// a screenshot would land on, as a reference (forms-in-frames spec §4.6).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserLocateRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    /// Target a browser pane this agent opened with `OpenBrowser`; absent =
    /// the caller's own pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    /// The point, in pixels of the screenshot, from its top left corner.
    pub x: f64,
    pub y: f64,
    /// The screenshot's width in pixels, which the host turns into the page's scale (absent: the point
    /// is already in the page's own pixels).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_width: Option<f64>,
}

/// `POST /api/v1/ui/browser/list` — backs Browser's `list`: the browser panes the caller opened and still has.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserListRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
}

/// `POST /api/v1/ui/browser/hide` — backs Browser's `hide`: put a floating pane the caller opened and the person sees back
/// in the background. It takes the same arguments as `show`.
pub type UiBrowserHideRequest = UiBrowserShowRequest;

/// `POST /api/v1/ui/browser/show` — backs Browser's `show`: turn the caller's background session `pane` into a floating
/// pane the person sees.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserShowRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    pub pane: String,
}

/// `POST /api/v1/ui/browser/scroll` - backs Browser's `scroll`: turn the wheel over a pane's page by `dx` and `dy` CSS pixels
/// (right and down; negative left and up), or bring the element `ref` of the last snapshot into view. One of the two.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserScrollRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub ref_: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dx: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dy: Option<f64>,
}

/// `POST /api/v1/ui/browser/watch` - backs Browser's `watch`: for `seconds` (1 to 10, 3 when absent), what in a pane's page
/// scrolls, changes size, is moved or takes the focus, and which script did it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiBrowserWatchRequest {
    #[serde(flatten)]
    pub auth: UiAutomationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
}

/// Where a click or a drag in a canvas is: pixels of the canvas as `UI` `screenshot` with `canvas` shows it at the size it was
/// drawn (from its top left). A click has `x` and `y`; a drag also has `to_x` and `to_y`, where the button is let go.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActPoint {
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_y: Option<f64>,
}

/// How a click's refusal starts when its page is not being shown (its tab is in the background, or its window is
/// minimized or covered). The host words the whole answer (`click_delivery::PAGE_HIDDEN`); srv recognizes it by
/// this start and adds where the pane is.
pub const PAGE_NOT_SHOWN: &str = "this page is not being shown";

/// How the host ends the error of a password fill that put nothing into the page. Without it the page may have had
/// the password, and srv keeps it.
pub const NOTHING_TYPED: &str = "[nothing was typed]";
