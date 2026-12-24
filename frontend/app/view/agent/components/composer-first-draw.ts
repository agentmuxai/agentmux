// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The account's place in the strip's first frame after a reload. The sign-in check answers a second or more after
 * the pane draws, and a slot that joins then wraps a full row. So when the pane was checked a moment before the
 * reload, the slot is there from the first frame, taking its room and not seen: nothing says "Logged in" until
 * the check has.
 */

import { createSignal, mergeProps, onCleanup, type Accessor } from "solid-js";

import { recallFromReload, rememberOverReload } from "@/app/util/reload-memory";

/** How long the room is kept for a check that never answers. */
export const HELD_ACCOUNT_MS = 8_000;

interface AccountProps {
    blockId?: string;
    authStatus?: "authenticated" | "unauthenticated" | "unknown";
    authEmail?: string;
}

interface Remembered {
    status: "authenticated" | "unauthenticated";
    email: string | null;
}

export function useHeldAccount<P extends AccountProps>(
    props: P,
    /** The slot is shown anyway, so there is nothing to hold. */
    shownAnyway: () => boolean
): { props: P; holding: Accessor<boolean> } {
    const key = props.blockId ? `signin:${props.blockId}` : undefined;
    const before = key ? recallFromReload<Remembered>(key) : undefined;
    const [expired, setExpired] = createSignal(false);
    if (before) {
        const timer = setTimeout(() => setExpired(true), HELD_ACCOUNT_MS);
        onCleanup(() => clearTimeout(timer));
    }
    const holding = (): boolean => !!before && !expired() && (props.authStatus ?? "unknown") === "unknown" && !shownAnyway();
    if (key) {
        onCleanup(
            rememberOverReload(key, () =>
                props.authStatus === "authenticated" || props.authStatus === "unauthenticated"
                    ? ({ status: props.authStatus, email: props.authEmail ?? null } satisfies Remembered)
                    : null
            )
        );
    }
    // While held, the slot is drawn as it was, so it takes the width it will have. The address can also arrive
    // after the check, so it is kept for as long as the room is.
    const held = mergeProps(props, {
        get authStatus() {
            return holding() ? before!.status : props.authStatus;
        },
        get authEmail() {
            return props.authEmail ?? (!expired() ? (before?.email ?? undefined) : undefined);
        },
    }) as P;
    return { props: held, holding };
}
