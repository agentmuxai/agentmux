// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Cross-window drag types (ported from src-tauri/src/state.rs).

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DragType {
    Pane,
    Tab,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DragPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    /// A dragged pane's tabs, in order, when it has several: the window it is dropped on moves them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<String>>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DragSession {
    pub drag_id: String,
    pub drag_type: DragType,
    pub source_window: String,
    pub source_workspace_id: String,
    pub source_tab_id: String,
    pub payload: DragPayload,
    pub started_at: u64,
}

/// Phase 4b — ghost state stored per target-window label during a floating-pane
/// redock drag. The target renderer pushes `block_id + dir` when it shows the
/// ghost overlay; the floater reads it at drop time to pass a directional hint
/// to the `RedockFloatingPane` saga.
#[derive(Clone, Debug)]
pub struct FloatingRedockGhostState {
    pub block_id: String,
    pub dir: u8,
}


/// How see-through a dragged floater is while a window shows a drop under it, as a share of what it had.
pub const FLOATER_FADE: f32 = 0.45;

/// The floaters made see-through for a drop shown under them: the window showing the drop, and the opacity the
/// floater had, which is given back. Every window of the drag asks the host for it, in no order; the host is the one
/// owner, so a window that no longer shows the drop cannot give the floater back over the window that does.
#[derive(Default, Debug)]
pub struct FloaterFades {
    by_floater: std::collections::HashMap<String, FloaterFade>,
}

#[derive(Debug)]
struct FloaterFade {
    owner: String,
    /// What the floater had before (`None`: fully opaque, with no opacity of its own).
    base: Option<f32>,
}

impl FloaterFades {
    /// `owner` shows a drop under `floater`, which has `current` of its own. Returns the opacity to apply, or `None`
    /// when the floater is already faded (the owner changes to `owner`, and the base is kept).
    pub fn fade(&mut self, floater: &str, owner: &str, current: Option<f32>) -> Option<f32> {
        if let Some(fade) = self.by_floater.get_mut(floater) {
            fade.owner = owner.to_string();
            return None;
        }
        self.by_floater.insert(floater.to_string(), FloaterFade { owner: owner.to_string(), base: current });
        Some(current.unwrap_or(1.0) * FLOATER_FADE)
    }

    /// `owner` shows no drop under `floater` any more. Returns the opacity to give back, or `None` when the floater
    /// is not faded or another window has taken the drop since.
    pub fn restore(&mut self, floater: &str, owner: &str) -> Option<f32> {
        if self.by_floater.get(floater)?.owner != owner {
            return None;
        }
        self.by_floater.remove(floater).map(|fade| fade.base.unwrap_or(1.0))
    }

    /// The drag is over: every floater back, whoever showed its drop.
    pub fn restore_all(&mut self) -> Vec<(String, f32)> {
        self.by_floater.drain().map(|(label, fade)| (label, fade.base.unwrap_or(1.0))).collect()
    }
}

#[cfg(test)]
mod floater_fade_tests {
    use super::*;

    #[test]
    fn fades_once_and_gives_back_what_the_floater_had() {
        let mut fades = FloaterFades::default();
        assert_eq!(fades.fade("f1", "main", Some(0.7)), Some(0.7 * FLOATER_FADE));
        assert_eq!(fades.fade("f1", "main", Some(0.7 * FLOATER_FADE)), None, "already faded: nothing more to apply");
        assert_eq!(fades.restore("f1", "main"), Some(0.7));
        assert_eq!(fades.restore("f1", "main"), None, "given back once");
    }

    #[test]
    fn a_floater_with_no_opacity_of_its_own_comes_back_fully_opaque() {
        let mut fades = FloaterFades::default();
        assert_eq!(fades.fade("f1", "main", None), Some(FLOATER_FADE));
        assert_eq!(fades.restore("f1", "main"), Some(1.0));
    }

    #[test]
    fn a_window_that_lost_the_drop_cannot_give_the_floater_back_over_the_one_that_has_it() {
        let mut fades = FloaterFades::default();
        fades.fade("f1", "a", Some(0.9));
        assert_eq!(fades.fade("f1", "b", Some(0.9 * FLOATER_FADE)), None);
        assert_eq!(fades.restore("f1", "a"), None, "a's late request, after b took the drop");
        assert_eq!(fades.restore("f1", "b"), Some(0.9), "and the base survived the change of owner");
    }

    #[test]
    fn the_end_of_the_drag_gives_every_floater_back() {
        let mut fades = FloaterFades::default();
        fades.fade("f1", "a", None);
        fades.fade("f2", "b", Some(0.5));
        let mut back = fades.restore_all();
        back.sort_by(|x, y| x.0.cmp(&y.0));
        assert_eq!(back, vec![("f1".to_string(), 1.0), ("f2".to_string(), 0.5)]);
        assert!(fades.restore_all().is_empty());
    }
}
