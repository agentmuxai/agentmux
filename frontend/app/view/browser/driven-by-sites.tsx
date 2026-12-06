// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The "6 sites" chip on the driven-by strip while Auto-approve is on, and the popover that lists them, one a line.
 * The strip names how many sites the grant covers; the list opens the moment the pointer is on the chip or it takes
 * focus (no rest first), and a click keeps it open until an outside press or Esc. Read-only: nothing in it acts, so the
 * pane's page being a native window drawn under it (AnchoredPopover cuts it out) is the only care it needs.
 */

import { AnchoredPopover } from "@/app/element/anchored-popover";
import { t as tr } from "@/app/i18n/i18n";
import { createSignal, For, Show, type JSX } from "solid-js";
import { siteLabel } from "./bypass";

export function SitesChip(props: { origins: readonly string[]; agent: string }): JSX.Element {
    const head = () => tr("browser.driven.sitesHead", { agent: props.agent });
    const [hover, setHover] = createSignal(false);
    const [focus, setFocus] = createSignal(false);
    const [pinned, setPinned] = createSignal(false);
    const [anchor, setAnchor] = createSignal<HTMLElement>();
    const open = () => hover() || focus() || pinned();
    return (
        <>
            <button
                type="button"
                ref={setAnchor}
                class="browser-sites-chip"
                aria-haspopup="true"
                aria-expanded={open()}
                onPointerEnter={() => setHover(true)}
                onPointerLeave={() => setHover(false)}
                onFocus={() => setFocus(true)}
                onBlur={() => setFocus(false)}
                onClick={() => setPinned(!pinned())}
            >
                {tr("browser.driven.sites", { count: props.origins.length })}
            </button>
            <Show when={open()}>
                <AnchoredPopover
                    anchor={anchor()}
                    placement="bottom-start"
                    gutter={4}
                    shellClass="anchored-popover--menu"
                    class="menu browser-sites-popover"
                    role="group"
                    aria-label={head()}
                    onDismiss={() => {
                        setPinned(false);
                        setHover(false);
                    }}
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
