// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { TermViewModel } from "@/app/view/term/termViewModel";
import { setFaintBackground } from "@/app/view/term/termfaint";
import { computeTheme } from "@/app/view/term/termutil";
import { TermWrap } from "@/app/view/term/termwrap";
import { atoms } from "@/app/store/global";
import { createEffect, createMemo } from "solid-js";
import type { JSX } from "solid-js";

interface TermThemeProps {
    blockId: string;
    termRef: { current: TermWrap | null };
    model: TermViewModel;
}

function TermThemeUpdater(props: TermThemeProps): JSX.Element {
    const theme = createMemo(() => {
        const fullConfig = atoms.fullConfigAtom();
        // A terminal with no theme of its own takes the window theme's
        // palette, from the token table, and follows the pane's gated surface
        // theme: a dormant terminal re-themes on show, not on the settle (§4.5).
        const surfaceTheme = props.model.surfaceTheme();
        const blockTermTheme = props.model.termThemeNameAtom();
        const transparency = props.model.termTransparencyAtom();
        return computeTheme(fullConfig, blockTermTheme, transparency, surfaceTheme);
    });

    createEffect(() => {
        const [t, background] = theme();
        if (props.termRef.current?.terminal) {
            setFaintBackground(props.termRef.current.terminal, background);
            props.termRef.current.terminal.options.theme = t;
        }
    });

    return null;
}

export { TermThemeUpdater };
