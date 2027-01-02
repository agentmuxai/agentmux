// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Setting the scene, never measuring: runs a script in the product's own page over its debugging port, so the welcome screen is
// answered and the terminals are laid out the same way on every system. No measured start has this port open.

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** The value of `expression` in the page at `url` (a promise is awaited); throws with the page's own error. */
export async function evaluate(url, expression, timeoutMs = 30000) {
    const ws = new WebSocket(url);
    try {
        await new Promise((resolve, reject) => ((ws.onopen = resolve), (ws.onerror = () => reject(new Error("the page's port did not answer")))));
        const answer = new Promise((resolve, reject) => {
            setTimeout(() => reject(new Error("the page did not answer in time")), timeoutMs).unref();
            ws.onmessage = (e) => {
                const m = JSON.parse(e.data);
                if (m.id === 1) resolve(m);
            };
        });
        ws.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true } }));
        const { result, error } = await answer;
        if (error) throw new Error(error.message);
        if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
        return result.result.value;
    } finally {
        ws.close();
    }
}

/** Waits until a page on `port` answers `probe` with something truthy and resolves with that page's address and the answer. */
export async function findPage(port, probe, timeoutMs = 60000) {
    const end = Date.now() + timeoutMs;
    let why = "no page";
    while (Date.now() < end) {
        try {
            const list = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
            for (const t of list.filter((x) => x.type === "page" && x.webSocketDebuggerUrl)) {
                try {
                    const value = await evaluate(t.webSocketDebuggerUrl, probe, 4000);
                    if (value) return { url: t.webSocketDebuggerUrl, value };
                } catch (e) {
                    why = e.message;
                }
            }
        } catch (e) {
            why = e.message;
        }
        await sleep(300);
    }
    throw new Error(`the page was not ready: ${why}`);
}
