// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Which kind of pairing the network panel has open. There are two and they are different things: a computer running AgentMux (a six-digit
// code on both, then whose it is) and a mobile device with the AgentMux app (a QR code it scans, to watch this computer read-only).

import { createSignal } from "solid-js";

export type PairKind = "computer" | "mobile";

const [pairKind, setPairKind] = createSignal<PairKind | null>(null);

export { pairKind, setPairKind };
