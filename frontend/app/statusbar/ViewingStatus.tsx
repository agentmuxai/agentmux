// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { For, Show, createEffect, createSignal, type JSX } from "solid-js";

import { AnchoredPopover } from "@/app/element/anchored-popover";
import { PlaceText } from "@/app/element/PlaceLink";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { StatusChip } from "./StatusChip";
import { createViewing, type Viewer, type ViewingState } from "./viewing-state";

/** The kind of a device, as the panel names it. */
function kindLabel(kind: string): string {
    if (kind === "away") return t("viewing.kind.away");
    return kind === "computer" ? t("viewing.kind.computer") : t("viewing.kind.phone");
}

function ViewerRow(props: { v: ViewingState; viewer: Viewer }): JSX.Element {
    const stopping = () => props.v.stopping() === props.viewer.device_id;
    return (
        <div class="viewing-row">
            <div class="viewing-row-head">
                <span class="viewing-name">{props.viewer.device_name}</span>
                <span class="viewing-kind">{kindLabel(props.viewer.device_kind)}</span>
                <Button
                    tone="danger"
                    disabled={stopping()}
                    onClick={() => props.v.stop(props.viewer)}
                    aria-label={t("viewing.stopAria", { name: props.viewer.device_name })}
                >
                    {stopping() ? t("viewing.stopping") : t("viewing.stop")}
                </Button>
            </div>
            <For each={props.viewer.agents}>
                {(a) => (
                    <div class="viewing-agent">
                        <span class="viewing-agent-name">{a.agent}</span>
                        <Show when={a.driving}>
                            <span class="viewing-driving">{t("viewing.driving")}</span>
                        </Show>
                    </div>
                )}
            </For>
        </div>
    );
}

/** The panel: each device watching, the agents it watches (and which it drives), and Stop viewing for each. */
function ViewingPanel(props: {
    v: ViewingState;
    anchor: HTMLElement | undefined;
    onClose: (reason: "outside" | "escape") => void;
}): JSX.Element {
    return (
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-end"
            onDismiss={props.onClose}
            class="status-bar-popover viewing-popover"
            fitHeight
            role="dialog"
            aria-label={t("viewing.title")}
            style={{ width: "320px" }}
        >
            <div class="status-bar-popover-section-title">{t("viewing.title")}</div>
            <Show when={props.v.error()}>
                <div class="viewing-error" role="alert">
                    {t("viewing.stopFailed", { error: props.v.error() ?? "" })}
                </div>
            </Show>
            <For each={props.v.viewers()}>{(viewer) => <ViewerRow v={props.v} viewer={viewer} />}</For>
            <div class="viewing-note">
                <PlaceText k="viewing.note" />
            </div>
        </AnchoredPopover>
    );
}

/**
 * "<n> viewing": shown while any paired device (another computer or a phone) watches one of this computer's agents,
 * and "driving" while one of them has sent an agent a message in the last two minutes; its panel lists them with Stop
 * viewing for each (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.2). It
 * shows whether or not the agent's pane is open here, and no agent or viewer can hide it.
 */
export function ViewingStatus(): JSX.Element {
    const v = createViewing();
    const [open, setOpen] = createSignal(false);
    let trigger: HTMLButtonElement | undefined;
    const count = () => v.viewers().length;
    // The panel closes with the chip, so it doesn't open again by itself when the next device starts watching.
    createEffect(() => count() === 0 && setOpen(false));
    const driving = () => v.viewers().some((x) => x.driving);
    const label = () =>
        driving() ? t("viewing.chipDriving", { n: String(count()) }) : t("viewing.chip", { n: String(count()) });
    return (
        <Show when={count() > 0}>
            <StatusChip
                ref={(el) => (trigger = el)}
                class={driving() ? "status-viewing status-viewing--driving" : "status-viewing"}
                data-tip={t("viewing.tip")}
                aria-label={label()}
                aria-haspopup="dialog"
                aria-expanded={open()}
                onClick={() => setOpen(!open())}
            >
                <i class="fa-solid fa-eye status-icon" />
                <span>{label()}</span>
            </StatusChip>
            <Show when={open()}>
                <ViewingPanel
                    v={v}
                    anchor={trigger}
                    onClose={(reason) => {
                        setOpen(false);
                        // Esc gives the keyboard back to the chip; an outside click leaves focus where the person put it.
                        if (reason === "escape") trigger?.focus();
                    }}
                />
            </Show>
        </Show>
    );
}
