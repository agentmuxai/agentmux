// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The header strip of a browser pane an agent drives: who drives it, its site
// limit, Take over, Auto-approve (SPEC_BROWSER_PANE_BYPASS_2026_10_16.md §3;
// the spec's "Bypass", renamed for people), Pause, and the Log of what the
// agent did (PLAN_BROWSER_DRIVER_FIXES_2026_10_17.md §5).
//
// Auto-approve's confirmation and the Log are panels in the pane's own flow,
// not floating popovers: the page is a native window drawn over anything
// layered on it, and the panels must stay inside the pane's DOM, where no
// other agent's UI click can reach (spec §5).

import { Button } from "@/app/element/ui";
import { agentDisplayName, followAgentNames } from "@/app/store/agent-names";
import { createSignal, Show, type JSX } from "solid-js";
import type { BrowserViewModel } from "./browser-model";
import { ActionLogPanel, BypassConfirm, BypassStrip, PlainStrip } from "./driven-by-strip-parts";
import { createDrivenBy } from "./driven-by-strip-state";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";

export function DrivenByStrip(props: { model: BrowserViewModel; agent: string }): JSX.Element {
    const t = createDrivenBy(props);
    const model = props.model;
    followAgentNames();
    // The agent is recorded by its id ("tess-2"); the strip says its name ("Tess").
    const p = {
        model,
        get agent() {
            return agentDisplayName(props.agent);
        },
    };
    return (
        <>
            <Show when={model.bypassAtom()} fallback={<PlainStrip t={t} p={p} />}>
                {(b) => <BypassStrip t={t} p={p} grant={b} />}
            </Show>
            <Show when={t.showLog()}>
                <ActionLogPanel model={model} agent={p.agent} onClose={() => t.setShowLog(false)} />
            </Show>
            <Show when={t.confirming() && !model.bypassAtom()}>
                <BypassConfirm t={t} p={p} />
            </Show>
        </>
    );
}

/** After Take over (or once no agent drives the pane) the log srv kept is
 *  still the person's to read: a slim strip with only its Log. */
export function ActionLogStrip(props: { model: BrowserViewModel }): JSX.Element {
    const [showLog, setShowLog] = createSignal(false);
    const entries = () => props.model.actionsAtom().entries;
    // Whoever drove it last: the newest entry's agent.
    followAgentNames();
    const agent = () => agentDisplayName(entries()[entries().length - 1]?.agent || "") || t("browserDriven.theAgent");
    return (
        <>
            <div class="browser-driven-by browser-driven-by--ended" role="status">
                <div class="browser-driven-by-who">
                    <i class="fa-solid fa-list" aria-hidden="true" />
                    <div class="browser-driven-by-message">
                        <span>
                            <Rich k="browserDriven.actionsHere" params={{ agent: agent() }} />
                        </span>
                    </div>
                </div>
                <div class="browser-driven-by-actions">
                    <Button
                        density="compact"
                        class="browser-actions-log-button"
                        pressed={showLog()}
                        title={t("browser.driven.logTitle", { agent: agent() })}
                        onClick={() => setShowLog(!showLog())}
                    >
                        {t("browser.driven.log", { n: String(props.model.actionsAtom().count) })}
                    </Button>
                </div>
            </div>
            <Show when={showLog()}>
                <ActionLogPanel model={props.model} agent={agent()} onClose={() => setShowLog(false)} />
            </Show>
        </>
    );
}
