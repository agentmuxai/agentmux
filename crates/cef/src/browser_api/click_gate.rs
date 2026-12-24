// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The approval a click needs, for the actions that click on their way to something else: `check`, and `select` on a
//! custom combobox. Each of their clicks is judged as a `click` of that element is ([`super::act::check_click`],
//! SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.4): there is no way around the person's approval.

use serde_json::{json, Value};

use super::act::{call_on, check_click, click_element, redact_secret, ActReq, ClickCheck, READ_BACK};
use super::cdp::CdpSession;
use super::frames::FrameRef;
use super::snapshot::DomFacts;

/// What a click is judged with, and what the person has said yes to.
pub(super) struct Approval<'a> {
    /// Names the frame for the banner; empty for the page itself.
    in_a_frame: String,
    /// The address the browser reports for the frame, fragment included; empty for the page itself.
    own_url: String,
    now: &'a str,
    approved: bool,
    approved_as: Option<&'a Value>,
}

impl<'a> Approval<'a> {
    pub(super) fn of(frame: Option<&FrameRef>, now: &'a str, req: &'a ActReq) -> Self {
        Self {
            in_a_frame: frame.map(|f| format!(" (in a frame from {})", f.origin)).unwrap_or_default(),
            own_url: frame.map(|f| format!("{}{}", f.url, f.fragment)).unwrap_or_default(),
            now,
            approved: req.approved,
            approved_as: req.approved_as.as_ref(),
        }
    }

    /// Whether this request carries the person's yes.
    pub(super) fn approved(&self) -> bool {
        self.approved
    }

    /// For an action that may make more than one click. `None`: `obj` may be clicked, because it commits nothing or
    /// the person's yes was for exactly this click. `Some`: what the person is asked, with nothing clicked. A yes
    /// answers one question, so a second one that needs it is refused and left to `click`.
    pub(super) async fn ask_for(&self, cdp: &mut CdpSession, obj: &str, facts: &DomFacts) -> Result<Option<Value>, String> {
        let ClickCheck::Ask(ask) = check_click(cdp, obj, facts, &self.in_a_frame, &self.own_url, self.now, None, false).await? else {
            return Ok(None);
        };
        match answered(&ask, self.approved, self.approved_as) {
            Answered::Yes => Ok(None),
            Answered::NotAsked => Ok(Some(ask)),
            Answered::Another => Err("this needs an approval other than the one the user gave (or the page changed), so it wasn't clicked: \
                                      open the list with click, take a snapshot, then click the option, so each click asks for itself"
                .to_string()),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Answered {
    Yes,
    NotAsked,
    Another,
}

fn answered(ask: &Value, approved: bool, approved_as: Option<&Value>) -> Answered {
    match (approved, approved_as == Some(ask)) {
        (false, _) => Answered::NotAsked,
        (true, true) => Answered::Yes,
        (true, false) => Answered::Another,
    }
}

/// Whether `check` must click to leave `before` as wanted. Only a checkbox, radio or switch says whether it is checked;
/// anything else is refused, so `check` never clicks it.
fn needs_click(before: &Value, want: bool) -> Result<bool, String> {
    match before.get("checked").and_then(|v| v.as_bool()) {
        Some(checked) => Ok(checked != want),
        None => Err("this is not a checkbox, radio or switch, so it wasn't clicked: use click".to_string()),
    }
}

/// How `check` ended.
pub(super) enum Checked {
    /// Nothing was clicked: the answer is complete.
    Answer(Value),
    /// The element was clicked: what it reads now.
    Clicked(Value),
}

/// Sets a checkbox, radio or switch to `req.checked`, clicking it only when it differs and the click is allowed.
pub(super) async fn check(
    cdp: &mut CdpSession,
    root: &mut CdpSession,
    frame: Option<&FrameRef>,
    obj: &str,
    facts: &DomFacts,
    req: &ActReq,
    approval: Approval<'_>,
) -> Result<Checked, String> {
    let want = req.checked.ok_or("check needs `checked`")?;
    let before = call_on(cdp, obj, READ_BACK, vec![]).await?;
    if !needs_click(&before, want)? {
        // Nothing was clicked: redact on the facts from before.
        return Ok(Checked::Answer(redact_secret(before, facts)));
    }
    let Approval { in_a_frame, own_url, now, approved, approved_as } = approval;
    if let ClickCheck::Ask(ask) = check_click(cdp, obj, facts, &in_a_frame, &own_url, now, approved_as, approved).await? {
        return Ok(Checked::Answer(json!({ "needs_approval": ask })));
    }
    click_element(cdp, root, frame, obj, approved).await?;
    let after = super::filled::mark_then_read(cdp, obj).await?;
    if after.get("checked").and_then(|v| v.as_bool()) != Some(want) {
        return Err(format!(
            "clicked {}, but it is still {}checked; it may be controlled by another element (a label or a custom switch): take a new snapshot",
            req.ref_,
            if want { "not " } else { "" }
        ));
    }
    Ok(Checked::Clicked(after))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_never_clicks_what_does_not_say_whether_it_is_checked() {
        // The read-back of a submit button: no `checked`, so it is refused before any click.
        let button = json!({ "tag": "button", "type": "submit", "text": "Pay now" });
        for want in [true, false] {
            assert!(needs_click(&button, want).unwrap_err().contains("not a checkbox"));
        }
        let unchecked = json!({ "tag": "input", "type": "checkbox", "checked": false });
        assert_eq!(needs_click(&unchecked, true), Ok(true));
        assert_eq!(needs_click(&unchecked, false), Ok(false));
        assert_eq!(needs_click(&json!({ "tag": "div", "checked": true }), false), Ok(true), "a switch by aria-checked");
    }

    #[test]
    fn a_yes_answers_only_the_click_it_was_asked_for() {
        let asked = json!({ "what": "Click \"Delete account\"", "fingerprint": "a" });
        let other = json!({ "what": "Click \"Open menu\"", "fingerprint": "b" });
        assert_eq!(answered(&asked, false, None), Answered::NotAsked);
        assert_eq!(answered(&asked, false, Some(&asked)), Answered::NotAsked, "a yes is the person's, and srv says it");
        assert_eq!(answered(&asked, true, Some(&asked)), Answered::Yes);
        assert_eq!(answered(&asked, true, Some(&other)), Answered::Another);
        assert_eq!(answered(&asked, true, None), Answered::Another);
    }
}
