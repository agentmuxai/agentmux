// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Re-finding a snapshot's element after a same-page re-render replaced
//! its node (a SPA repainting under an approval wait, same URL). The
//! reference table keeps each reference's role and name for this
//! (`snapshot::Snapshot::queries`); only a unique match re-finds.

use serde_json::{json, Value};

use super::act::{call, isolated_context, resolve};
use super::canvas_clip;
use super::cdp::CdpSession;
use super::frames::FrameRef;
use super::ref_tables::RefTable;
use super::snapshot::{self, DomFacts};

/// An act's element: its facts, resolved object, the backend in use and
/// whether it was re-found after a same-page re-render (see the module).
pub(super) async fn facts_and_obj(
    cdp: &mut CdpSession,
    table: &RefTable,
    backend: i64,
    frame: Option<&FrameRef>,
    r: &str,
) -> Result<(DomFacts, String, i64, bool), String> {
    let (mut facts, backend, mut re_found) = described_or_refound(cdp, table, backend, frame, r).await?;
    let ctx = isolated_context(cdp, frame.map(|f| f.frame_id.as_str())).await?;
    let (obj, backend, fresh) = resolve_or_refound(cdp, table, backend, ctx, frame, r, re_found).await?;
    if let Some(f) = fresh {
        facts = f;
        re_found = true;
    }
    Ok((facts, obj, backend, re_found))
}

/// A snapshot element's facts and object, re-finding it by role and name
/// when a same-page re-render replaced its node. Returns the facts, the
/// backend node to use from here on, and whether it was re-found. Only a
/// "gone" refusal re-finds; any other refusal stands.
pub(super) async fn described_or_refound(
    cdp: &mut CdpSession,
    table: &RefTable,
    backend: i64,
    frame: Option<&FrameRef>,
    r: &str,
) -> Result<(DomFacts, i64, bool), String> {
    match canvas_clip::described(cdp, backend, r).await {
        Ok(f) => Ok((f, backend, false)),
        Err(e) if e.contains("is gone from the page") => match refound_backend(cdp, table, frame, r).await {
            Some(fresh) => Ok((canvas_clip::described(cdp, fresh, r).await?, fresh, true)),
            None => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// Resolve a re-found backend to its object, re-finding once more when the
/// node the facts came from is already gone again. Returns the object, the
/// backend in use and the (possibly refreshed) facts.
pub(super) async fn resolve_or_refound(
    cdp: &mut CdpSession,
    table: &RefTable,
    backend: i64,
    ctx: i64,
    frame: Option<&FrameRef>,
    r: &str,
    already_refound: bool,
) -> Result<(String, i64, Option<DomFacts>), String> {
    match resolve(cdp, backend, ctx, r).await {
        Ok(o) => Ok((o, backend, None)),
        Err(e) if !already_refound => match refound_backend(cdp, table, frame, r).await {
            Some(fresh) if fresh != backend => {
                let facts = canvas_clip::described(cdp, fresh, r).await?;
                Ok((resolve(cdp, fresh, ctx, r).await?, fresh, Some(facts)))
            }
            _ => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// The `Accessibility.getFullAXTree` parameters for `frame`'s tree on this
/// session: a same-process iframe is read by its `frameId` in the root
/// session; a frame with its own session is that session's root tree, read
/// whole (as `frames::read_frames` reads them). Searching the main frame
/// for an iframe's element could re-find a same-named main-frame control.
fn ax_tree_params(frame: Option<&FrameRef>) -> Value {
    match frame {
        Some(f) if f.session.is_none() => json!({ "frameId": f.frame_id }),
        _ => json!({}),
    }
}

/// The element `r` names now: a fresh accessibility tree in this frame,
/// matched by the role and name the snapshot recorded for `r`. Only a
/// unique match counts — an ambiguous name re-finds nothing, and the
/// caller keeps the original "gone" refusal.
pub(super) async fn refound_backend(cdp: &mut CdpSession, table: &RefTable, frame: Option<&FrameRef>, r: &str) -> Option<i64> {
    let q = table.queries.get(r)?;
    if q.name.trim().is_empty() {
        return None;
    }
    let _ = call(cdp, "Accessibility.enable", json!({})).await;
    let tree = call(cdp, "Accessibility.getFullAXTree", ax_tree_params(frame)).await.ok()?;
    let mut nodes: Vec<Value> = tree.get("nodes")?.as_array()?.clone();
    // Match against the prepared tree, as the snapshot path does (`visibility::apply` marks
    // script-clickable nodes with the synthetic `clickable` role and name): the raw tree still
    // carries the original role, so a stored `clickable` query could never match it.
    super::visibility::apply(&mut nodes, &super::visibility::capture(cdp).await, false);
    let mut candidates = snapshot::find_candidates(&nodes, q).into_iter();
    let only = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    only.get("backendDOMNodeId").and_then(Value::as_i64)
}

/// Say in an action's answer that its element was re-found after a
/// re-render, so the agent knows the snapshot's node is not the one used.
pub(super) fn note_re_rendered(after: &mut Value) {
    if let Some(o) = after.as_object_mut() {
        o.insert("re_rendered".to_string(), json!(true));
        let note = "the page re-rendered since the snapshot; the same element was found again by its role and name and used";
        let combined = match o.remove("note").and_then(|v| v.as_str().map(str::to_string)) {
            Some(old) if !old.is_empty() => format!("{note}; {old}"),
            _ => note.to_string(),
        };
        o.insert("note".to_string(), json!(combined));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refind_reads_the_references_own_frame_tree() {
        let same_process = FrameRef { frame_id: "F1".into(), session: None, origin: "http://a".into(), url: "http://a/in".into(), fragment: String::new(), chain: vec![] };
        let own_session = FrameRef { session: Some("S1".into()), ..same_process.clone() };
        assert_eq!(ax_tree_params(Some(&same_process)), json!({ "frameId": "F1" }), "a same-process iframe is read by frameId in the root session");
        assert_eq!(ax_tree_params(Some(&own_session)), json!({}), "a frame with its own session is that session's root tree");
        assert_eq!(ax_tree_params(None), json!({}), "the main frame is read whole");
    }

    #[test]
    fn a_re_rendered_answer_says_the_element_was_found_again() {
        let mut after = json!({ "tag": "button", "text": "Continue" });
        note_re_rendered(&mut after);
        assert_eq!(after["re_rendered"], true);
        assert!(after["note"].as_str().is_some_and(|n| n.contains("re-rendered since the snapshot")));
        // An existing note is kept behind the re-render one, not replaced.
        let mut after = json!({ "tag": "input", "note": "the field didn't take the typed text" });
        note_re_rendered(&mut after);
        let note = after["note"].as_str().unwrap();
        assert!(note.contains("re-rendered") && note.contains("didn't take the typed text"), "{note}");
    }
}
