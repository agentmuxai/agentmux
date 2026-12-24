// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What is left to reopen from the launcher's snapshot once "main" holds a saved window (a row of srv's).

use agentmux_common::ipc::WindowSnapshot;

/// The snapshot and its label → row ids, without the window whose row "main" now holds: reopening that one would show
/// one window twice and then close the row "main" uses. Its subwindows go under "main".
///
/// "main" can hold another window's row than the first window's (the first one was closed, or the rows were reordered).
/// When the first window is in the snapshot with a row of its own, it is reopened in that other window's place.
pub(super) fn beyond_main(
    mut windows: Vec<WindowSnapshot>,
    mut rows: Vec<(String, String)>,
    main_row: &str,
) -> (Vec<WindowSnapshot>, Vec<(String, String)>) {
    let Some(taken) = rows.iter().find(|(label, id)| label != "main" && id == main_row).map(|(label, _)| label.clone())
    else {
        return (windows, rows);
    };
    let first = rows
        .iter()
        .find(|(label, id)| label == "main" && id != main_row)
        .map(|(_, id)| id.clone())
        .filter(|_| windows.iter().any(|w| w.label == "main"));
    rows.retain(|(label, _)| *label != taken && label != "main");
    windows.retain(|w| w.label != taken);
    let reopens_first = first.is_some();
    for w in &mut windows {
        if reopens_first && w.label == "main" {
            w.label = taken.clone();
        }
        // What hung under the window "main" took goes under "main"; what hung under the first one follows it.
        w.parent_label = match w.parent_label.take() {
            Some(parent) if parent == taken => Some("main".to_string()),
            Some(parent) if reopens_first && parent == "main" => Some(taken.clone()),
            other => other,
        };
    }
    if let Some(id) = first {
        rows.push((taken, id));
    }
    (windows, rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::ipc::WindowKind;

    fn window(label: &str, parent: Option<&str>) -> WindowSnapshot {
        WindowSnapshot {
            label: label.to_string(),
            kind: if parent.is_some() { WindowKind::Subwindow } else { WindowKind::FullInstance },
            parent_label: parent.map(str::to_string),
            hwnd: None,
            visible: true,
            iconic: false,
            last_rect: None,
            foregrounded_since_open: true,
        }
    }

    fn rows(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(label, id)| (label.to_string(), id.to_string())).collect()
    }

    /// Each window as (label, parent), in label order.
    fn shape(windows: &[WindowSnapshot]) -> Vec<(&str, Option<&str>)> {
        let mut all: Vec<_> = windows.iter().map(|w| (w.label.as_str(), w.parent_label.as_deref())).collect();
        all.sort_unstable();
        all
    }

    #[test]
    fn the_window_whose_row_main_holds_is_not_opened_again_nor_its_row_closed() {
        let (windows, ids) =
            beyond_main(vec![window("window-x", None)], rows(&[("window-x", "id-x")]), "id-x");
        assert!(windows.is_empty(), "{:?}", shape(&windows));
        assert!(ids.is_empty(), "{ids:?}");
    }

    #[test]
    fn its_subwindows_go_under_main() {
        let (windows, ids) = beyond_main(
            vec![window("window-x", None), window("window-sub", Some("window-x"))],
            rows(&[("window-x", "id-x"), ("window-sub", "id-sub")]),
            "id-x",
        );
        assert_eq!(shape(&windows), [("window-sub", Some("main"))]);
        assert_eq!(ids, rows(&[("window-sub", "id-sub")]));
    }

    #[test]
    fn the_first_window_is_opened_again_when_main_holds_another_windows_row() {
        let (windows, ids) = beyond_main(
            vec![
                window("main", None),
                window("window-x", None),
                window("window-of-first", Some("main")),
                window("window-of-x", Some("window-x")),
            ],
            rows(&[("main", "id-first"), ("window-x", "id-x")]),
            "id-x",
        );
        assert_eq!(
            shape(&windows),
            [("window-of-first", Some("window-x")), ("window-of-x", Some("main")), ("window-x", None)]
        );
        assert_eq!(ids, rows(&[("window-x", "id-first")]), "it takes its own row");
    }

    #[test]
    fn nothing_changes_when_main_holds_the_first_windows_row_or_a_new_one() {
        let windows = vec![window("main", None), window("window-x", None)];
        let ids = rows(&[("main", "id-first"), ("window-x", "id-x")]);
        for main_row in ["id-first", "id-new"] {
            let (got, got_ids) = beyond_main(windows.clone(), ids.clone(), main_row);
            assert_eq!(shape(&got), [("main", None), ("window-x", None)], "{main_row}");
            assert_eq!(got_ids, ids, "{main_row}");
        }
    }
}
