// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A place in the app named by its own two-part label, `Connectors > Assistants` (with `>` or `›`), in the person's
 * language. Never one word alone, and only where the context holds the places: an agent's replies.
 */

import { openPlaceEntity } from "../openers";
import type { Candidate, EntityKind } from "../types";

export const placeKind: EntityKind = {
    id: "place",
    priority: 50,
    recognise(text, ctx) {
        const found = ctx.places?.find(text) ?? [];
        return found.map((f): Candidate => ({ kind: "place", start: f.start, end: f.end, data: { href: f.href, label: f.label } }));
    },
    resolve(candidate) {
        const { href, label } = candidate.data;
        return { destination: { kind: "place", href }, state: "ready", name: `Open ${label}` };
    },
    open(destination) {
        if (destination.kind !== "place") return Promise.resolve({ ok: false, reason: "not a place" });
        return openPlaceEntity(destination);
    },
};
