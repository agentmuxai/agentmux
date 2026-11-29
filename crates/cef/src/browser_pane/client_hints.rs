// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The brands a browser pane's page is told it runs in (`Sec-Ch-Ua`, `navigator.userAgentData`).
//!
//! CEF reports the engine only: `"Chromium";v="N"` and a decoy brand, no `"Google Chrome"`. Real Chrome lists all
//! three, and a sign-in page that checks the list (Google's "Verify it's you" step stays on "Processing" without it)
//! treats the pane as an unknown client. So each pane's DevTools session sets the brand list of the Chrome the engine
//! is, with the same user agent string and the same platform data it reports already.
//!
//! The override lives as long as the DevTools session: when the agent detaches, [`reinstall`] sets it again.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use cef::*;
use parking_lot::Mutex;
use serde_json::{json, Value};

use crate::browser_api::cdp::CdpSession;
use crate::state::AppState;

/// The panes whose brands are set, by browser id: the host's state and the pane's label.
static PANES: LazyLock<Mutex<HashMap<i32, (Arc<AppState>, String)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The decoy brand every Chrome lists, so a page cannot rely on the list's shape.
const DECOY: &str = "Not:A-Brand";

/// The brands of the Chrome `product` (`Browser.getVersion`'s "Chrome/156.0.8078.88") names, in the order Chrome lists
/// them, with the platform data the engine reports. None when `product` is not a Chrome version.
pub(crate) fn metadata(product: &str, platform: &Value) -> Option<Value> {
    let full = product.strip_prefix("Chrome/")?;
    let major = full.split('.').next().filter(|m| !m.is_empty() && m.bytes().all(|b| b.is_ascii_digit()))?;
    let list = |decoy: &str, chromium: &str| -> Vec<Value> {
        [(DECOY, decoy), ("Chromium", chromium), ("Google Chrome", chromium)]
            .iter()
            .map(|(brand, version)| json!({ "brand": brand, "version": version }))
            .collect()
    };
    let text = |key: &str, otherwise: &str| platform.get(key).and_then(Value::as_str).unwrap_or(otherwise).to_string();
    Some(json!({
        "brands": list("8", major),
        "fullVersionList": list("8.0.0.0", full),
        "platform": text("platform", default_platform()),
        "platformVersion": text("platformVersion", ""),
        "architecture": text("architecture", default_architecture()),
        "bitness": text("bitness", default_bitness()),
        "model": "",
        "mobile": false,
        "wow64": platform.get("wow64").and_then(Value::as_bool).unwrap_or(false),
    }))
}

fn default_platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    }
}

fn default_architecture() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm"
    } else {
        "x86"
    }
}

fn default_bitness() -> &'static str {
    if cfg!(target_pointer_width = "64") {
        "64"
    } else {
        "32"
    }
}

/// Did the page tell the platform data? A page that is not a secure context (plain http) has no `navigator.userAgentData`.
fn has_platform(platform: &Value) -> bool {
    platform.get("platformVersion").and_then(Value::as_str).is_some()
}

/// How often the page is asked for the platform data before the override is set without its platform version, and how
/// long between asks.
const PLATFORM_TRIES: usize = 4;
const PLATFORM_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// A browser pane was created: give its page the Chrome brands.
pub fn install(state: &Arc<AppState>, browser: &Browser) {
    let Some((label, _)) = super::callbacks::resolve_pane_label_and_block(state, browser) else { return };
    install_labelled(state, browser.identifier(), label);
}

/// A popup window a pane's page opened was registered under `label`: it is a page too, and signs in as the pane does.
pub fn install_labelled(state: &Arc<AppState>, browser_id: i32, label: String) {
    PANES.lock().insert(browser_id, (state.clone(), label));
    spawn_set(browser_id);
}

/// The DevTools agent detached and took the override with it.
pub fn reinstall(browser_id: i32) {
    if PANES.lock().contains_key(&browser_id) {
        spawn_set(browser_id);
    }
}

/// The pane's browser closed.
pub fn forget(browser_id: i32) {
    PANES.lock().remove(&browser_id);
}

fn spawn_set(browser_id: i32) {
    let Some(rt) = super::auth::runtime() else { return };
    let Some((state, label)) = PANES.lock().get(&browser_id).cloned() else { return };
    rt.spawn(async move {
        let mut cdp = CdpSession::attach(&state, &label);
        if let Err(e) = set(&mut cdp).await {
            tracing::warn!(label = %label, error = %e, "[client-hints] the pane keeps the engine's own brands");
        }
    });
}

async fn set(cdp: &mut CdpSession) -> Result<(), String> {
    let version = cdp.call("Browser.getVersion", json!({})).await?;
    let text = |key: &str| version.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let (product, user_agent) = (text("product"), text("userAgent"));
    // An override with no user agent string would blank it: only with the engine's own to put back.
    if user_agent.is_empty() {
        return Err("the engine reported no user agent".into());
    }
    // The platform data comes from the page itself: ask again while it has none (a page still loading, or one that is
    // not a secure context yet), and only then set the override with the build's own architecture and no version.
    let mut platform = platform_of(cdp).await;
    for _ in 1..PLATFORM_TRIES {
        if has_platform(&platform) {
            break;
        }
        tokio::time::sleep(PLATFORM_WAIT).await;
        platform = platform_of(cdp).await;
    }
    let Some(meta) = metadata(&product, &platform) else {
        return Err(format!("not a Chrome version: {product:?}"));
    };
    cdp.call("Emulation.setUserAgentOverride", json!({ "userAgent": user_agent, "userAgentMetadata": meta })).await?;
    Ok(())
}

/// What the page's own `navigator.userAgentData` reports of the platform (the engine's values, which the override keeps).
async fn platform_of(cdp: &mut CdpSession) -> Value {
    let script = r#"navigator.userAgentData ? navigator.userAgentData.getHighEntropyValues(["platformVersion","architecture","bitness","wow64"]).then(v => JSON.stringify({platform: navigator.userAgentData.platform, ...v})) : "{}""#;
    let reply = cdp
        .call("Runtime.evaluate", json!({ "expression": script, "awaitPromise": true, "returnByValue": true }))
        .await
        .ok();
    reply
        .as_ref()
        .and_then(|r| r.pointer("/result/value"))
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_google_chrome_beside_chromium() {
        let m = metadata("Chrome/156.0.8078.88", &Value::Null).unwrap();
        let names: Vec<&str> = m["brands"].as_array().unwrap().iter().map(|b| b["brand"].as_str().unwrap()).collect();
        assert_eq!(names, ["Not:A-Brand", "Chromium", "Google Chrome"]);
        assert_eq!(m["brands"][2]["version"], "156");
        assert_eq!(m["fullVersionList"][2]["version"], "156.0.8078.88");
    }

    #[test]
    fn keeps_the_platform_the_engine_reports() {
        let platform = json!({ "platform": "Windows", "platformVersion": "19.0.0", "architecture": "x86", "bitness": "64", "wow64": false });
        let m = metadata("Chrome/156.0.8078.88", &platform).unwrap();
        assert_eq!(m["platform"], "Windows");
        assert_eq!(m["platformVersion"], "19.0.0");
        assert_eq!(m["architecture"], "x86");
        assert_eq!(m["bitness"], "64");
        assert_eq!(m["mobile"], false);
    }

    #[test]
    fn falls_back_to_the_build_platform_when_the_page_told_nothing() {
        let m = metadata("Chrome/156.0.8078.88", &Value::Null).unwrap();
        assert_eq!(m["platform"], default_platform());
    }

    #[test]
    fn a_page_with_no_platform_data_gets_the_builds_architecture_and_no_version() {
        assert!(!has_platform(&Value::Null));
        assert!(!has_platform(&json!({})));
        assert!(has_platform(&json!({ "platformVersion": "19.0.0" })));
        let m = metadata("Chrome/156.0.8078.88", &json!({})).unwrap();
        assert_eq!(m["architecture"], default_architecture());
        assert_eq!(m["bitness"], default_bitness());
        assert_eq!(m["platformVersion"], "");
    }

    #[test]
    fn refuses_a_product_that_is_not_a_chrome_version() {
        assert!(metadata("HeadlessChrome/156.0.0.0", &Value::Null).is_none());
        assert!(metadata("Chrome/", &Value::Null).is_none());
        assert!(metadata("Chrome/x.1", &Value::Null).is_none());
        assert!(metadata("", &Value::Null).is_none());
    }
}
