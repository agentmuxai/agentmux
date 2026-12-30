// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings → Widgets → Widget bar: every entry the widget bar knows about, pinned on the bar,
// kept in More, or hidden from both (and from the pane "+" picker). Reads the same config and
// the same model as the bar (getWidgetBarModel), with no copy of its own, so a change on the bar,
// in widgets.json or in settings.json shows here at once, and a change here shows on the bar.
// docs/specs/SPEC_WIDGET_BAR_VISIBILITY_SETTINGS_2026_10_12.md §4.

import { t } from "@/app/i18n/i18n";
import { createSignal, For, Show, type JSX } from "solid-js";

import { Button, IconButton, SegmentedControl, type SegmentedOption } from "@/app/element/ui";
import {
    getWidgetBarModel,
    movePinnedWidget,
    resetWidgetBar,
    setWidgetBarState,
    widgetIconStyle,
    type WidgetBarEntry,
    type WidgetBarState,
} from "@/app/window/action-widgets-config";
import { sectionProblem } from "@/app/store/pane-sections";
import { writeSettings } from "@/app/store/save-settings";
import { reasonText } from "@/app/util/error-code";
import { atoms } from "@/store/global";
import { makeIconClass } from "@/util/util";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";
import { SectionHeader, set, SettingRow, ToggleControl } from "../settings-controls";

import "./widget-bar-settings.scss";

export const WIDGET_BAR_SETTINGS = {
    bar: settingEntry({
        id: "widgets.bar",
        labelKey: "settings.widgetBar.bar.label",
        descriptionKey: "settings.widgetBar.bar.description",
        section: "widgets",
        keywords: ["widget bar", "toolbar", "pin", "unpin", "hide", "show", "more menu", "+ menu", "reorder", "widget:pinned", "widget:hidden"],
    }),
    iconOnly: settingEntry({
        id: "widgets.bar.icononly",
        labelKey: "settings.widgetBar.iconOnly.label",
        descriptionKey: "settings.widgetBar.iconOnly.description",
        section: "widgets",
        groupKey: "settings.widgetBar.group.widgetBar",
        keywords: ["compact widget bar", "hide labels", "icon-only", "widget:icononly"],
    }),
    reset: settingEntry({
        id: "widgets.bar.reset",
        labelKey: "settings.widgetBar.reset.label",
        descriptionKey: "settings.widgetBar.reset.description",
        section: "widgets",
        groupKey: "settings.widgetBar.group.widgetBar",
        keywords: ["default widgets", "restore", "unhide all"],
    }),
} satisfies Record<string, SettingsIndexEntry>;

function topLevelOptions(entry: WidgetBarEntry): SegmentedOption<WidgetBarState>[] {
    return [
        { value: "pinned", label: t("settingsWidgetBar.pinned") },
        { value: "more", label: t("settingsWidgetBar.more") },
        { value: "hidden", label: t("settingsWidgetBar.hidden"), disabled: !entry.canHide },
    ];
}

function childOptions(entry: WidgetBarEntry): SegmentedOption<WidgetBarState>[] {
    return [
        { value: "group", label: t("settingsWidgetBar.inGroup") },
        { value: "pinned", label: t("settingsWidgetBar.pinned") },
        { value: "hidden", label: t("settingsWidgetBar.hidden"), disabled: !entry.canHide },
    ];
}

/** "from package acme.board" for an installed widget's entry (`ext@acme.board/main`). */
function sourceNote(key: string): string | null {
    const m = /^ext@([^/]+)\//.exec(key);
    return m ? t("settingsWidgetBar.fromPackage", { name: m[1] }) : null;
}

/** What's wrong with an entry's `"section"` (widgets.json), or null: a section its pane doesn't
 *  declare would quietly open the pane's default one. */
function sectionNote(widget: WidgetConfigType): string | null {
    if (!widget.section) return null;
    const view = widget.blockdef?.meta?.view as string | undefined;
    return sectionProblem(view, widget.section);
}

export function WidgetBarSettings(): JSX.Element {
    const settings = (): Record<string, any> => atoms.fullConfigAtom()?.settings ?? {};
    const wmap = (): Record<string, WidgetConfigType> => atoms.fullConfigAtom()?.widgets ?? {};
    const model = () => getWidgetBarModel(settings(), wmap());
    const [error, setError] = createSignal<string | null>(null);

    // Every write goes through SetConfigCommand; the config event that follows re-renders this
    // list and the bar together, so there is no local state to keep in step.
    const write = (f: () => Promise<void>) => {
        f().then(
            () => setError(null),
            (e: unknown) => setError(reasonText(e))
        );
    };
    const setState = (entry: WidgetBarEntry, state: WidgetBarState) =>
        write(() => setWidgetBarState(entry.key, state, settings(), wmap(), writeSettings));

    const Row = (p: { entry: WidgetBarEntry; child?: boolean }): JSX.Element => (
        <div
            class="widget-bar-row"
            classList={{ "widget-bar-row--child": !!p.child, "widget-bar-row--hidden": p.entry.state === "hidden" }}
            data-widget-key={p.entry.key}
        >
            <span class="widget-bar-row-icon widget-icon" style={widgetIconStyle(p.entry.widget)}>
                <i class={makeIconClass(p.entry.widget.icon, true, { defaultIcon: "window-maximize" })} />
            </span>
            <span class="widget-bar-row-label">
                {p.entry.widget.label ?? p.entry.shortName}
                <Show when={sourceNote(p.entry.key)}>{(note) => <span class="widget-bar-row-note">{note()}</span>}</Show>
                <Show when={!p.entry.canHide}>
                    <span class="widget-bar-row-note">{t("settingsWidgetBar.alwaysAvailable")}</span>
                </Show>
                <Show when={sectionNote(p.entry.widget)}>
                    {(note) => (
                        <span class="widget-bar-row-note widget-bar-row-problem" role="note">
                            ⚠ {note()}
                        </span>
                    )}
                </Show>
            </span>
            <span class="widget-bar-row-move">
                {/* Any pinned entry, a promoted child too: limits from its place on the bar. */}
                <Show when={p.entry.state === "pinned"}>
                    <IconButton
                        icon="arrow-up"
                        label={t("settingsWidgetBar.moveLeft")}
                        disabled={p.entry.pinIndex === 0}
                        onClick={() => write(() => movePinnedWidget(p.entry.shortName, -1, settings(), wmap(), writeSettings))}
                    />
                    <IconButton
                        icon="arrow-down"
                        label={t("settingsWidgetBar.moveRight")}
                        disabled={p.entry.pinIndex === (p.entry.pinCount ?? 0) - 1}
                        onClick={() => write(() => movePinnedWidget(p.entry.shortName, 1, settings(), wmap(), writeSettings))}
                    />
                </Show>
            </span>
            <SegmentedControl
                density="compact"
                ariaLabel={t("settingsWidgetBar.entryAria", { name: p.entry.widget.label ?? p.entry.shortName })}
                options={p.child ? childOptions(p.entry) : topLevelOptions(p.entry)}
                value={p.entry.state}
                onChange={(state) => setState(p.entry, state)}
            />
        </div>
    );

    return (
        <>
            <SectionHeader label={WIDGET_BAR_SETTINGS.bar.label} />
            <div id={`setting-${WIDGET_BAR_SETTINGS.bar.id}`} class="setting-row widget-bar-settings">
                <div class="setting-devices-description">{WIDGET_BAR_SETTINGS.bar.description}</div>
                <div class="widget-bar-list" role="list" aria-label={t("settingsWidgetBar.listAria")}>
                    <For each={model()}>
                        {(entry) => (
                            <div role="listitem">
                                <Row entry={entry} />
                                <For each={entry.children}>{(child) => <Row entry={child} child />}</For>
                            </div>
                        )}
                    </For>
                </div>
                <Show when={error()}>
                    {(msg) => (
                        <div class="settings-config-error" role="alert">
                            {msg()}
                        </div>
                    )}
                </Show>
            </div>
            <SettingRow
                settingKey="widget:icononly"
                id={WIDGET_BAR_SETTINGS.iconOnly.id}
                label={WIDGET_BAR_SETTINGS.iconOnly.label}
                description={WIDGET_BAR_SETTINGS.iconOnly.description}
                control={
                    <ToggleControl
                        checked={!!(settings()["widget:icononly"] as boolean)}
                        onChange={(v) => set("widget:icononly", v)}
                    />
                }
            />
            <SettingRow
                id={WIDGET_BAR_SETTINGS.reset.id}
                label={WIDGET_BAR_SETTINGS.reset.label}
                description={WIDGET_BAR_SETTINGS.reset.description}
                control={
                    <Button icon="rotate-left" onClick={() => write(() => resetWidgetBar(writeSettings))}>
                        {t("settingsWidgetBar.reset")}
                    </Button>
                }
            />
        </>
    );
}
