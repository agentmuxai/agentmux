// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getObjectValue } from "@/store/mos";
import type { ReadObject } from "./floater-chips";

/** The shared objects as this window holds them: a read tracked by whatever computation makes it. */
export const readObject = ((oref: string) => getObjectValue(oref) ?? undefined) as ReadObject;
