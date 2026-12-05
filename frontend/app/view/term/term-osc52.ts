// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// OSC 52: a program in the terminal (tmux's copy mode, vim, a remote shell) asks the terminal to put text on the system
// clipboard: `ESC ] 52 ; <where> ; <base64 text> BEL`. xterm.js leaves it unhandled, so tmux's copy never reached the
// clipboard.
//
// The terminal writes the clipboard, and nothing more:
//   - a query (`?`, the program asking to READ the clipboard) is never answered: no program in a pane reads what the person
//     copied elsewhere;
//   - the sequence is obeyed only as it arrives live, never when the pane replays its saved output on reopening (the
//     caller's `loaded`), so a saved copy request does not overwrite the clipboard each time the pane is shown;
//   - and only from the pane the person is typing in, in a window that has the keyboard (the caller's `focused`, see
//     terminalHasKeyboard), so a pane running in the background, or in a window they have left, does not replace what they
//     copied;
//   - text larger than OSC52_MAX_BASE64 is dropped.
// No import, so it is tested without the app around it.

/** The most base64 text (about 768 KiB of text) one request may carry. */
export const OSC52_MAX_BASE64 = 1 << 20;

export type Osc52 =
    /** The text to put on the clipboard. */
    | { kind: "write"; text: string }
    /** Not a request to write: a query, nothing to copy, a malformed payload or one too large. `why` is for the log. */
    | { kind: "ignore"; why: string };

/** Read the payload of `OSC 52 ; <where> ; <data>` (what follows the `52;`): `<where>;<data>`. */
export function parseOsc52(data: string): Osc52 {
    const sep = data.indexOf(";");
    if (sep < 0) {
        return { kind: "ignore", why: "no data part" };
    }
    // The first part names which selection (c, p, s, 0-7); a clipboard is the only one here, so it is not read.
    const payload = data.slice(sep + 1).trim();
    if (payload === "?") {
        return { kind: "ignore", why: "a request to read the clipboard is never answered" };
    }
    if (payload === "") {
        return { kind: "ignore", why: "nothing to copy" };
    }
    if (payload.length > OSC52_MAX_BASE64) {
        return { kind: "ignore", why: `more than ${OSC52_MAX_BASE64} bytes of base64` };
    }
    if (!/^[A-Za-z0-9+/]*={0,2}$/.test(payload) || payload.length % 4 === 1) {
        return { kind: "ignore", why: "not base64" };
    }
    let bytes: Uint8Array;
    try {
        const binary = atob(payload);
        bytes = Uint8Array.from(binary, (c) => c.charCodeAt(0));
    } catch {
        return { kind: "ignore", why: "not base64" };
    }
    const text = new TextDecoder("utf-8").decode(bytes);
    return text === "" ? { kind: "ignore", why: "nothing to copy" } : { kind: "write", text };
}

/**
 * Whether this terminal has the keyboard: its input element is the page's active element AND the page itself has focus.
 * When the person switches to another window or application the active element stays where it was, so the element alone
 * would still let a background terminal replace what they copied elsewhere.
 */
export function terminalHasKeyboard(textarea: Element | null | undefined, doc: Pick<Document, "activeElement" | "hasFocus">): boolean {
    return textarea != null && doc.activeElement === textarea && doc.hasFocus();
}

/**
 * The parser's OSC 52 handler. Always true: the sequence is this terminal's, whatever it asked.
 * `loaded`: the pane's saved output has been replayed, so what arrives now is live. `focused`: this pane has the keyboard.
 */
export function handleOsc52Command(
    data: string,
    loaded: boolean,
    focused: boolean,
    write: (text: string) => Promise<void>,
    log: (message: string) => void = () => {}
): boolean {
    if (!loaded || !focused) {
        return true;
    }
    const request = parseOsc52(data);
    if (request.kind === "ignore") {
        log(`OSC 52 ignored: ${request.why}`);
        return true;
    }
    write(request.text).catch((e) => log(`OSC 52 clipboard write failed: ${e}`));
    return true;
}
