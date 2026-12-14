// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a product adapter is. One file in `adapters/` per product, with a default export that has these methods; the core
// knows no product by name. A new product is a new adapter file and an entry in `config/products.json`.

import { existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

/** The methods every adapter has, with what each does (the harness calls them in this order for a run). */
export const ADAPTER_METHODS = {
    describe: "id, name, kind, the platforms it runs on natively, whether it takes a mock model endpoint, whether it can be scripted, and `agentReadyMarker: false` when it has no agent-ready detector yet (T4 is then not expected of a window launch)",
    locate: "find an existing install the harness may use, or null",
    install: "install the given version into a harness-owned location, never over a person's own install",
    uninstall: "remove the install and its data",
    version: "the installed version, read from the product itself",
    settings: "the files, flags and environment that turn telemetry and auto-update off and point it at the mock endpoint",
    launch: "start the product with the run's private data folder; return its root process",
    ready: "resolve with the driver-clock time (a number) when a prompt sent through the supported channel is accepted, or null if it was not accepted within the timeout",
    processTree: "the roots and the rule for belonging: descendants, install path, known detached daemons",
    session: "start n agent sessions (or n instances) and drive the workload turns",
    stop: "quit cleanly, then confirm the tree and its daemons are gone",
};

/** Throws with every missing method when `adapter` is not complete. Returns it. */
export function assertAdapter(adapter, name = "adapter") {
    if (!adapter || typeof adapter !== "object") throw new Error(`${name}: not an object`);
    const missing = Object.keys(ADAPTER_METHODS).filter((m) => typeof adapter[m] !== "function");
    if (missing.length) throw new Error(`${name} lacks: ${missing.join(", ")}`);
    return adapter;
}

/** Loads `adapters/<name>.mjs`. A name that is not a plain adapter name is refused, so a config line cannot reach another file. */
export async function loadAdapter(name, dir = join(here, "..", "adapters")) {
    if (!/^[a-z0-9][a-z0-9-]*$/.test(name)) throw new Error(`adapter name ${JSON.stringify(name)} is not a plain name`);
    const file = join(dir, `${name}.mjs`);
    if (!existsSync(file)) throw new Error(`no adapter file ${name}.mjs in ${dir}`);
    const mod = await import(pathToFileURL(file).href);
    return assertAdapter(mod.default, name);
}
