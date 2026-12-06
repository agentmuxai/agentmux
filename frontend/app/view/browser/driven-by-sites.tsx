// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The "6 sites" chip on the driven-by strip while Auto-approve is on, and the popover that lists them, one a line.
 * The strip names how many sites the grant covers; the list opens the moment the pointer is on the chip or it takes
 * focus (no rest first), and a click keeps it open until an outside press or Esc. Read-only: nothing in it acts, so the
 * pane's page being a native window drawn under it (AnchoredPopover cuts it out) is the only care it needs.
 */

import { hoverPanelMayOpen, onHoverPanelsBlocked } from "@/app/drag/drag-session";
import { AnchoredPopover } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { t as tr } from "@/app/i18n/i18n";
import { createSignal, For, onCleanup, Show, type JSX } from "solid-js";
import { siteLabel } from "./bypass";

export function SitesChip(props: { origins: readonly string[]; agent: string }): JSX.Element {
    const head = () => tr("browser.driven.sitesHead", { agent: props.agent });
    const [hover, setHover] = createSignal(false);
    const [focus, setFocus] = createSignal(false);
    const [pinned, setPinned] = createSignal(false);
    // Esc, an outside press and the click that unpins close it even while the pointer or focus is still on the chip
    // (a click focuses the button); the pointer coming back or the chip taking focus again opens it anew.
    const [dismissed, setDismissed] = createSignal(false);
    const [anchor, setAnchor] = createSignal<HTMLElement>();
    // While a pane or a tab is dragged no hover panel opens (drag-session.ts); focus and a click are the person's own.
    const open = () => !dismissed() && ((hover() && hoverPanelMayOpen()) || focus() || pinned());
    onCleanup(onHoverPanelsBlocked(() => setHover(false)));
    const dismiss = () => {
        setPinned(false);
        setDismissed(true);
    };
    return (
        <>
            <Button
                density="compact"
                ref={setAnchor}
                class="browser-sites-chip"
                aria-haspopup="true"
                aria-expanded={open()}
                onPointerEnter={() => {
                    if (!hoverPanelMayOpen()) return;
                    setDismissed(false);
                    setHover(true);
                }}
                onPointerLeave={() => setHover(false)}
                onFocus={() => {
                    setDismissed(false);
                    setFocus(true);
                }}
                onBlur={() => setFocus(false)}
                onClick={() => {
                    if (pinned()) return dismiss();
                    // An explicit click opens it again after Esc or a second click closed it.
                    setDismissed(false);
                    setPinned(true);
                }}
            >
                {tr("browser.driven.sites", { count: props.origins.length })}
            </Button>
            <Show when={open()}>
                <AnchoredPopover
                    anchor={anchor()}
                    placement="bottom-start"
                    gutter={4}
                    fitHeight
                    shellClass="anchored-popover--menu"
                    class="menu browser-sites-popover"
                    role="group"
                    aria-label={head()}
                    onDismiss={dismiss}
                >
                    <div class="browser-sites-popover-head">{head()}</div>
                    <ul class="browser-sites-list">
                        <For each={props.origins}>{(origin) => <li>{siteLabel(origin)}</li>}</For>
                    </ul>
                </AnchoredPopover>
            </Show>
        </>
    );
}
