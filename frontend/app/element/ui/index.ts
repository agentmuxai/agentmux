// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The line-style component set: every button, tab, choice and form control
// in the app is meant to come from here
// (docs/specs/SPEC_UI_LINE_STYLE_COMPONENT_SYSTEM_2026_10_05.md).
// scripts/check-ui-primitives.mjs counts what still doesn't.

export { Button, IconButton, type ButtonProps, type ButtonVariant, type IconButtonProps } from "./Button";
export { CloseButton, type CloseButtonProps, type CloseButtonSize } from "./CloseButton";
export { PENDING_SPINNER_DELAY_MS, type PendingMode } from "./pending-press";
export { Card, type CardProps } from "./Card";
export { CardGrid, columnsFor, rowEnd, type CardGridProps } from "./CardGrid";
export { ConfirmPanel, type ConfirmPanelProps } from "./ConfirmPanel";
export { Field, useField, type FieldProps } from "./Field";
export { EmptyState, type EmptyStateProps } from "./EmptyState";
export { FilterInput, SearchIcon, type FilterInputProps } from "./FilterInput";
export { Kbd, type KbdProps } from "./Kbd";
export {
    NumberInput,
    Select,
    Switch,
    TextArea,
    TextInput,
    type NumberInputProps,
    type SelectOption,
    type SelectProps,
    type SwitchProps,
    type TextAreaProps,
    type TextInputProps,
} from "./inputs";
export { Menu, type MenuAnchor, type MenuEntry, type MenuProps } from "./Menu";
export { MenuTrigger, type MenuTriggerProps } from "./MenuTrigger";
export { menuEntriesFrom, openMenuAt } from "./open-menu-at";
export { Notice, type NoticeProps, type NoticeTone } from "./Notice";
export { PaneBody, PaneScroll, type PaneBodyProps, type PaneScrollProps } from "./PaneBody";
export { Pill, type PillProps, type PillTone } from "./Pill";
export { TreeList, placesIn, type TreeListProps, type TreeListRow, type TreePlace } from "./TreeList";
export { SectionHeader, type SectionHeaderProps } from "./SectionHeader";
export { Swatch, SwatchGrid, type SwatchGridProps, type SwatchOption, type SwatchProps } from "./Swatch";
export { SidePanel, type SidePanelProps } from "./SidePanel";
export { SegmentedControl, type SegmentedControlProps, type SegmentedOption } from "./SegmentedControl";
export { densityClass, type UiDensity, type UiTone } from "./shared";
export { StatusDot, type StatusDotProps, type StatusTone } from "./StatusDot";
export {
    FilterChip,
    FilterChips,
    Tag,
    TagList,
    TAG_GROUPS,
    type FilterChipProps,
    type FilterChipsProps,
    type TagCorner,
    type TagGroup,
    type TagKind,
    type TagListProps,
    type TagProps,
    type TagSpec,
    type TagTone,
} from "./Tag";
export {
    TabbedPane,
    tabbedPaneLayout,
    tabId,
    tabPanelId,
    Tabs,
    type TabbedPaneLayout,
    type TabbedPaneProps,
    type TabItem,
    type TabsProps,
} from "./Tabs";
