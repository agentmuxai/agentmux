// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Settings → Appearance → Widget colors: the color of every pane of each widget
 * type, the `pane:colors` setting.
 * docs/specs/SPEC_WIDGET_DEFAULT_PANE_COLORS_2026_10_05.md §3.5.
 */

import { t } from "@/app/i18n/i18n";
import { For, Show, type JSX } from "solid-js";

import { setWidgetColor } from "@/app/block/pane-color-menu";
import { isLightThemeActive, storedWidgetColor, widgetRoleColor } from "@/app/block/pane-identity";
import { listPaneTabs, type PaneTabManifest } from "@/app/store/pane-tab-registry";
import { PaletteSwatches } from "@/app/components/palette-swatches";
import { Button } from "@/app/element/ui";
import { getSettingsKeyAtom } from "@/app/store/block-atom-cache";
import { slotOf, type PaletteSlot } from "@/app/theme/palette";
import { makeIconClass } from "@/util/util";
import { set, SettingRow } from "../settings-controls";
import { trackSave } from "../settings-saved";

/** One row per registered widget, so a widget added later gets one too. */
export function WidgetColorsSettings(p: { id: string; label: string; description: string }): JSX.Element {
    const chosen = getSettingsKeyAtom("pane:colors");
    const widgets = () => listPaneTabs().filter((m) => !m.legacyOf);
    return (
        <>
            <SettingRow
                settingKey="pane:colors"
                id={p.id}
                label={p.label}
                description={p.description}
                control={
                    <Show when={Object.keys(chosen() ?? {}).length > 0}>
                        <Button onClick={() => set("pane:colors", null)}>{t("settingsWidgetColors.resetAll")}</Button>
                    </Show>
                }
            />
            <For each={widgets()}>{(m) => <WidgetColorRow manifest={m} />}</For>
        </>
    );
}

function WidgetColorRow(p: { manifest: PaneTabManifest }): JSX.Element {
    const view = () => p.manifest.view;
    const builtIn = () => p.manifest.defaultColor ?? p.manifest.defaultHue ?? null;
    const stored = () => storedWidgetColor(view());
    // The swatch shown as selected: the user's color, else the built-in one.
    const selected = () => (stored() === undefined ? builtIn() : stored());
    const preview = (role: "pill" | "identity") => widgetRoleColor(view(), isLightThemeActive(), role);
    // Picking the built-in color stores nothing, so the widget keeps following it.
    const pick = (slot: PaletteSlot | null) => {
        const id = slot ? slot.id : null;
        change(id === (slotOf(builtIn())?.id ?? null) ? undefined : id);
    };
    // The widgets share the one `pane:colors` setting: each row's flag is named for its own widget.
    const flagKey = () => `pane:colors:${view()}`;
    const change = (id: string | null | undefined) => trackSave([flagKey()], setWidgetColor(view(), id));
    return (
        <SettingRow
            settingKey={flagKey()}
            indent
            label={p.manifest.label}
            control={
                <div class="setting-widget-color">
                    <span
                        class="setting-widget-color-preview"
                        style={{
                            "background-color": preview("pill"),
                            "border-bottom-color": preview("identity"),
                        }}
                    >
                        <i class={makeIconClass(p.manifest.icon, true)} />
                        {p.manifest.label}
                    </span>
                    <PaletteSwatches
                        label={t("settingsWidgetColors.colorAria", { label: p.manifest.label })}
                        value={selected()}
                        noneLabel={t("settingsWidgetColors.none")}
                        onSelect={pick}
                    />
                    <Button
                        // Kept in the layout when hidden, so the swatches don't shift.
                        style={{ visibility: stored() === undefined ? "hidden" : "visible" }}
                        onClick={() => change(undefined)}
                    >
                        {t("settingsWidgetColors.reset")}
                    </Button>
                </div>
            }
        />
    );
}
