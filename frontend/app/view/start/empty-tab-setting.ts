// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { atoms } from "@/app/store/global";

export const EMPTY_TAB_SETTING = "window:emptytabstart";

/** On unless switched off, so also while the settings have not loaded. */
export const emptyTabStartOn = (): boolean => (atoms.settingsAtom() as Record<string, unknown> | null)?.[EMPTY_TAB_SETTING] !== false;
