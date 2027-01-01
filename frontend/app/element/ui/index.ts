// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The line-style component set: every button, tab, choice and form control
// in the app is meant to come from here
// (docs/specs/SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md).
// scripts/check-ui-primitives.mjs counts what still doesn't.

export { Button, IconButton, type ButtonProps } from "./Button";
export { CloseButton } from "./CloseButton";
export { type PendingMode } from "./pending-press";
export { Card } from "./Card";
export { CardGrid } from "./CardGrid";
export { ConfirmPanel } from "./ConfirmPanel";
export { Field, useField } from "./Field";
export { EmptyState } from "./EmptyState";
export { FilterInput, SearchIcon } from "./FilterInput";
export { Kbd } from "./Kbd";
export {
    NumberInput,
    Select,
    Switch,
    TextArea,
    TextInput,
    type SelectOption,
} from "./inputs";
export { Menu, type MenuAction, type MenuEntry } from "./Menu";
export { MenuTrigger } from "./MenuTrigger";
export { openMenuAt } from "./open-menu-at";
export { Notice } from "./Notice";
export { PaneBody, PaneScroll } from "./PaneBody";
export { Pill, type PillTone } from "./Pill";
export { SectionHeader } from "./SectionHeader";
export { SidePanel } from "./SidePanel";
export { SegmentedControl, type SegmentedOption } from "./SegmentedControl";
export { type UiTone } from "./shared";
export { StatusDot, type StatusTone } from "./StatusDot";
export {
    FilterChip,
    FilterChips,
    Tag,
    TagList,
    type TagSpec,
} from "./Tag";
export {
    TabbedPane,
    tabbedPaneLayout,
    tabId,
    tabPanelId,
    Tabs,
    type TabItem,
} from "./Tabs";
