// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { openDestination } from "./open";
import type { PersonVia } from "./open-types";

/** A person's open of `view` itself, at no place in it: its pane brought forward, or a new one (R15, the openers of a
 *  bare view in §2.2 of docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md). */
export async function openViewForPerson(view: string, via: PersonVia = "click"): Promise<void> {
    await openDestination({ view }, { source: { kind: "person", via } });
}
