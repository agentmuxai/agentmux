// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// One key syntax for every binding, its matcher and its label
// (docs/reports/REPORT_KEYBINDINGS_AUDIT_AND_CONSOLIDATION_2026_10_04.md §6.2, §11.4).

/** "linux" is "other" (Windows and Linux share a row's keys) except where a
 *  row gives Linux its own keys, because the desktop takes the shared ones. */
export type KeyPlatform = "mac" | "linux" | "other";

export interface KeySpec {
    ctrl: boolean;
    shift: boolean;
    alt: boolean;
    meta: boolean;
    /** A lower-case letter a–z, matched by `key` then `code`. */
    letter?: string;
    /** A physical key, matched by `event.code`. */
    code?: string;
    /** `code` was written as its punctuation character, so the character typed names the key first. */
    byChar?: boolean;
    /** A named key (`Enter`, `ArrowUp`, `F6`…), matched by `event.key`. */
    named?: string;
}

export interface KeyEventLike {
    key: string;
    code: string;
    ctrlKey: boolean;
    shiftKey: boolean;
    altKey: boolean;
    metaKey: boolean;
    getModifierState?: (key: string) => boolean;
}

const PUNCT_CODE: Record<string, string> = {
    "[": "BracketLeft",
    "]": "BracketRight",
    "=": "Equal",
    "-": "Minus",
    ",": "Comma",
    ".": "Period",
    "/": "Slash",
    "\\": "Backslash",
    ";": "Semicolon",
    "'": "Quote",
    "`": "Backquote",
};

/** The punctuation whose US place other layouts give to another shortcut, and the key each character names. */
const TYPED_CODE: Record<string, string> = { "-": "Minus", _: "Minus", "=": "Equal", "+": "Equal", "/": "Slash", ",": "Comma" };

/**
 * The key a press stands for: what it types when that is one of `TYPED_CODE`'s characters, wherever the layout put
 * it; else its physical place. A digit or number-pad key is always its place.
 */
export function codeOfPress(e: KeyEventLike): string {
    if (/^(Digit|Numpad)/.test(e.code)) return e.code;
    return TYPED_CODE[e.key] ?? e.code;
}

const CODE_LABEL: Record<string, string> = {
    ...Object.fromEntries(Object.entries(PUNCT_CODE).map(([ch, code]) => [code, ch])),
    NumpadAdd: "Num+",
    NumpadSubtract: "Num-",
};

const NAMED_LABEL: Record<string, string> = {
    ArrowUp: "↑",
    ArrowDown: "↓",
    ArrowLeft: "←",
    ArrowRight: "→",
    Escape: "Esc",
    PageUp: "PgUp",
    PageDown: "PgDn",
    " ": "Space",
};

/**
 * Parses `"ctrl+shift+t"`, `"meta+["`, `"mod+f"`, `"shift+F6"`, `"ctrl+code:Digit1"`.
 * `mod` is ⌘ on macOS and Ctrl elsewhere. Letters match the typed character,
 * falling back to the physical key; digits match `event.code`, so they work on
 * AZERTY and German layouts; punctuation goes by `codeOfPress`, so the key that
 * types it works where a layout moved it. `code:X` names a physical key.
 */
export function parseKey(spec: string, platform: KeyPlatform): KeySpec {
    const parts = spec.split("+");
    // "ctrl++" can't be written; the key itself is never "+" (use "shift+=").
    const keyTok = parts.pop() ?? "";
    const out: KeySpec = { ctrl: false, shift: false, alt: false, meta: false };
    for (const raw of parts) {
        const m = raw.toLowerCase();
        if (m === "mod") {
            if (platform === "mac") out.meta = true;
            else out.ctrl = true;
        } else if (m === "cmd" || m === "command") {
            out.meta = true;
        } else if (m === "ctrl" || m === "shift" || m === "alt" || m === "meta") {
            out[m] = true;
        } else {
            throw new Error(`keybinding "${spec}": unknown modifier "${raw}"`);
        }
    }
    if (keyTok.startsWith("code:")) {
        out.code = keyTok.slice(5);
    } else if (/^[a-zA-Z]$/.test(keyTok)) {
        out.letter = keyTok.toLowerCase();
    } else if (/^[0-9]$/.test(keyTok)) {
        out.code = `Digit${keyTok}`;
    } else if (PUNCT_CODE[keyTok]) {
        out.code = PUNCT_CODE[keyTok];
        out.byChar = true;
    } else if (keyTok.length > 1) {
        out.named = keyTok;
    } else {
        throw new Error(`keybinding "${spec}": unsupported key "${keyTok}"`);
    }
    return out;
}

export function matchKey(e: KeyEventLike, k: KeySpec): boolean {
    if (e.ctrlKey !== k.ctrl || e.shiftKey !== k.shift || e.altKey !== k.alt || e.metaKey !== k.meta) {
        return false;
    }
    if (k.named) return e.key === k.named;
    if (k.code) return (k.byChar ? codeOfPress(e) : e.code) === k.code;
    if (k.letter) {
        const typed = e.key.length === 1 ? e.key.toLowerCase() : "";
        if (typed === k.letter) return true;
        // AltGr is Ctrl+Alt on Windows. When it types a character on this
        // layout, the user meant the character, not a Ctrl+Alt shortcut.
        if (k.ctrl && k.alt && e.getModifierState?.("AltGraph") && typed !== "" && !/^[a-z]$/.test(typed)) {
            return false;
        }
        // The typed character isn't a Latin letter (another script, or a
        // modifier changed it): fall back to the physical key.
        // Nor punctuation a layout put on that letter's key: the press is that punctuation's (`codeOfPress`).
        return !/^[a-z]$/.test(typed) && codeOfPress(e) === `Key${k.letter.toUpperCase()}`;
    }
    return false;
}

export function sameKey(a: KeySpec, b: KeySpec): boolean {
    return (
        a.ctrl === b.ctrl &&
        a.shift === b.shift &&
        a.alt === b.alt &&
        a.meta === b.meta &&
        a.letter === b.letter &&
        a.code === b.code &&
        a.named === b.named
    );
}

/** A key (or chord) as one comparable string, whatever the spelling: "Ctrl+T", "mod+t" and "ctrl+t" agree on
 *  Windows. Compare keys by this, never by text. */
export function keyId(spec: string, platform: KeyPlatform): string {
    return spec
        .trim()
        .split(/\s+/)
        .map((step) => {
            const k = parseKey(step, platform);
            return [k.ctrl && "c", k.alt && "a", k.shift && "s", k.meta && "m", "|", k.letter, k.code, k.named].filter(Boolean).join("");
        })
        .join(" ");
}

function keyLabel(k: KeySpec): string {
    if (k.letter) return k.letter.toUpperCase();
    if (k.code) return CODE_LABEL[k.code] ?? k.code.replace(/^(Digit|Numpad)/, (m) => (m === "Numpad" ? "Num" : ""));
    return NAMED_LABEL[k.named ?? ""] ?? k.named ?? "";
}

/** The token `parseKey` reads back as physical key `code`: a digit or a punctuation character, else null. */
export function tokenForCode(code: string): string | null {
    const digit = code.match(/^Digit([0-9])$/);
    if (digit) return digit[1];
    return Object.keys(PUNCT_CODE).find((ch) => PUNCT_CODE[ch] === code) ?? null;
}

/** "Ctrl+Shift+T" elsewhere, "⇧⌘T" on macOS (Apple's modifier order); the Meta key is "Super" on Linux, "Win" on Windows. */
export function formatKey(spec: string, platform: KeyPlatform): string {
    return spec
        .split(" ")
        .map((step) => {
            const k = parseKey(step, platform);
            if (platform === "mac") {
                return `${k.ctrl ? "⌃" : ""}${k.alt ? "⌥" : ""}${k.shift ? "⇧" : ""}${k.meta ? "⌘" : ""}${keyLabel(k)}`;
            }
            const mods = [k.ctrl && "Ctrl", k.alt && "Alt", k.shift && "Shift", k.meta && (platform === "linux" ? "Super" : "Win")].filter(Boolean);
            return [...mods, keyLabel(k)].join("+");
        })
        .join(" then ");
}
