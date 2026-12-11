// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { createMemo, createSignal, type Accessor } from "solid-js";
import { paneZoom } from "@/app/store/pane-zoom-local";

export { WARDEN_SECTION_LABELS, WARDEN_SECTIONS, type WardenSection } from "./warden-sections";
import { WARDEN_SECTION_LABELS } from "./warden-sections";

/** Warden's state behind its native pane tab (warden.tsx). */
export class WardenViewModel {
    viewType = "warden";
    blockId: string;
    // Per-pane zoom, the same term:zoom metadata + clamp range as the other panes.
    zoomAtom: Accessor<number>;
    /** Whether the pane is on screen (its tab active, its window shown). */
    shown: Accessor<boolean>;
    viewName: Accessor<string>;
    /** How many jobs are failing: shown in the title. Set by the Jobs manager while it is shown. */
    jobsFailing: Accessor<number>;
    setJobsFailing: (n: number) => void;

    constructor(ctx: PaneTabHostContext) {
        this.blockId = ctx.blockId;
        this.zoomAtom = createMemo<number>(() => paneZoom(ctx.blockId, ctx.meta()));
        this.shown = createMemo(() => (ctx.visibility?.() ?? "active") === "active");
        const [jobsFailing, setJobsFailing] = createSignal(0);
        this.jobsFailing = jobsFailing;
        this.setJobsFailing = setJobsFailing;
        this.viewName = createMemo<string>(() =>
            jobsFailing() > 0
                ? t("wardenTitle.failing", { name: WARDEN_SECTION_LABELS.jobs, n: String(jobsFailing()) })
                : WARDEN_SECTION_LABELS.jobs
        );
    }
}
