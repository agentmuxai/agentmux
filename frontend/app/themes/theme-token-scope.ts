// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The browser half of the scoped theme token system (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.8, §10).
 *
 * The theme palette custom properties are registered non-inherited, so changing them on `<html>` no longer restyles
 * every descendant with the whole inherited token map. Instead the rules that read them live in one generated
 * stylesheet (`#am-theme-token-scope`) prepended to `<head>`, rebuilt per theme from the rules in the document's own
 * stylesheets: each consuming selector gets the tokens its declarations read, local token scopes (backdrop panes,
 * inverse toasts) get inherited `--lx-*` shadows, and inline `var()` styles / SVG presentation attributes get a
 * matching attribute rule. No layout read, no RPC: applying a theme is a stylesheet text write in the click's task.
 */

import { DEFAULT_THEME_ID, isKnownTheme } from "@/app/menu/base-menus";
import { OMARCHY_THEMES } from "@/app/themes/omarchy/omarchy-themes";
import {
    buildThemeScopePlan,
    buildThemeScopeCss,
    parseDeclarations,
    splitSelectorList,
    type ScannedRule,
    type ThemeScopePlan,
} from "./theme-scope-model";

export const THEME_SCOPE_STYLE_ID = "am-theme-token-scope";

interface ScopeState {
    plan: ThemeScopePlan;
    styleEl: HTMLStyleElement | null;
    css: Map<string, string>;
    currentTheme: string | null;
    appliedCss: string | null;
    registered: Set<string>;
}

let state: ScopeState | null = null;
let styleObserver: MutationObserver | null = null;
let rescanQueued = false;

function flattenNested(parent: string, child: string): string {
    const out: string[] = [];
    for (const item of splitSelectorList(child)) {
        out.push(item.includes("&") ? item.replaceAll("&", parent) : `${parent} ${item}`);
    }
    return out.join(",");
}

function scanKeyframes(rule: CSSRule & { name?: string; cssRules?: CSSRuleList }, rules: ScannedRule[]): void {
    if (!rule.cssRules || typeof rule.name !== "string") return;
    const declarations: ScannedRule["declarations"] = [];
    for (let i = 0; i < rule.cssRules.length; i++) {
        const frame = rule.cssRules[i] as CSSRule & { style?: CSSStyleDeclaration };
        const text = frame?.style?.cssText;
        if (text?.includes("--")) declarations.push(...parseDeclarations(text));
    }
    if (declarations.length) rules.push({ selector: `@keyframes ${rule.name}`, declarations });
}

function scanRuleList(list: CSSRuleList, rules: ScannedRule[], parent?: string): void {
    for (let i = 0; i < list.length; i++) {
        const rule = list[i] as CSSRule & { selectorText?: string; name?: string; style?: CSSStyleDeclaration; cssRules?: CSSRuleList; type?: number };
        if (!rule) continue;
        if (typeof rule.selectorText === "string" && rule.style) {
            const selector = parent ? flattenNested(parent, rule.selectorText) : rule.selectorText;
            const text = rule.style.cssText;
            // Only rules that read or declare a custom property, or start an animation (whose keyframes may read one),
            // take part in the plan.
            if (text && (text.includes("--") || text.includes("animation"))) {
                const declarations = parseDeclarations(text);
                if (declarations.length) rules.push({ selector, declarations });
            }
            if (rule.cssRules?.length) scanRuleList(rule.cssRules, rules, selector);
        } else if (rule.cssRules && (rule.type === 7 || (rule.cssRules[0] as CSSRule & { keyText?: string })?.keyText !== undefined)) {
            scanKeyframes(rule, rules);
        } else if (rule.cssRules && rule.type !== 5) {
            scanRuleList(rule.cssRules, rules, parent);
        }
    }
}

/** Every style rule in the document's readable stylesheets (not our own generated sheet). */
function scanDocumentRules(sheets: StyleSheetList | undefined): ScannedRule[] {
    const rules: ScannedRule[] = [];
    if (!sheets) return rules;
    for (let i = 0; i < sheets.length; i++) {
        const sheet = sheets[i] as CSSStyleSheet & { ownerNode?: Node | null };
        if ((sheet.ownerNode as Element | null)?.id === THEME_SCOPE_STYLE_ID) continue;
        try {
            if (sheet.cssRules) scanRuleList(sheet.cssRules, rules);
        } catch {
            // A cross-origin or not-yet-loaded sheet is skipped.
        }
    }
    return rules;
}

function planFromRules(rules: ScannedRule[]): ThemeScopePlan {
    return buildThemeScopePlan(rules, {
        themeIds: OMARCHY_THEMES.map((t) => t.id),
        lightThemes: new Set(OMARCHY_THEMES.filter((t) => t.light).map((t) => t.id)),
        defaultTheme: DEFAULT_THEME_ID,
    });
}

/** The document's style rules, as scanned for the plan (exported for the model tests). */
export function scanStyleRules(sheets: StyleSheetList | undefined = typeof document === "undefined" ? undefined : document.styleSheets): ScannedRule[] {
    return scanDocumentRules(sheets);
}

/** The plan for scanned rules with the bundled themes (exported for the model tests). */
export function planThemeRules(rules: ScannedRule[]): ThemeScopePlan {
    return planFromRules(rules);
}

/** The theme id the document's `<html>` carries, or the default when it carries none we know. */
function documentTheme(): string {
    const id = typeof document === "undefined" ? null : document.documentElement?.getAttribute("data-theme");
    return isKnownTheme(id) ? id : DEFAULT_THEME_ID;
}

function registerNonInherited(tokens: string[], registered: Set<string>): void {
    const api = (globalThis as unknown as { CSS?: { registerProperty?: (def: unknown) => void } }).CSS;
    if (typeof api?.registerProperty !== "function") return;
    for (const name of tokens) {
        if (registered.has(name)) continue;
        try {
            api.registerProperty({ name, syntax: "*", inherits: false });
        } catch {
            // Already registered elsewhere: leave its existing registration.
        }
        registered.add(name);
    }
}

function ensureStyleElement(doc: Document, css: string): HTMLStyleElement {
    let el = doc.getElementById(THEME_SCOPE_STYLE_ID) as HTMLStyleElement | null;
    if (!el) {
        el = doc.createElement("style");
        el.id = THEME_SCOPE_STYLE_ID;
        el.setAttribute("data-theme-scope-sheet", "");
        doc.head?.prepend(el);
    }
    if (el.textContent !== css) el.textContent = css;
    return el;
}

function cssFor(model: ScopeState, themeId: string): string {
    const id = model.plan.values.has(themeId) ? themeId : model.plan.defaultTheme;
    let css = model.css.get(id);
    if (css === undefined) {
        css = buildThemeScopeCss(model.plan, id);
        model.css.set(id, css);
    }
    return css;
}

function buildState(): ScopeState {
    const rules = scanDocumentRules(typeof document === "undefined" ? undefined : document.styleSheets);
    const plan = planFromRules(rules);
    const registered = state?.registered ?? new Set<string>();
    registerNonInherited(plan.changing, registered);
    return { plan, styleEl: null, css: new Map(), currentTheme: null, appliedCss: null, registered };
}

/** Rewrites the style element for `theme` on `model`, or installs `model` for the first time. */
function writeThemeCss(model: ScopeState, themeId: string): void {
    if (!model.plan.changing.length || typeof document === "undefined" || !document.head) return;
    const css = cssFor(model, themeId);
    if (model.styleEl === null) {
        model.styleEl = ensureStyleElement(document, css);
    } else if (model.appliedCss !== css || !model.styleEl.isConnected) {
        if (!model.styleEl.isConnected) document.head.prepend(model.styleEl);
        if (model.styleEl.textContent !== css) model.styleEl.textContent = css;
    }
    model.appliedCss = css;
    model.currentTheme = model.plan.values.has(themeId) ? themeId : model.plan.defaultTheme;
}

/**
 * Scans the document's stylesheets once, registers the theme-dependent custom properties non-inherited, and installs
 * the default theme's scoped token stylesheet. Idempotent; safe where there is no stylesheet (tests, jsdom).
 */
export function initThemeTokenScope(): void {
    if (state && state.styleEl) return;
    state = buildState();
    writeThemeCss(state, documentTheme());
    observeStyleSheets();
}

/** Whether `node` is or sits in a document stylesheet element other than our own generated one. */
function isForeignSheetNode(node: Node | null): boolean {
    const el = (node?.nodeType === 1 ? node : node?.parentElement) as Element | null;
    if (!el) return false;
    if (el.id === THEME_SCOPE_STYLE_ID) return false;
    return el.tagName === "STYLE" || el.tagName === "LINK";
}

function observeStyleSheets(): void {
    if (styleObserver || typeof MutationObserver === "undefined" || typeof document === "undefined" || !document.head) return;
    styleObserver = new MutationObserver((records) => {
        for (const record of records) {
            if (record.type === "characterData") {
                if (isForeignSheetNode(record.target)) {
                    queueRescan();
                    return;
                }
                continue;
            }
            // CodeMirror's style-mod reuses one <style> element and rewrites its contents when another theme module
            // mounts, so a sheet can change with no child added to <head>: watch the sheet's own subtree too.
            if (isForeignSheetNode(record.target)) {
                queueRescan();
                return;
            }
            for (const node of [...record.addedNodes, ...record.removedNodes]) {
                if (node instanceof Element && isForeignSheetNode(node)) {
                    queueRescan();
                    return;
                }
            }
        }
    });
    styleObserver.observe(document.head, { childList: true, subtree: true, characterData: true });
}

function queueRescan(): void {
    if (rescanQueued) return;
    rescanQueued = true;
    const run = () => {
        rescanQueued = false;
        if (!state) return;
        const previous = state;
        state = buildState();
        state.styleEl = previous.styleEl;
        state.currentTheme = previous.currentTheme;
        state.appliedCss = previous.appliedCss;
        writeThemeCss(state, previous.currentTheme ?? documentTheme());
    };
    if (typeof queueMicrotask === "function") queueMicrotask(run);
    else Promise.resolve().then(run);
}

/** The scoped token stylesheet write for a theme, in the click's task. No reads, no layout. */
export function applyThemeTokenScope(themeId: string): void {
    if (!state || !state.styleEl) initThemeTokenScope();
    if (!state) return;
    const id = isKnownTheme(themeId) ? themeId : DEFAULT_THEME_ID;
    if (state.currentTheme === id && state.appliedCss !== null) return;
    writeThemeCss(state, id);
}

/** For tests: forget the scanned plan and installed stylesheet. */
export function resetThemeTokenScopeForTest(): void {
    styleObserver?.disconnect();
    styleObserver = null;
    state?.styleEl?.remove();
    state = null;
    rescanQueued = false;
}
