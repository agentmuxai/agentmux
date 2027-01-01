// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Minimal CDP client for the Move in test kit actor, over Node's built-in WebSocket (no npm dependency).
// It drives the real app window the way a person does: real mouse clicks and real input events on the
// rendered controls, never RPC from outside the window.

import fs from "node:fs";
import path from "node:path";
import { pickMainTarget } from "./app.mjs";

const KEY_CODES = {
    Enter: { code: "Enter", vk: 13, text: "\r" },
    Tab: { code: "Tab", vk: 9 },
    Escape: { code: "Escape", vk: 27 },
    Backspace: { code: "Backspace", vk: 8 },
    Delete: { code: "Delete", vk: 46 },
    ArrowUp: { code: "ArrowUp", vk: 38 },
    ArrowDown: { code: "ArrowDown", vk: 40 },
    ArrowLeft: { code: "ArrowLeft", vk: 37 },
    ArrowRight: { code: "ArrowRight", vk: 39 },
    Home: { code: "Home", vk: 36 },
    End: { code: "End", vk: 35 },
};

function sleep(ms) {
    return new Promise((resolve) => setTimeout(resolve, ms));
}

export async function listTargets(port, fetchImpl = fetch) {
    for (const route of ["/json/list", "/json"]) {
        try {
            const res = await fetchImpl(`http://127.0.0.1:${port}${route}`);
            if (!res.ok) continue;
            const body = await res.json();
            if (Array.isArray(body) && body.length > 0) return body;
        } catch {
            // retry the other route
        }
    }
    throw new Error(`CDP port ${port} answered no targets`);
}

export class CdpClient {
    constructor(ws) {
        this.ws = ws;
        this.seq = 0;
        this.pending = new Map();
        this.events = [];
        ws.addEventListener("message", (event) => {
            let msg;
            try {
                msg = JSON.parse(String(event.data));
            } catch {
                return;
            }
            if (msg.id && this.pending.has(msg.id)) {
                const { resolve, reject, timer } = this.pending.get(msg.id);
                clearTimeout(timer);
                this.pending.delete(msg.id);
                if (msg.error) reject(new Error(JSON.stringify(msg.error)));
                else resolve(msg.result);
            } else if (msg.method) {
                this.events.push({ method: msg.method, params: msg.params });
                if (this.events.length > 200) this.events.shift();
            }
        });
    }

    static async connect({ port, timeoutMs = 15000 } = {}) {
        const targets = await listTargets(port);
        const target = pickMainTarget(targets);
        if (!target) throw new Error(`no page target with a debugger websocket on CDP port ${port}`);
        const ws = new WebSocket(target.webSocketDebuggerUrl);
        await new Promise((resolve, reject) => {
            const timer = setTimeout(() => reject(new Error(`CDP websocket on port ${port} did not open in ${timeoutMs} ms`)), timeoutMs);
            ws.addEventListener("open", () => {
                clearTimeout(timer);
                resolve();
            });
            ws.addEventListener("error", (ev) => {
                clearTimeout(timer);
                reject(new Error(`CDP websocket on port ${port} failed: ${String(ev?.message ?? ev)}`));
            });
        });
        const client = new CdpClient(ws);
        client.target = target;
        await client.send("Runtime.enable");
        await client.send("Page.enable");
        return client;
    }

    send(method, params = {}, timeoutMs = 30000) {
        return new Promise((resolve, reject) => {
            const id = ++this.seq;
            const timer = setTimeout(() => {
                this.pending.delete(id);
                reject(new Error(`CDP ${method} timed out after ${timeoutMs} ms`));
            }, timeoutMs);
            this.pending.set(id, { resolve, reject, timer });
            this.ws.send(JSON.stringify({ id, method, params }));
        });
    }

    async evaluate(expression, { awaitPromise = true } = {}) {
        const result = await this.send("Runtime.evaluate", {
            expression,
            awaitPromise,
            returnByValue: true,
            userGesture: true,
        });
        if (result.exceptionDetails) {
            const text = result.exceptionDetails.exception?.description ?? result.exceptionDetails.text ?? "evaluation failed";
            throw new Error(`page evaluation failed: ${text}`);
        }
        return result.result?.value;
    }

    /**
     * Call a fixed page function with arguments passed over CDP as values (never interpolated into code).
     * CodeQL code-injection safety and avoids quoting mistakes for selectors containing quotes or backslashes.
     */
    async call(fnDeclaration, args = [], { awaitPromise = true } = {}) {
        const self = await this.send("Runtime.evaluate", { expression: "globalThis", returnByValue: false });
        const objectId = self.result?.objectId;
        if (!objectId) throw new Error("page evaluation failed: no global object context");
        const result = await this.send("Runtime.callFunctionOn", {
            objectId,
            functionDeclaration: String(fnDeclaration),
            arguments: args.map((value) => ({ value })),
            awaitPromise,
            returnByValue: true,
            userGesture: true,
        });
        if (result.exceptionDetails) {
            const text = result.exceptionDetails.exception?.description ?? result.exceptionDetails.text ?? "evaluation failed";
            throw new Error(`page evaluation failed: ${text}`);
        }
        return result.result?.value;
    }

    async waitForCall(fnDeclaration, args = [], { timeoutMs = 20000, pollMs = 120, label = "condition" } = {}) {
        const deadline = Date.now() + timeoutMs;
        while (Date.now() < deadline) {
            if (await this.call(fnDeclaration, args)) return true;
            await sleep(pollMs);
        }
        throw new Error(`timed out after ${timeoutMs} ms waiting for ${label}`);
    }

    async exists(selector) {
        return Boolean(await this.call("(selector) => Boolean(document.querySelector(selector))", [selector]));
    }

    async waitForSelector(selector, { timeoutMs = 20000, pollMs = 120, visible = false } = {}) {
        const fn = visible
            ? "(selector) => { const el = document.querySelector(selector); if (!el) return false; const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; }"
            : "(selector) => Boolean(document.querySelector(selector))";
        await this.waitForCall(fn, [selector], { timeoutMs, pollMs, label: selector });
        return true;
    }

    async waitForGone(selector, { timeoutMs = 20000, pollMs = 120 } = {}) {
        const deadline = Date.now() + timeoutMs;
        while (Date.now() < deadline) {
            if (!(await this.exists(selector))) return true;
            await sleep(pollMs);
        }
        throw new Error(`timed out after ${timeoutMs} ms waiting for ${selector} to leave`);
    }

    async waitUntil(expression, { timeoutMs = 20000, pollMs = 150 } = {}) {
        const deadline = Date.now() + timeoutMs;
        while (Date.now() < deadline) {
            const value = await this.evaluate(expression);
            if (value) return value;
            await sleep(pollMs);
        }
        throw new Error(`timed out after ${timeoutMs} ms waiting for: ${expression.slice(0, 160)}`);
    }

    async readText(selector) {
        return this.call(
            "(selector) => { const el = document.querySelector(selector); return el ? (el.innerText ?? el.textContent ?? '').trim() : null; }",
            [selector]
        );
    }

    /** Real mouse click at the element's rendered center. */
    async click(selector) {
        const rect = await this.call(
            `(selector) => {
                const el = document.querySelector(selector);
                if (!el) return null;
                el.scrollIntoView({ block: "center", inline: "center" });
                const r = el.getBoundingClientRect();
                if (r.width === 0 && r.height === 0) return { empty: true };
                return { x: r.left + r.width / 2, y: r.top + r.height / 2, width: r.width, height: r.height };
            }`,
            [selector]
        );
        if (!rect) throw new Error(`click target not found: ${selector}`);
        if (rect.empty) throw new Error(`click target is not rendered: ${selector}`);
        const x = Math.round(rect.x);
        const y = Math.round(rect.y);
        await this.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y, button: "none" });
        await this.send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 });
        await this.send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 });
        await sleep(40);
        return rect;
    }

    async pressKey(key) {
        const info = KEY_CODES[key];
        if (!info) throw new Error(`unsupported key: ${key}`);
        const base = { key, code: info.code, windowsVirtualKeyCode: info.vk, nativeVirtualKeyCode: info.vk };
        await this.send("Input.dispatchKeyEvent", { type: "keyDown", ...base, ...(info.text ? { text: info.text } : {}) });
        await this.send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
    }

    async keyCombo(chord) {
        const parts = chord.split("+").map((p) => p.trim());
        const key = parts.pop();
        let modifiers = 0;
        for (const mod of parts) {
            if (mod === "alt") modifiers |= 1;
            else if (mod === "ctrl" || mod === "control") modifiers |= 2;
            else if (mod === "meta" || mod === "cmd") modifiers |= 4;
            else if (mod === "shift") modifiers |= 8;
        }
        const isLetter = /^[a-zA-Z]$/.test(key);
        const code = isLetter ? `Key${key.toUpperCase()}` : KEY_CODES[key]?.code ?? key;
        const vk = isLetter ? key.toUpperCase().charCodeAt(0) : KEY_CODES[key]?.vk ?? 0;
        const base = { key: isLetter ? key.toLowerCase() : key, code, modifiers, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk };
        await this.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...base });
        await this.send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
    }

    async insertText(text) {
        await this.send("Input.insertText", { text });
    }

    /**
     * Type into a rendered field with real input events. Clears first by selecting all (input/textarea) or
     * Ctrl+A (contenteditable), inserts the text, optionally presses Enter.
     */
    async type(selector, text, { clear = true, enter = false, platform = process.platform } = {}) {
        const focused = await this.call(
            `(selector) => {
                const el = document.querySelector(selector);
                if (!el) return "missing";
                el.scrollIntoView({ block: "center", inline: "center" });
                el.focus();
                if (typeof el.select === "function" && ("value" in el)) el.select();
                else if (el.isContentEditable) {
                    const range = document.createRange();
                    range.selectNodeContents(el);
                    const sel = window.getSelection();
                    sel.removeAllRanges();
                    sel.addRange(range);
                }
                return "focused";
            }`,
            [selector]
        );
        if (focused === "missing") throw new Error(`type target not found: ${selector}`);
        if (clear && focused === "focused") {
            const selection = await this.call(
                `(selector) => {
                    const el = document.querySelector(selector);
                    if (!el) return { isText: false, selected: false };
                    const isText = typeof el.value === "string";
                    const selected = isText ? el.selectionStart === 0 && el.selectionEnd === el.value.length : true;
                    return { isText, selected };
                }`,
                [selector]
            );
            if (!selection.isText || !selection.selected) {
                const isMac = platform === "darwin" || platform === "macos";
                await this.keyCombo(isMac ? "meta+a" : "ctrl+a");
            }
        }
        await this.insertText(text);
        await sleep(60);
        if (enter) await this.pressKey("Enter");
    }

    async screenshot(filePath) {
        const result = await this.send("Page.captureScreenshot", { format: "png" });
        fs.mkdirSync(path.dirname(filePath), { recursive: true });
        fs.writeFileSync(filePath, Buffer.from(result.data, "base64"));
        return filePath;
    }

    close() {
        try {
            this.ws.close();
        } catch {
            // already closed
        }
    }
}

export async function connectCdp({ port }) {
    return CdpClient.connect({ port });
}
