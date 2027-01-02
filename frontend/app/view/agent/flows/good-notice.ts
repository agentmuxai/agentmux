// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The pane's sign-in notice that tells of something that worked. Any other text there is shown as an error. */

import { createSignal } from "solid-js";

const [good, setGood] = createSignal<ReadonlyMap<string, string>>(new Map());

export const setGoodNotice = (blockId: string, notice: string): void => void setGood((prev) => new Map(prev).set(blockId, notice));

export const isGoodNotice = (blockId: string | undefined, notice: string): boolean => !!blockId && good().get(blockId) === notice;
