// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The platform-neutral menu model the tray backends render.
//!
//! Kept as data rather than backend types so the menu's composition is
//! unit-testable without a display server, and so the desktop tray and the
//! Headless helper share one model.

/// A menu entry: a clickable item (action id), a submenu, or a separator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    Item {
        /// The id handed back when the person picks this item.
        id: String,
        label: String,
        enabled: bool,
        /// `Some` for a check item (its current state); `None` for a plain item.
        checked: Option<bool>,
    },
    Submenu {
        label: String,
        items: Vec<MenuEntry>,
    },
    Separator,
}

impl MenuEntry {
    pub fn item(id: impl Into<String>, label: impl Into<String>) -> MenuEntry {
        MenuEntry::Item {
            id: id.into(),
            label: label.into(),
            enabled: true,
            checked: None,
        }
    }

    pub fn heading(label: impl Into<String>) -> MenuEntry {
        MenuEntry::Item {
            id: String::new(),
            label: label.into(),
            enabled: false,
            checked: None,
        }
    }

    pub fn check(id: impl Into<String>, label: impl Into<String>, checked: bool, enabled: bool) -> MenuEntry {
        MenuEntry::Item {
            id: id.into(),
            label: label.into(),
            enabled,
            checked: Some(checked),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_and_heading_carry_their_state() {
        let item = MenuEntry::item("open", "Open in browser");
        assert_eq!(
            item,
            MenuEntry::Item {
                id: "open".into(),
                label: "Open in browser".into(),
                enabled: true,
                checked: None,
            }
        );
        let heading = MenuEntry::heading("AgentMux Headless v1.2.3");
        assert!(matches!(heading, MenuEntry::Item { enabled: false, .. }));
        let check = MenuEntry::check("login", "Start at login", true, false);
        assert!(matches!(check, MenuEntry::Item { checked: Some(true), enabled: false, .. }));
    }
}
