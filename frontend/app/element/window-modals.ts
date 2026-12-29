// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Whether a dialog covers this whole window, whoever opened it. One inside a tab or a pane leaves the header free. */

import { createSignal } from "solid-js";

const [open, setOpen] = createSignal(0);

export const windowModalOpen = (): boolean => open() > 0;

/** A `<Modal>` over the whole window opened. Returns what to call when it is gone. */
export function countWindowModal(): () => void {
    setOpen((n) => n + 1);
    return () => setOpen((n) => n - 1);
}
