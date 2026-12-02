// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The command palette, built once and kept hidden, so a press only shows it.
//
// Building the palette on the press (its panel, its search line and a screenful of rows) leaves the frame that shows it
// late: a press on a window that is idle can wait half a second for it. After the window's first idle moment the host
// builds the palette once, closed (`keepMounted`: laid out, not drawn, inert), and an open is then `CommandPaletteReveal`
// taking its place in the modal stack, which only flips the kept palette to shown, and a close flips it back. One palette
// a window: each window loads this module for itself.
//
// The reveal is still a modal entry (`openModal`), so everything that asks whether a modal is open (the window's keys, the
// focus manager, the side buttons, the recycle governor) and the global Escape keep answering as they did.

import type { ModalCloseProps } from "@/app/store/modalmodel";
import { createSignal, onCleanup, type JSX } from "solid-js";
import { render } from "solid-js/web";
import { CommandPaletteModal } from "./command-palette";

const [revealed, setRevealed] = createSignal(false);
let closeRevealed: (() => void) | null = null;
let disposeHost: (() => void) | null = null;

/** Whether this window's palette is built and kept (an open then only shows it). */
export function commandPaletteHostBuilt(): boolean {
    return disposeHost !== null;
}

/**
 * Builds this window's palette, hidden. Once. It mounts its own panel into the window's body, so the tree it is rendered
 * from is a box that is never in the page.
 */
export function mountCommandPaletteHost(): void {
    if (disposeHost) return;
    const box = document.createElement("div");
    const dispose = render(() => <CommandPaletteModal keepMounted open={revealed()} close={() => closeRevealed?.()} />, box);
    disposeHost = () => {
        dispose();
        disposeHost = null;
    };
}

/** Takes the kept palette away (a test, and a window that is going). */
export function unmountCommandPaletteHost(): void {
    disposeHost?.();
    setRevealed(false);
    closeRevealed = null;
}

/**
 * The palette's entry in the modal stack. With the kept palette built it renders nothing and shows it while it is in the
 * stack; a press that comes before it is built (a key held through startup) builds the palette in place, as it always did.
 */
export const CommandPaletteReveal = (props: ModalCloseProps): JSX.Element => {
    if (!disposeHost) return <CommandPaletteModal close={props.close} />;
    closeRevealed = props.close;
    setRevealed(true);
    onCleanup(() => {
        closeRevealed = null;
        setRevealed(false);
    });
    return null;
};
