// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A countdown's button whose press did not get through: what is counted down still happens, so its row says so. */

import { createSignal } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { reasonText } from "@/app/util/error-code";
import { isNoAnswer } from "@/app/util/press-answer";

export function createLostPresses() {
    // By request id: the line its row shows.
    const [lines, setLines] = createSignal<Readonly<Record<string, string>>>({});
    return {
        line: (id: string): string | undefined => lines()[id],
        clear: (id: string) => setLines(({ [id]: _gone, ...rest }) => rest),
        /** `action` is the label of the button that was pressed. */
        say: (id: string, action: string, e: unknown) =>
            setLines((all) => ({
                ...all,
                [id]: isNoAnswer(e) ? t("countdown.noAnswer", { action }) : t("countdown.didNotGoThrough", { action, reason: reasonText(e) }),
            })),
    };
}
