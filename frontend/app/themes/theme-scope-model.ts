// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pure half of the scoped theme token system (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.8, §10).
 *
 * A theme change swaps the palette custom properties on `<html>`. Those properties inherit, so the browser restyles
 * every descendant even where no rule reads one of them. The scoped system registers the theme-dependent tokens as
 * non-inherited (`@property { inherits: false }`) and puts each one's value on the elements whose rules read it, in a
 * small theme stylesheet built from the live CSS. This file turns the scanned rules into that stylesheet's plan:
 * which tokens change between themes, which selectors consume each, the local token scopes that need an inherited
 * shadow (`--lx-<token>`), and the resolved value of every changing token in every theme. It touches no DOM.
 */

export type TokenMap = Map<string, string>;

export interface ThemeCascade {
    /** Declarations on `:root` (and lists that include it). */
    base: TokenMap;
    /** Shape tokens on `:root[data-skin="omarchy"]`. */
    skin: TokenMap;
    /** Declarations on `[data-theme-polarity="light"]`. */
    light: TokenMap;
    /** One token map per `[data-theme="<id>"]` block. */
    palettes: Map<string, TokenMap>;
}

export interface RuleDecl {
    name: string;
    value: string;
}

export interface ScannedRule {
    selector: string;
    declarations: RuleDecl[];
}

export interface LocalShadowRule {
    selector: string;
    declarations: RuleDecl[];
}

export interface ThemeScopePlan {
    /** Theme-dependent tokens, in sorted order. */
    changing: string[];
    /** Token -> the selectors of every rule whose declarations read it. */
    consumers: Map<string, string[]>;
    /** Local token scopes (backdrop, inverse toasts, ...) that need inherited `--lx-<token>` shadows. */
    shadows: LocalShadowRule[];
    /** theme id -> token -> resolved CSS value (non-changing `var()` references left symbolic). */
    values: Map<string, Map<string, string>>;
    defaultTheme: string;
}

export type ThemeRuleKind = "root" | "skin" | "light" | "theme" | "skip";

export interface ThemeRuleClass {
    kind: ThemeRuleKind;
    themeId?: string;
    /** The declarations belong to the base `:root` layer (also true for a selector list containing `:root`). */
    rootBase?: boolean;
}

/** Splits a selector list at top-level commas. */
export function splitSelectorList(selector: string): string[] {
    const out: string[] = [];
    let depth = 0;
    let quote = "";
    let from = 0;
    for (let i = 0; i < selector.length; i++) {
        const c = selector[i];
        if (quote) {
            if (c === "\\") i++;
            else if (c === quote) quote = "";
        } else if (c === '"' || c === "'") quote = c;
        else if (c === "(" || c === "[") depth++;
        else if (c === ")" || c === "]") depth = Math.max(0, depth - 1);
        else if (c === "," && depth === 0) {
            out.push(selector.slice(from, i).trim());
            from = i + 1;
        }
    }
    out.push(selector.slice(from).trim());
    return out.filter(Boolean);
}

/** Classifies a rule selector as one of the theme token declaration scopes, or null for an ordinary rule. */
export function classifyThemeRule(selector: string): ThemeRuleClass | null {
    const trimmed = selector.trim();
    if (trimmed === ":where([data-theme])") return { kind: "skip" };
    if (trimmed === ":root:not([data-theme])") return { kind: "skip" };
    if (trimmed === ":root") return { kind: "root", rootBase: true };
    const parts = splitSelectorList(trimmed);
    if (parts.length > 1 && parts.some((p) => p === ":root")) return { kind: "root", rootBase: true };
    if (/^:root\[data-skin=["']?omarchy["']?\]$/.test(trimmed)) return { kind: "skin" };
    if (/^\[data-theme-polarity=["']?light["']?\]$/.test(trimmed)) return { kind: "light" };
    const theme = /^\[data-theme=["']?([^"'\]]+)["']?\]$/.exec(trimmed);
    if (theme) return { kind: "theme", themeId: theme[1] };
    return null;
}

/** Splits a CSS declaration block at top-level semicolons, respecting quotes and parentheses. */
export function parseDeclarations(cssText: string): RuleDecl[] {
    const out: RuleDecl[] = [];
    let depth = 0;
    let quote = "";
    let from = 0;
    const flush = (to: number) => {
        const piece = cssText.slice(from, to).trim();
        from = to + 1;
        if (!piece) return;
        let colon = -1;
        let q = "";
        let d = 0;
        for (let i = 0; i < piece.length; i++) {
            const c = piece[i];
            if (q) {
                if (c === "\\") i++;
                else if (c === q) q = "";
            } else if (c === '"' || c === "'") q = c;
            else if (c === "(" || c === "[") d++;
            else if (c === ")" || c === "]") d = Math.max(0, d - 1);
            else if (c === ":" && d === 0) {
                colon = i;
                break;
            }
        }
        if (colon <= 0) return;
        const name = piece.slice(0, colon).trim();
        const value = piece.slice(colon + 1).trim();
        if (name && value) out.push({ name, value });
    };
    for (let i = 0; i < cssText.length; i++) {
        const c = cssText[i];
        if (quote) {
            if (c === "\\") i++;
            else if (c === quote) quote = "";
        } else if (c === '"' || c === "'") quote = c;
        else if (c === "(" || c === "[") depth++;
        else if (c === ")" || c === "]") depth = Math.max(0, depth - 1);
        else if (c === ";" && depth === 0) flush(i);
    }
    flush(cssText.length);
    return out;
}

/** Builds the cascade layers from the scanned rules. */
export function buildCascade(rules: ScannedRule[]): ThemeCascade {
    const cascade: ThemeCascade = {
        base: new Map(),
        skin: new Map(),
        light: new Map(),
        palettes: new Map(),
    };
    for (const rule of rules) {
        const cls = classifyThemeRule(rule.selector);
        if (!cls) continue;
        let target: TokenMap | undefined;
        if (cls.kind === "root") target = cascade.base;
        else if (cls.kind === "skin") target = cascade.skin;
        else if (cls.kind === "light") target = cascade.light;
        else if (cls.kind === "theme" && cls.themeId) {
            let map = cascade.palettes.get(cls.themeId);
            if (!map) {
                map = new Map();
                cascade.palettes.set(cls.themeId, map);
            }
            target = map;
        }
        if (!target) continue;
        for (const decl of rule.declarations) {
            if (decl.name.startsWith("--")) target.set(decl.name, decl.value);
        }
    }
    return cascade;
}

/** The raw declarations in force for one theme (base, light polarity when light, palette, skin). */
export function themeRawMap(
    cascade: ThemeCascade,
    themeId: string,
    lightThemes: ReadonlySet<string> = new Set()
): TokenMap {
    const map: TokenMap = new Map(cascade.base);
    if (lightThemes.has(themeId)) for (const [k, v] of cascade.light) map.set(k, v);
    const palette = cascade.palettes.get(themeId);
    if (palette) for (const [k, v] of palette) map.set(k, v);
    for (const [k, v] of cascade.skin) map.set(k, v);
    return map;
}

/** Index of the `)` matching the `(` at `open`, or -1. */
export function matchingParen(text: string, open: number): number {
    let depth = 0;
    let quote = "";
    for (let i = open; i < text.length; i++) {
        const c = text[i];
        if (quote) {
            if (c === "\\") i++;
            else if (c === quote) quote = "";
        } else if (c === '"' || c === "'") quote = c;
        else if (c === "(") depth++;
        else if (c === ")") {
            depth--;
            if (depth === 0) return i;
        }
    }
    return -1;
}

/** The name and optional fallback inside a `var(...)` argument. */
export function splitVarArgs(inner: string): { name: string; fallback?: string } {
    let depth = 0;
    let quote = "";
    for (let i = 0; i < inner.length; i++) {
        const c = inner[i];
        if (quote) {
            if (c === "\\") i++;
            else if (c === quote) quote = "";
        } else if (c === '"' || c === "'") quote = c;
        else if (c === "(" || c === "[") depth++;
        else if (c === ")" || c === "]") depth = Math.max(0, depth - 1);
        else if (c === "," && depth === 0) {
            return { name: inner.slice(0, i).trim(), fallback: inner.slice(i + 1).trim() };
        }
    }
    return { name: inner.trim() };
}

/** Substitutes every `var()` it can through `lookup`; for detecting which tokens differ across themes. */
function resolveAllVars(value: string, lookup: (name: string) => string | undefined, depth = 0): string {
    if (depth > 16) return value;
    let out = "";
    let from = 0;
    for (;;) {
        const at = value.indexOf("var(", from);
        if (at < 0) {
            out += value.slice(from);
            break;
        }
        out += value.slice(from, at);
        const end = matchingParen(value, at + 3);
        if (end < 0) {
            out += value.slice(at);
            break;
        }
        const { name, fallback } = splitVarArgs(value.slice(at + 4, end));
        const raw = lookup(name);
        const resolved = raw !== undefined ? resolveAllVars(raw, lookup, depth + 1) : fallback !== undefined ? resolveAllVars(fallback, lookup, depth + 1) : undefined;
        out += resolved !== undefined ? resolved : value.slice(at, end + 1);
        from = end + 1;
    }
    return out;
}

/** Substitutes only theme-changing `var()` references, leaving static/runtime `var()`s symbolic. */
export function resolveThemedValue(
    value: string,
    raw: TokenMap,
    changing: ReadonlySet<string>,
    depth = 0
): string {
    if (depth > 16) return value;
    let out = "";
    let from = 0;
    for (;;) {
        const at = value.indexOf("var(", from);
        if (at < 0) {
            out += value.slice(from);
            break;
        }
        out += value.slice(from, at);
        const end = matchingParen(value, at + 3);
        if (end < 0) {
            out += value.slice(at);
            break;
        }
        const sliced = value.slice(at, end + 1);
        const { name, fallback } = splitVarArgs(value.slice(at + 4, end));
        if (!changing.has(name)) {
            out += sliced;
        } else {
            const next = raw.get(name);
            if (next !== undefined) out += resolveThemedValue(next, raw, changing, depth + 1);
            else if (fallback !== undefined) out += resolveThemedValue(fallback, raw, changing, depth + 1);
            else out += sliced;
        }
        from = end + 1;
    }
    return out;
}

/** The tokens whose resolved value differs between themes, sorted. */
export function findChangingTokens(
    cascade: ThemeCascade,
    themeIds: string[],
    lightThemes: ReadonlySet<string> = new Set()
): string[] {
    const names = new Set<string>();
    for (const map of [cascade.base, cascade.skin, cascade.light, ...cascade.palettes.values()]) {
        for (const name of map.keys()) names.add(name);
    }
    const combinations = themeIds.map((id) => themeRawMap(cascade, id, lightThemes));
    // A token a palette or the light-polarity block declares belongs to a rule that changes on <html>; keep it scoped
    // even when every bundled theme happens to give it the same value.
    const perTheme = new Set<string>();
    for (const name of cascade.light.keys()) perTheme.add(name);
    for (const map of cascade.palettes.values()) for (const name of map.keys()) perTheme.add(name);
    const changing: string[] = [];
    for (const name of names) {
        let first: string | undefined;
        let differs = false;
        for (const raw of combinations) {
            const own = raw.get(name);
            const resolved = own === undefined ? "\u0000" : resolveAllVars(own, (n) => raw.get(n));
            if (first === undefined) first = resolved;
            else if (resolved !== first) differs = true;
        }
        if (differs || perTheme.has(name)) changing.push(name);
    }
    return changing.sort();
}

function addConsumer(consumers: Map<string, Set<string>>, token: string, selector: string): void {
    let set = consumers.get(token);
    if (!set) {
        set = new Set();
        consumers.set(token, set);
    }
    set.add(selector);
}

/** Tokens read inside each `@keyframes` block (synthetic rules `@keyframes <name>`). */
function keyframeTokens(rules: ScannedRule[], changing: ReadonlySet<string>): Map<string, string[]> {
    const out = new Map<string, Set<string>>();
    for (const rule of rules) {
        if (!rule.selector.startsWith("@keyframes ")) continue;
        const name = rule.selector.slice("@keyframes ".length).trim();
        let set = out.get(name);
        if (!set) {
            set = new Set();
            out.set(name, set);
        }
        for (const decl of rule.declarations) {
            for (const m of decl.value.matchAll(/var\(\s*(--[a-z0-9-]+)/g)) {
                if (changing.has(m[1])) set.add(m[1]);
            }
        }
    }
    return new Map([...out].map(([name, set]) => [name, [...set]]));
}

function mentionsAnimation(value: string, name: string): boolean {
    const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    return new RegExp(`(^|[\\s,])${escaped}($|[\\s,;])`).test(value);
}

/** Collects each changing token's consumer selectors and the local token scopes needing shadows. */
export function collectConsumers(
    rules: ScannedRule[],
    changing: ReadonlySet<string>
): { consumers: Map<string, string[]>; shadows: LocalShadowRule[] } {
    const consumers = new Map<string, Set<string>>();
    const shadows: LocalShadowRule[] = [];
    const keyframes = keyframeTokens(rules, changing);
    for (const rule of rules) {
        if (rule.selector.startsWith("@keyframes ")) continue;
        if (classifyThemeRule(rule.selector)) continue;
        const local: RuleDecl[] = [];
        for (const decl of rule.declarations) {
            for (const m of decl.value.matchAll(/var\(\s*(--[a-z0-9-]+)/g)) {
                if (changing.has(m[1])) addConsumer(consumers, m[1], rule.selector);
            }
            if (/^(?:-webkit-)?animation(?:-name)?$/.test(decl.name)) {
                for (const [name, tokens] of keyframes) {
                    if (tokens.length && mentionsAnimation(decl.value, name)) {
                        for (const token of tokens) addConsumer(consumers, token, rule.selector);
                    }
                }
            }
            if (decl.name.startsWith("--") && changing.has(decl.name)) local.push(decl);
        }
        if (local.length) shadows.push({ selector: rule.selector, declarations: local });
    }
    return {
        consumers: new Map([...consumers].map(([token, set]) => [token, [...set]])),
        shadows,
    };
}

/** Builds the full plan from the scanned rules. */
export function buildThemeScopePlan(
    rules: ScannedRule[],
    options: { themeIds: string[]; lightThemes: ReadonlySet<string>; defaultTheme: string }
): ThemeScopePlan {
    const cascade = buildCascade(rules);
    const themeIds = [...new Set([...options.themeIds, options.defaultTheme, ...cascade.palettes.keys()])];
    const changing = findChangingTokens(cascade, themeIds, options.lightThemes);
    const changingSet = new Set(changing);
    const { consumers, shadows } = collectConsumers(rules, changingSet);
    const values = new Map<string, Map<string, string>>();
    for (const themeId of themeIds) {
        const raw = themeRawMap(cascade, themeId, options.lightThemes);
        const map = new Map<string, string>();
        for (const token of changing) {
            const own = raw.get(token);
            if (own !== undefined) map.set(token, resolveThemedValue(own, raw, changingSet));
        }
        values.set(themeId, map);
    }
    return { changing, consumers, shadows, values, defaultTheme: options.defaultTheme };
}

/** The CSS of one theme's scoped token stylesheet. */
export function buildThemeScopeCss(plan: ThemeScopePlan, themeId: string): string {
    const values = plan.values.get(themeId) ?? plan.values.get(plan.defaultTheme) ?? new Map<string, string>();
    const parts: string[] = [];
    for (const shadow of plan.shadows) {
        const decls = shadow.declarations.map((d) => `--lx-${d.name.slice(2)}:${d.value}`).join(";");
        parts.push(`${shadow.selector}{${decls}}`);
    }
    for (const token of plan.changing) {
        const selectors = plan.consumers.get(token);
        if (!selectors?.length) continue;
        const value = values.get(token) ?? "initial";
        parts.push(`${selectors.join(",")}{${token}:var(--lx-${token.slice(2)},${value})}`);
    }
    const inlineDecls = plan.changing.map((token) => `${token}:var(--lx-${token.slice(2)},${values.get(token) ?? "initial"})`).join(";");
    if (inlineDecls) parts.push(`[style*="var(--"],[fill*="var(--"],[stroke*="var(--"]{${inlineDecls}}`);
    return parts.join("\n");
}
