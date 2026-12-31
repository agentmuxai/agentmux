// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Appearance settings, the views: the rows of appearance-section.tsx in groups, each reading its value from the settings.

import { Select } from "@/app/element/ui";
import { For, Show, type JSX } from "solid-js";

import { DEFAULT_THEME_ID, isKnownTheme, THEME_OPTIONS } from "@/app/menu/base-menus";
import { clampOpacity, OPACITY_STEPS } from "@/app/store/window-opacity/steps";
import { hostHas } from "@/util/host-caps";
import { NumberControl, SettingRow, SliderControl, ToggleControl, set } from "../settings-controls";
import type { APPEARANCE_SETTINGS as AppearanceSettings } from "./appearance-section";
import { LanguageRow } from "./language-row";
import { MagnifiedSizeRow } from "./magnified-size-row";

type Rows = { s: () => any; rows: typeof AppearanceSettings };

/** The theme: one list of the Omarchy palettes, in Omarchy's order, the first being the default. */
function ThemeControl(props: { theme: () => string; label: string }): JSX.Element {
    return (
        <Select class="setting-select" ariaLabel={props.label} value={props.theme()} onChange={(id) => set("window:theme", id)}>
            <For each={THEME_OPTIONS}>{(t) => <option value={t.id}>{t.label}</option>}</For>
        </Select>
    );
}

/** The theme, the language and the startup splash. */
export function ThemeRows(props: Rows): JSX.Element {
    const { s, rows } = props;
    return (
        <>
            <SettingRow
                settingKey="window:theme"
                id={rows.theme.id}
                label={rows.theme.label}
                description={rows.theme.description}
                control={<ThemeControl label={rows.theme.label} theme={() => (isKnownTheme(s()["window:theme"]) ? (s()["window:theme"] as string) : DEFAULT_THEME_ID)} />}
            />
            <LanguageRow />
            <SettingRow
                settingKey="splash:disabled"
                id={rows.splash.id}
                label={rows.splash.label}
                description={rows.splash.description}
                control={
                    <ToggleControl
                        // Stored inverted (`splash:disabled`, false by default) because
                        // the launcher reads the raw file before any of this code runs;
                        // the label stays positive so the toggle reads the way the
                        // splash behaves.
                        checked={!(s()["splash:disabled"] as boolean)}
                        onChange={(v) => set("splash:disabled", !v)}
                    />
                }
            />
        </>
    );
}

/** Window transparency, and, while it is on, its opacity and blur; none of it on a host that cannot do it. */
export function TransparencyRows(props: Rows): JSX.Element {
    const { s, rows } = props;
    const transparent = () => !!(s()["window:transparent"] as boolean);
    return (
        <Show when={hostHas("windowTransparency")}>
            <SettingRow
                settingKey="window:transparent"
                id={rows.transparency.id}
                label={rows.transparency.label}
                description={rows.transparency.description}
                control={<ToggleControl checked={transparent()} onChange={(v) => set("window:transparent", v)} />}
            />
            <Show when={transparent()}>
                <SettingRow
                    settingKey="window:opacity"
                    id={rows.opacity.id}
                    indent
                    label={rows.opacity.label}
                    description={rows.opacity.description}
                    control={
                        <SliderControl
                            stops={OPACITY_STEPS}
                            format={(v) => `${Math.round(v * 100)}%`}
                            value={clampOpacity((s()["window:opacity"] as number) ?? 0.8)}
                            onChange={(v) => set("window:opacity", v)}
                        />
                    }
                />
                <SettingRow
                    settingKey="window:blur"
                    id={rows.blur.id}
                    indent
                    label={rows.blur.label}
                    description={rows.blur.description}
                    control={
                        <ToggleControl
                            checked={!!(s()["window:blur"] as boolean)}
                            onChange={(v) => set("window:blur", v)}
                        />
                    }
                />
            </Show>
        </Show>
    );
}

/** The gap between tiled panes. */
export function PaneGapRow(props: Rows): JSX.Element {
    const { s, rows } = props;
    return (
        <SettingRow
            settingKey="window:tilegapsize"
            id={rows.paneGap.id}
            label={rows.paneGap.label}
            description={rows.paneGap.description}
            control={
                <NumberControl
                    class="setting-number"
                    min={0}
                    max={20}
                    step={1}
                    parse="int"
                    value={(s()["window:tilegapsize"] as number) ?? 3}
                    onChange={(v) => set("window:tilegapsize", v)}
                />
            }
        />
    );
}

/** The four numbers of a magnified pane (the section's header is the caller's). */
export function MagnifyRows(props: Rows): JSX.Element {
    const { s, rows } = props;
    return (
        <>
            <SettingRow
                settingKey="window:magnifiedblockopacity"
                id={rows.magnifiedOpacity.id}
                label={rows.magnifiedOpacity.label}
                description={rows.magnifiedOpacity.description}
                control={
                    <SliderControl
                        min={0}
                        max={1}
                        step={0.05}
                        value={(s()["window:magnifiedblockopacity"] as number) ?? 1}
                        onChange={(v) => set("window:magnifiedblockopacity", v)}
                    />
                }
            />
            <MagnifiedSizeRow s={s} row={rows.magnifiedSize} />
            <SettingRow
                settingKey="window:magnifiedblockblurprimarypx"
                id={rows.magnifiedBlurPrimary.id}
                label={rows.magnifiedBlurPrimary.label}
                description={rows.magnifiedBlurPrimary.description}
                control={
                    <NumberControl
                        class="setting-number"
                        min={0}
                        step={1}
                        parse="int"
                        value={(s()["window:magnifiedblockblurprimarypx"] as number) ?? 0}
                        onChange={(v) => set("window:magnifiedblockblurprimarypx", v)}
                    />
                }
            />
            <SettingRow
                settingKey="window:magnifiedblockblursecondarypx"
                id={rows.magnifiedBlurSecondary.id}
                label={rows.magnifiedBlurSecondary.label}
                description={rows.magnifiedBlurSecondary.description}
                control={
                    <NumberControl
                        class="setting-number"
                        min={0}
                        step={1}
                        parse="int"
                        value={(s()["window:magnifiedblockblursecondarypx"] as number) ?? 0}
                        onChange={(v) => set("window:magnifiedblockblursecondarypx", v)}
                    />
                }
            />
        </>
    );
}
