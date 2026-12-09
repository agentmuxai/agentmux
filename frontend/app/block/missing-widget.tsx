// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A widget's pane whose widget isn't running: removed, waiting for the
 * user's approval, changed since, turned off, invalid, or failed to load
 * (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §8.4). It says
 * which, and opens Settings → Widgets where the user can act on it. Once the
 * widget runs, the pane remounts with it.
 */

import { Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { openSettingsAt } from "@/app/view/settings/open-settings";
import { widgetPackages } from "@/app/store/widget-packages-store";
import { widgetLoadErrors } from "./widget-loader";

import "./missing-widget.scss";
import { t } from "@/app/i18n/i18n";

export function MissingWidget(props: { blockId: string; view: string }): JSX.Element {
    const packages = widgetPackages();
    // By its views, or, for an invalid package (which lists none), by the
    // id in the view's name, `ext:<id>/<pane>`.
    const idOfView = props.view.slice("ext:".length).split("/")[0];
    const pkg = () =>
        packages().find((p) => p.panes.some((pane) => pane.view === props.view)) ?? packages().find((p) => p.id === idOfView);
    const why = (): string => {
        const p = pkg();
        if (!p) return t("missingWidget.notInstalled");
        switch (p.state) {
            case "needs_approval":
                return t("missingWidget.needsApproval", { name: p.name });
            case "changed":
                return t("missingWidget.changed", { name: p.name });
            case "disabled":
                return t("missingWidget.disabled", { name: p.name });
            case "invalid":
                return t("missingWidget.invalid", { name: p.name, error: p.error ?? t("missingWidget.invalidFallback") });
            default: {
                const err = widgetLoadErrors()[p.id];
                return err ? t("missingWidget.didntLoad", { name: p.name, error: err }) : t("missingWidget.loading", { name: p.name });
            }
        }
    };
    const openSettings = () => void openSettingsAt("widgets");
    return (
        <div class="missing-widget" role="status">
            <i class={`fa-solid fa-${pkg()?.icon ?? "puzzle-piece"}`} aria-hidden="true" />
            <div class="missing-widget-text">{why()}</div>
            <Show when={pkg()?.state !== "approved" || widgetLoadErrors()[pkg()?.id ?? ""]}>
                <Button icon="puzzle-piece" onClick={openSettings}>
                    {t("missingWidget.openSettings")}
                </Button>
            </Show>
        </div>
    );
}
