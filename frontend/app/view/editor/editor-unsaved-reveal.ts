// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** How a close shows the Editor it asks: its window tab, its pane and its tab of the pane (reveal-block.ts). */

import { revealBlock } from "@/app/util/reveal-block";

export const revealForQuestion = (blockId: string): Promise<unknown> => revealBlock(blockId, { localOnly: true, quiet: true });
