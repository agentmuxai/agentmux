// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Stands in for `shiki/engine/oniguruma` in the demo build (vite.config.ts). The demo page's content policy allows no
 * WebAssembly, so its code is coloured by Shiki's JavaScript engine; a rule that engine can't run is left uncoloured.
 */

import { createJavaScriptRegexEngine } from "shiki/engine/javascript";

export const createOnigurumaEngine = (_wasm?: unknown) => createJavaScriptRegexEngine({ forgiving: true });
