// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What to tell the person about a site an agent proposes for a login (task #49355): one check for the card in the agent's pane and
// the row in the Vault strip, so they never disagree. It names, in words, what is wrong with the address: not https, a user name
// before the host, another alphabet (IDN), mixed alphabets, look-alike letters, a trailing dot, a look-alike of the login's own
// site or label, an address on this computer or network. A warning decides nothing. Text only, no component.

export type OriginWarning =
    | "unreadable"
    | "insecure"
    | "userinfo"
    | "idn"
    | "mixedScript"
    | "lookalikeLetters"
    | "trailingDot"
    | "lookalikeSite"
    | "lookalikeLabel"
    | "local";

/** What the person is told: a warning, and the words its sentence is filled in with. */
export interface OriginCheck {
    warnings: OriginWarning[];
    /** The host as the browser reads it, in plain (ASCII) letters; empty when the address has none. */
    ascii: string;
    /** The host in the letters it is written with: the same as `ascii` unless it is an IDN. */
    unicode: string;
    /** The login's own site (its host), when the proposal looks like it. */
    site: string;
    /** The word of the login's label the proposal looks like, when it does. */
    name: string;
    /** The letters that look like Latin ones, when there are some. */
    letters: string;
}

/** What the login already is: its own site (the proposal's `current`) and its label. */
export interface OriginContext {
    current?: string;
    label?: string;
}

// Letters of other alphabets that pass for a Latin one, by code point (a literal one in this file would be as hard to tell from
// the Latin letter as it is in an address): Cyrillic a, c, e, o, p, x, y, Greek o, v,
// and Latin letters that are not the ASCII ones. Not every look-alike: the ones a browser's own address bar warns of.
const LOOK_LIKE_LATIN: ReadonlyMap<string, string> = new Map(
    (
        [
            [0x0131, "i"],
            [0x01c0, "l"],
            [0x0251, "a"],
            [0x0261, "g"],
            [0x03b1, "a"],
            [0x03b9, "i"],
            [0x03ba, "k"],
            [0x03bd, "v"],
            [0x03bf, "o"],
            [0x03c1, "p"],
            [0x03c5, "u"],
            [0x03c7, "x"],
            [0x03f2, "c"],
            [0x03f3, "j"],
            [0x0430, "a"],
            [0x0435, "e"],
            [0x043e, "o"],
            [0x0440, "p"],
            [0x0441, "c"],
            [0x0443, "y"],
            [0x0445, "x"],
            [0x0455, "s"],
            [0x0456, "i"],
            [0x0458, "j"],
            [0x0475, "v"],
            [0x04bb, "h"],
            [0x04cf, "l"],
            [0x0501, "d"],
            [0x050d, "g"],
            [0x051b, "q"],
            [0x051d, "w"],
            [0x217c, "l"],
        ] as [number, string][]
    ).map(([code, latin]) => [String.fromCodePoint(code), latin])
);

const SCRIPTS: [string, RegExp][] = [
    ["Latin", /\p{Script=Latin}/u],
    ["Cyrillic", /\p{Script=Cyrillic}/u],
    ["Greek", /\p{Script=Greek}/u],
    ["Armenian", /\p{Script=Armenian}/u],
    ["Hebrew", /\p{Script=Hebrew}/u],
    ["Arabic", /\p{Script=Arabic}/u],
    ["Thai", /\p{Script=Thai}/u],
    ["Devanagari", /\p{Script=Devanagari}/u],
    // Japanese and Korean are written with their own letters beside Han: one alphabet here, as they are in a real name.
    ["CJK", /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]/u],
];

const digitOf = (c: number): number =>
    c >= 48 && c <= 57 ? c - 22 : c >= 97 && c <= 122 ? c - 97 : c >= 65 && c <= 90 ? c - 65 : -1;

function adapt(delta: number, points: number, first: boolean): number {
    let d = first ? Math.floor(delta / 700) : delta >> 1;
    d += Math.floor(d / points);
    let k = 0;
    while (d > 455) {
        d = Math.floor(d / 35);
        k += 36;
    }
    return k + Math.floor((36 * d) / (d + 38));
}

/** The letters a punycode label (RFC 3492, the part after `xn--`) stands for, or null when it is not valid punycode. */
export function decodePunycode(input: string): string | null {
    const basic = Math.max(input.lastIndexOf("-"), 0);
    const out: number[] = [];
    for (let j = 0; j < basic; j++) {
        if (input.charCodeAt(j) >= 0x80) return null;
        out.push(input.charCodeAt(j));
    }
    let n = 128;
    let i = 0;
    let bias = 72;
    let at = basic > 0 ? basic + 1 : 0;
    while (at < input.length) {
        const was = i;
        let w = 1;
        for (let k = 36; ; k += 36) {
            const digit = at < input.length ? digitOf(input.charCodeAt(at++)) : -1;
            if (digit < 0) return null;
            i += digit * w;
            const t = k <= bias ? 1 : k >= bias + 26 ? 26 : k - bias;
            if (digit < t) break;
            w *= 36 - t;
        }
        bias = adapt(i - was, out.length + 1, was === 0);
        n += Math.floor(i / (out.length + 1));
        i %= out.length + 1;
        if (n > 0x10ffff) return null;
        out.splice(i++, 0, n);
    }
    return String.fromCodePoint(...out);
}

/** A host's name in the letters it is written with: each `xn--` label decoded, the others as they are. */
export function unicodeHost(ascii: string): string {
    return ascii
        .split(".")
        .map((label) => (label.startsWith("xn--") ? (decodePunycode(label.slice(4)) ?? label) : label))
        .join(".");
}

/** The alphabets the letters of one label come from. */
function scriptsOf(label: string): Set<string> {
    const found = new Set<string>();
    for (const ch of label) {
        const hit = SCRIPTS.find(([, re]) => re.test(ch));
        if (hit) found.add(hit[0]);
    }
    return found;
}

/** What a name looks like with every look-alike letter and every confusable ASCII pair read as the letter it passes for. */
export function skeleton(name: string): string {
    return Array.from(name.toLowerCase(), (ch) => LOOK_LIKE_LATIN.get(ch) ?? ch)
        .join("")
        .replace(/rn/g, "m")
        .replace(/vv/g, "w")
        .replace(/[-_]/g, "")
        .replace(/0/g, "o")
        .replace(/[1i]/g, "l");
}

function distance(a: string, b: string): number {
    const row = Array.from({ length: b.length + 1 }, (_, j) => j);
    for (let i = 1; i <= a.length; i++) {
        let diagonal = row[0];
        row[0] = i;
        for (let j = 1; j <= b.length; j++) {
            const above = row[j];
            row[j] = Math.min(row[j] + 1, row[j - 1] + 1, diagonal + (a[i - 1] === b[j - 1] ? 0 : 1));
            diagonal = above;
        }
    }
    return row[b.length];
}

const SECOND_LEVEL = new Set(["co", "com", "org", "net", "gov", "edu", "ac"]);

/** The part of a host a person registers: its last two labels, or three under a country's `co.uk` and the like. */
function registrable(host: string): string[] {
    const labels = host.replace(/\.$/, "").split(".");
    const keep =
        labels.length >= 3 && labels[labels.length - 1].length === 2 && SECOND_LEVEL.has(labels[labels.length - 2])
            ? 3
            : 2;
    return labels.slice(-keep);
}

const hostOf = (site: string | undefined): string => {
    try {
        return site ? new URL(site).hostname.replace(/^www\./, "") : "";
    } catch {
        return "";
    }
};

/** Whether `host` is another name that passes for `known`: the same once look-alikes are read as what they imitate, or one letter away in the name a person registers. */
function looksLike(host: string, known: string): boolean {
    if (!known || host === known) return false;
    const mine = unicodeHost(host);
    const theirs = unicodeHost(known);
    if (skeleton(mine) === skeleton(theirs)) return true;
    const a = registrable(mine);
    const b = registrable(theirs);
    if (a.join(".") === b.join(".")) return false;
    const x = skeleton(a.join("."));
    return x.length >= 6 && distance(x, skeleton(b.join("."))) <= 1;
}

/** The word of a label the host's own name looks like without being: `GitHub (work)` and `gitnub.example` give `github`. */
function nameItLooksLike(host: string, label: string): string {
    const own = skeleton(unicodeHost(registrable(host)[0] ?? ""));
    const real = unicodeHost(registrable(host)[0] ?? "");
    for (const word of label.toLowerCase().split(/[^\p{L}\p{N}]+/u)) {
        if (word.length < 5 || word === real) continue;
        if (skeleton(word) === own || distance(skeleton(word), own) <= 1) return word;
    }
    return "";
}

const QUAD = String.raw`(\.\d{1,3}){3}`;
const PRIVATE_V4 = new RegExp(String.raw`^(127${QUAD}|10${QUAD}|192\.168(\.\d{1,3}){2}|169\.254(\.\d{1,3}){2}|0\.0\.0\.0|172\.(1[6-9]|2\d|3[01])(\.\d{1,3}){2})$`);
const LOCAL_V6 = /^\[(::1?|f[cd][0-9a-f:]*|fe80[0-9a-f:]*)\]$/;

/** An address on this computer or network: where an agent's own preview runs, and nothing a login should be offered on elsewhere. */
function isLocal(host: string): boolean {
    const h = host.replace(/\.$/, "");
    return (
        h === "localhost" ||
        h.endsWith(".localhost") ||
        h.endsWith(".local") ||
        h.endsWith(".internal") ||
        PRIVATE_V4.test(h) ||
        LOCAL_V6.test(h) ||
        (!h.startsWith("[") && !h.includes("."))
    );
}

/** A letter by its code point and alphabet, since a look-alike is no different to the eye: `U+0430 (Cyrillic)`. */
function describeLetter(ch: string): string {
    const code = (ch.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0");
    const script = SCRIPTS.find(([, re]) => re.test(ch))?.[0];
    return `U+${code} (${!script || script === "Latin" ? "not a plain Latin letter" : script})`;
}

/** The Latin-looking letters of `host` that are not the plain ones, each by code point: the Cyrillic a in a host written like apple.com. */
function lookAlikeLetters(unicode: string): string {
    return Array.from(new Set(Array.from(unicode).filter((ch) => LOOK_LIKE_LATIN.has(ch))))
        .map(describeLetter)
        .join(", ");
}

function hostWarnings(ascii: string, unicode: string): OriginWarning[] {
    const out: OriginWarning[] = [];
    if (unicode !== ascii || ascii.split(".").some((l) => l.startsWith("xn--"))) out.push("idn");
    if (unicode.split(".").some((label) => scriptsOf(label).size > 1)) out.push("mixedScript");
    if (lookAlikeLetters(unicode)) out.push("lookalikeLetters");
    if (ascii.endsWith(".")) out.push("trailingDot");
    if (isLocal(ascii)) out.push("local");
    return out;
}

const NOTHING: OriginCheck = { warnings: [], ascii: "", unicode: "", site: "", name: "", letters: "" };

/** What to tell the person about the site `value` that an agent proposes. An empty value (the site removed) has nothing to check. */
export function checkOrigin(value: string, context: OriginContext = {}): OriginCheck {
    const text = value.trim();
    if (!text) return NOTHING;
    let url: URL;
    try {
        url = new URL(text);
    } catch {
        return { ...NOTHING, warnings: ["unreadable"] };
    }
    const ascii = url.hostname;
    const unicode = unicodeHost(ascii);
    const warnings: OriginWarning[] = [];
    if (url.protocol !== "https:") warnings.push("insecure");
    if (url.username || url.password) warnings.push("userinfo");
    if (!ascii) return { ...NOTHING, warnings: ["unreadable"] };
    warnings.push(...hostWarnings(ascii, unicode));
    const known = hostOf(context.current);
    const site = looksLike(ascii.replace(/^www\./, ""), known) ? known : "";
    if (site) warnings.push("lookalikeSite");
    const name = nameItLooksLike(ascii, context.label ?? "");
    if (name) warnings.push("lookalikeLabel");
    return { warnings, ascii, unicode, site, name, letters: lookAlikeLetters(unicode) };
}
