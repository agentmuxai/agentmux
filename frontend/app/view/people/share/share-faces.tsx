// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// ShareFaces: the control a pane puts in its header for the thing it shows (a Kanban board; later the Audit, a file, the
// Atlas). The faces are the people it is shared with now, and one button opens the share panel. It is shown only where the
// thing can be shared; a pane that may never be shared (Vault, Terminal, Browser, an agent's own) does not use it.

import { AnchoredPopover } from "@/app/element/anchored-popover";
import { tip } from "@/app/element/tip";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createSignal, For, Show, type JSX } from "solid-js";
import { initialOf, personName, type ShareKind } from "../people-model";
import { SharePanel } from "./share-panel";
import { createShareState } from "./share-state";
import "./share.scss";

/** How many faces show before "+n". */
const FACES_SHOWN = 3;

/** `thingRef` is the board id, agent uid, path or `*` (not `ref`: Solid reads a `ref` prop on a component as an element callback). */
export function ShareFaces(props: { kind: ShareKind; thingRef: string; title: string }): JSX.Element {
    const state = createShareState(() => ({ kind: props.kind, ref: props.thingRef }));
    const [open, setOpen] = createSignal(false);
    let anchor: HTMLSpanElement | undefined;
    const faces = () => state.sharedPeople();
    const names = () => faces().map(personName).join(", ");
    return (
        <span class="share-faces" data-testid="share-faces">
            {/* The panel hangs from the button alone: a face added or removed must not move it under the pointer. */}
            <span ref={anchor} class="share-faces__anchor">
                <Button
                    density="compact"
                    icon="user-group"
                    aria-expanded={open()}
                    aria-label={t("people.share.open", { what: props.title })}
                    data-testid="share-open"
                    onClick={() => setOpen(!open())}
                >
                    {t("people.share.button")}
                </Button>
            </span>
            {/* The faces come after the button, so a face added or removed does not push the button (and the panel) sideways. */}
            <Show when={faces().length > 0}>
                <span class="share-faces__stack" {...tip(t("people.share.sharedWith", { names: names() }))}>
                    <For each={faces().slice(0, FACES_SHOWN)}>
                        {(p) => (
                            <span class="share-face" aria-hidden="true">
                                {initialOf(p)}
                            </span>
                        )}
                    </For>
                    <Show when={faces().length > FACES_SHOWN}>
                        <span class="share-face share-face--more" aria-hidden="true">
                            +{faces().length - FACES_SHOWN}
                        </span>
                    </Show>
                </span>
            </Show>
            <Show when={open()}>
                <AnchoredPopover
                    anchor={anchor}
                    placement="bottom-end"
                    // Inside its own pane, narrowing to it: a narrow Kanban or Atlas pane must not have the panel hang over its neighbour.
                    containWithin={() => anchor?.closest<HTMLElement>("[data-blockid]")}
                    fitWidth
                    fitHeight
                    operatorOnly
                    onDismiss={() => setOpen(false)}
                    class="share-popover"
                    role="dialog"
                    aria-label={t("people.share.title", { what: props.title })}
                >
                    <SharePanel title={props.title} state={state} />
                </AnchoredPopover>
            </Show>
        </span>
    );
}
