// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The My Agents list's computer chip, read from the live LAN list and srv's own host name; the rule is in my-agents-computer.ts.

import { lanInstancesAtom } from "@/app/store/global";
import { getHostName } from "@/app/store/misc-utils";
import { createMemo, type Accessor } from "solid-js";
import { computerChipName } from "./my-agents-computer";

/** The chip's name as a reactive accessor over the LAN list, for the list to hand to its rows. */
export function createComputerChipName(): Accessor<string | undefined> {
    return createMemo(() => computerChipName(lanInstancesAtom(), getHostName()));
}
