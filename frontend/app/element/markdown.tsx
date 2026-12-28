// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { ErrorBoundary } from "@/app/element/errorboundary";
import { createContentBlockPlugin } from "@/app/element/markdown-contentblock-plugin";
import { transformBlocks, type MarkdownContentBlockType } from "@/app/element/markdown-util";
import { findSafeSplitPoint, settleOpenLink, settleOpenTail } from "@/app/element/markdown-incremental";
import { AM_SPAN_CLASSES } from "@/app/element/markdown-semantic";

/**
 * Deterministic work counters for the streaming-render invariants. Not a
 * profiler: these exist so a test can assert the SHAPE of the work (does
 * per-commit parse input stay bounded? is the processor built once?) without
 * measuring time. Reset via `__resetMarkdownRenderStats()` in tests.
 */
export const __markdownRenderStats = {
    /** Render-memo runs — one per committed text change. */
    commits: 0,
    /** Total characters handed to `processor.parse` across all commits. */
    parsedChars: 0,
    /** Times the unified processor + plugin chain has been constructed. */
    processorBuilds: 0,
    /** Frozen-prefix segments rendered to DOM (each exactly once per segment). */
    domSegmentRenders: 0,
    /** Open-tail renders that built (and swapped in) new DOM. */
    tailRebuilds: 0,
    /** Open-tail commits served by updating one existing text node instead. */
    tailInPlaceUpdates: 0,
};

export function __resetMarkdownRenderStats(): void {
    __markdownRenderStats.commits = 0;
    __markdownRenderStats.parsedChars = 0;
    __markdownRenderStats.processorBuilds = 0;
    __markdownRenderStats.domSegmentRenders = 0;
    __markdownRenderStats.tailRebuilds = 0;
    __markdownRenderStats.tailInPlaceUpdates = 0;
}

/**
 * The DOM tag a hast element renders as, for the tags whose text may be
 * patched in place (see `describeTail`). Only tags whose text lands directly in
 * an element of a known tag are listed; `p` goes through a component that
 * renders `div.paragraph`. Headings are deliberately absent — their text is
 * also their slug id and TOC entry. Nor is the text of an `agentmux:` link: a
 * place link's words decide what it shows beside them, so it is drawn again
 * (PlaceLink) whenever they change (deep links R20, G8).
 */
const PATCHABLE_TEXT_PARENT: Record<string, string> = {
    p: "DIV",
    code: "CODE",
    li: "LI",
    td: "TD",
    th: "TH",
    strong: "STRONG",
    em: "EM",
    del: "DEL",
    span: "SPAN",
    a: "A",
};

/** The slice of a hast node `describeTail` reads. */
type HastLike = {
    type: string;
    value?: string;
    tagName?: string;
    properties?: Record<string, unknown>;
    children?: HastLike[];
};

type TailDescription = {
    /** Structure of the tail with every text value elided — equal shapes differ only in text. */
    shape: string;
    /** Every text value, in document order. */
    texts: string[];
    /** Index into `texts` of the run that may be patched in place, or -1. */
    patchIndex: number;
    /** DOM tag the patchable run's parent renders as. */
    patchParentTag: string;
};

/**
 * One pass over the tail's hast: its shape (tags, properties, raw values —
 * everything except text), its text runs, and which run, if any, may be
 * updated in place. The patchable run is the LAST non-blank text: appending to
 * it is what a growing code fence, paragraph, list item or table cell does.
 */
function describeTail(children: HastLike[]): TailDescription {
    const texts: string[] = [];
    let patchIndex = -1;
    let patchParentTag = "";
    const parts: string[] = [];
    const walk = (nodes: HastLike[], parentTag: string, fixed: boolean): void => {
        for (const n of nodes) {
            if (n.type === "text") {
                const value = n.value ?? "";
                parts.push("#");
                const i = texts.push(value) - 1;
                if (value.trim() !== "") {
                    const tag = fixed ? undefined : PATCHABLE_TEXT_PARENT[parentTag];
                    patchIndex = tag ? i : -1;
                    patchParentTag = tag ?? "";
                }
            } else if (n.type === "element") {
                const tag = n.tagName ?? "";
                parts.push(`<${tag}${JSON.stringify(n.properties ?? {})}`);
                const place = tag === "a" && /^\s*agentmux:/i.test(String(n.properties?.href ?? ""));
                walk(n.children ?? [], tag, fixed || place || /^h[1-6]$/.test(tag));
                parts.push(">");
            } else {
                parts.push(`[${n.type}:${JSON.stringify(n.value ?? "")}]`);
            }
        }
    };
    walk(children, "", false);
    return { shape: parts.join(""), texts, patchIndex, patchParentTag };
}

/** The last text node under `nodes` (document order) with this exact value and parent tag. */
function findTextNode(nodes: unknown[], value: string, parentTag: string): Text | null {
    let found: Text | null = null;
    for (const root of nodes) {
        if (!(root instanceof Node)) continue;
        const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
        if (root instanceof Text && root.data === value && root.parentElement?.tagName === parentTag) found = root;
        for (let t = walker.nextNode(); t; t = walker.nextNode()) {
            const text = t as Text;
            if (text.data === value && text.parentElement?.tagName === parentTag) found = text;
        }
    }
    return found;
}
import { ALIGN_CLASS_REGEX, rehypeAlignToClass } from "@/app/element/rehype-align-to-class";
import remarkGithubAlerts, { ALERT_CLASSES } from "@/app/element/remark-github-alerts";
import remarkMermaidToTag from "@/app/element/remark-mermaid-to-tag";
import { TableBlock } from "@/app/element/table-block";
import { boundNumber, useAtomValueSafe, cn } from "@/util/util";
import { markEnd, markStart } from "@/perf";
import clsx from "clsx";
import { toJsxRuntime } from "hast-util-to-jsx-runtime";
import { createEffect, createMemo, createRoot, createSignal, onCleanup, Show, untrack } from "solid-js";
import type { Accessor, JSX, Setter } from "solid-js";
import type { PaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { usePaneSurfaceVisibility } from "@/app/store/surface-theme";
import { Fragment, jsx, jsxs } from "solid-js/h/jsx-runtime";
import { unified } from "unified";
import rehypeRaw from "rehype-raw";
import rehypeSanitize, { defaultSchema } from "rehype-sanitize";
import rehypeSlug from "rehype-slug";
import RemarkFlexibleToc, { TocItem } from "remark-flexible-toc";
import remarkGfm from "remark-gfm";
import remarkParse from "remark-parse";
import remarkRehype from "remark-rehype";
import { onLinkAuxClick, onLinkClick } from "./link-open";
import { classifyHref } from "./link-target";
import { PlaceLink } from "./PlaceLink";
import { deadReason, isPlain, requestFileCheck } from "@/app/links/file-check-store";
import { followHarnessOf, linkHarness } from "@/app/links/agent-harness";
import { linkIconClass } from "@/app/links/link-icon";
import { getSettingsKeyAtom } from "../store/global";
import { rehypeLinkifyWith } from "./rehype-linkify";
import { Code, CodeBlock } from "./markdown-codeblock";
import { MarkdownImg, type MarkdownMediaOpts, MuxBlock } from "./markdown-media";
import type { SurfaceContext } from "@/app/links/link-context";
import { ENTITY_LINK_CLASSES, rehypeEntities } from "@/app/links/rehype-entities";
import { tip } from "./tip";
import { rehypeLocalImageSrc } from "./rehype-local-image-src";
import { rehypeMarkCodeLang } from "./rehype-mark-code-lang";
import { Mermaid, MermaidErrorFallback } from "./markdown-mermaid";
import "./markdown.scss";

/** Any alignment class in a class string (ALIGN_CLASS_REGEX matches one class). */
const ALIGN_CLASS_REGEX_ANY = /(^|\s)text-(left|center|right)(\s|$)/;

/**
 * `solid-js/h` returns each element as a thunk that builds it on first call
 * and returns the same element on every later call (it is marked with a
 * `hyper-element` symbol). Left unresolved, Solid calls it from its insert
 * effect — so the element's components are created under that effect instead
 * of the root the caller rendered them in, and are disposed the next time the
 * effect re-runs while their DOM lives on. Resolving inside the root puts them
 * where they belong and yields real DOM nodes. Any other function (a reactive
 * accessor, e.g. ErrorBoundary's around a Mermaid diagram) is left as is, so
 * it stays reactive.
 */
function isHyperElement(v: unknown): v is () => unknown {
    return typeof v === "function" && Object.getOwnPropertySymbols(v).some((s) => s.description === "hyper-element");
}
function resolveHyperElements(nodes: JSX.Element[]): JSX.Element[] {
    const out: JSX.Element[] = [];
    const visit = (n: unknown): void => {
        while (isHyperElement(n)) n = n();
        // A resolved Fragment is an array of further children.
        if (Array.isArray(n)) for (const c of n) visit(c);
        else out.push(n as JSX.Element);
    };
    for (const n of nodes) visit(n);
    return out;
}

/** The words of a link's children, which are text or DOM nodes once rendered. */
function textOf(children: unknown): string {
    if (children == null || children === false) return "";
    if (typeof children === "string" || typeof children === "number") return String(children);
    if (Array.isArray(children)) return children.map(textOf).join("");
    if (typeof Node !== "undefined" && children instanceof Node) return children.textContent ?? "";
    if (typeof children === "function") return textOf((children as () => unknown)());
    return "";
}

const Link = ({
    setFocusedHeading,
    props,
    media,
    places,
    icons,
}: {
    props: JSX.AnchorHTMLAttributes<HTMLAnchorElement>;
    setFocusedHeading: (href: string) => void;
    /** The agent's message the link is in: a path link of a container agent is opened by srv from the agent's folders. */
    media?: MarkdownMediaOpts;
    /** The surface is a conversation (it links entities): a place link is drawn in its agent form. Elsewhere (a file's
     *  preview) a place is its words, never a link (deep links G4). */
    places?: boolean;
    /** Links show the icon of what they open (link-icon.ts). */
    icons?: boolean;
}) => {
    const place = classifyHref((props as any).href);
    if (place.kind === "place") {
        const words = textOf((props as any).children);
        return places ? <PlaceLink to={place.link} text={words} form="agent" /> : <span>{words}</span>;
    }
    const owner = () => (media ? { blockId: media.blockId, confined: media.confined } : undefined);
    // A file the message names: srv says on hover whether it is in the agent's folders, and a dead one is a muted word.
    const fileOf = () => {
        const target = classifyHref((props as any).href);
        return target.kind === "entityfile" && media?.blockId ? target.path : undefined;
    };
    const dead = () => {
        const path = fileOf();
        return path && media?.blockId ? deadReason(media.blockId, path) : undefined;
    };
    const plain = () => {
        const path = fileOf();
        return Boolean(path && media?.blockId && isPlain(media.blockId, path));
    };
    const check = () => {
        const path = fileOf();
        if (path && media?.blockId) requestFileCheck(media.blockId, path);
    };
    const onClick = (e: MouseEvent) => {
        const href = (props as any).href as string;
        if (dead() || plain()) {
            e.preventDefault();
            return;
        }
        if (href?.startsWith("#")) {
            e.preventDefault();
            setFocusedHeading(href);
        } else if (href) {
            onLinkClick(e, href, owner());
        } else {
            e.preventDefault();
        }
    };
    const onAuxClick = (e: MouseEvent) => {
        const href = (props as any).href as string;
        if (!href || href.startsWith("#")) {
            if (e.button === 1) e.preventDefault();
            return;
        }
        onLinkAuxClick(e, href, owner());
    };
    // A link `rehypeEntities` made carries its class and what a click does (its accessible name, and the hover).
    const p = props as any;
    const name: string | undefined = p["aria-label"] ?? p.ariaLabel;
    if (icons) followHarnessOf(p.href);
    return (
        <a
            href={p.href}
            class={[p.class ?? p.className, icons && linkIconClass(p.href)].filter(Boolean).join(" ") || undefined}
            classList={{ "entity-link--dead": Boolean(dead()), "entity-link--plain": plain() }}
            data-harness={icons ? linkHarness(p.href) : undefined}
            aria-label={plain() ? undefined : (dead() ?? name)}
            {...tip(plain() ? undefined : (dead() ?? name))}
            onClick={onClick}
            onAuxClick={onAuxClick}
            onMouseEnter={check}
            onFocus={check}
        >
            {p.children}
        </a>
    );
};

const Heading = ({ props, hnum }: { props: JSX.HTMLAttributes<HTMLHeadingElement>; hnum: number }) => {
    return (
        <div id={(props as any).id} class={clsx("heading", `is-${hnum}`)}>
            {(props as any).children}
        </div>
    );
};

type MarkdownProps = {
    text?: string;
    textAtom?: (() => string) | (() => Promise<string>);
    showTocAtom?: () => boolean;
    style?: JSX.CSSProperties;
    class?: string;
    contentClass?: string;
    onClickExecute?: (cmd: string) => void;
    /** Inline images from local files and click-to-load remote ones. Only the
     *  agent's own messages pass this (SPEC_AGENT_PANE_RICH_OUTPUT §4.1);
     *  without it, a markdown image never makes the pane fetch anything. */
    media?: MarkdownMediaOpts;
    /** What the surface knows about the text (who wrote it, its repository): agent names, task numbers and pull
     *  requests in it become links (spec §4.5). Without it, nothing is linked beyond web addresses. */
    entities?: SurfaceContext;
    /** The text is a conversation's words, so its links show an icon. Absent, it follows `entities`; a file's
     *  preview or a skill's text looks like the file. */
    linkIcons?: boolean;
    /** `.content` scrolls with a native scrollbar, styled by the universal
     *  `*::-webkit-scrollbar` rule (app.scss) like every other scroll surface. */
    scrollable?: boolean;
    rehype?: boolean;
    /** When false, skip the (expensive) syntax-highlighting rehype plugin
     *  while keeping every other plugin (sanitize, etc.). */
    highlight?: boolean;
    /** The text is still growing. Only the trailing open block can still
     *  change, so only it is rendered cheaply (without syntax highlighting);
     *  closed blocks before it are rendered at full quality exactly once.
     *  Flipping this re-renders that trailing block and nothing else. Read
     *  reactively. */
    streaming?: boolean;
    fontSizeOverride?: number;
    fixedFontSizeOverride?: number;
};

/**
 * What a rendered `<waveblock>` depends on, as a comparable string: each
 * block's key, id and content length — exactly what MuxBlock displays. Empty
 * for the overwhelmingly common no-blocks document, so it costs nothing on the
 * streaming fast path.
 */
function blocksSignature(blocks: Map<string, MarkdownContentBlockType>): string {
    if (blocks.size === 0) return "";
    let sig = "";
    for (const [key, b] of blocks) sig += `${key}\u0000${b.id}\u0000${b.content.length}\u0001`;
    return sig;
}

/** The unified processor both render paths build. */
type Processor = ReturnType<typeof buildProcessor>;

/** One render of the document or of a segment of it: DOM plus the TOC entries it carries. */
type RenderedMarkdown = { element: JSX.Element; toc: TocItem[] };

type FrozenPrefix = {
    end: number;
    source: string;
    highlight: boolean;
    /** `blocksSignature` of the content-block map the frozen DOM was rendered with. */
    blocks: string;
    toc: TocItem[];
    elements: JSX.Element[];
    disposers: (() => void)[];
};

type TailCache = {
    desc: TailDescription;
    nodes: JSX.Element[];
    toc: TocItem[];
    textNode: Text | null;
    dispose: () => void;
};

/** What a commit of the render memo works from, read once at its start. */
type Commit = {
    txt: string;
    highlight: boolean;
    blocks: string;
    processor: Accessor<Processor>;
    tailProc: Processor;
    openTail: (text: string) => string;
};

/** What the Markdown component and the functions that serve it share. */
interface MarkdownState {
    rehype: boolean;
    style: JSX.CSSProperties | undefined;
    className: string | undefined;
    contentClassName: string | undefined;
    scrollable: boolean;
    fontSizeOverride: number | undefined;
    fixedFontSizeOverride: number | undefined;
    focusedHeading: Accessor<string | null>;
    setFocusedHeading: Setter<string | null>;
    contentsEl: HTMLDivElement | undefined;
    tocEl: HTMLDivElement | undefined;
    idPrefix: Accessor<string>;
    showToc: Accessor<boolean>;
    transformedText: Accessor<string>;
    contentBlocksMap: Accessor<Map<string, MarkdownContentBlockType>>;
    stats: typeof __markdownRenderStats;
    tocRef: TocItem[];
    blocksRef: Map<string, MarkdownContentBlockType>;

    /**
     * Already-parsed prefix of the current message: the part far enough from
     * the end that no further streamed text can change how it parses. Holds
     * the toc entries it produced AND the DOM it rendered to, so growth only
     * ever costs a parse of the NEW bytes and a render of the NEW segment.
     * Null means "nothing frozen — parse and render it whole".
     *
     * `elements` are real DOM nodes (Solid's jsx runtime builds eagerly). Each
     * commit hands `[...elements, tail]` back to Solid, whose array reconcile
     * keeps identical node references in place and only inserts/removes the
     * tail — the DOM half of incremental rendering. Before this, the frozen
     * hast was reused but `toJsxRuntime` rebuilt the WHOLE element tree per
     * commit and swapped it, re-creating every paragraph/heading/code block/
     * table of the message ~11×/s (ANALYSIS_AGENT_PANE_FLUSH_REMOUNT_CHURN_2026_09_23 §6.1).
     *
     * Each segment is rendered under its own `createRoot`, not inside the
     * render memo: a memo disposes every computation it owned when it re-runs,
     * which would strand the segment's components (code-block highlighting,
     * mermaid, waveblocks) with dead effects while their DOM lived on. Roots
     * are disposed when the prefix is invalidated or the component unmounts.
     */
    frozen: FrozenPrefix | null;
    /**
     * The open tail's rendered DOM, kept across commits. While a commit changes
     * only the tail's last run of text — a code fence, paragraph, list item or
     * table cell growing — that one text node is updated and the rest of the
     * DOM is reused. Rebuilding and swapping the whole block every commit was
     * ~23 % of streaming work (`replaceChild` of the open block,
     * TRACKING_AGENT_PANE_BOUNDED_LIVE_WINDOW_2026_09_23.md §3.8/§4), and it
     * scaled with the open block's size: a 100-line code fence was rebuilt ~11×
     * a second per streaming pane.
     *
     * Everything else still rebuilds: any change of structure, of a property,
     * of an earlier text run, or of text in a heading (slug id + TOC). Rendered
     * under its own root, like frozen segments, so it can outlive a commit;
     * disposed when replaced or on unmount.
     */
    tail: TailCache | null;
    /** Whether the open tail may be patched in place (`markdown:streamtailinplace`). */
    tailInPlace: boolean;
    jsxRuntimeOptions: Parameters<typeof toJsxRuntime>[1];
    highlightOn: Accessor<boolean>;
    streamingOn: Accessor<boolean>;
    entities: Accessor<SurfaceContext | undefined>;
    /** The tail processor that skips highlighting; built on first need (see `tailProcessor`). */
    plainProcessor: Processor | undefined;
}

type MarkdownComponentDeps = {
    props: MarkdownProps;
    setFocusedHeading: Setter<string | null>;
    onClickExecute: ((cmd: string) => void) | undefined;
    contentBlocksMap: Accessor<Map<string, MarkdownContentBlockType>>;
    visibility: Accessor<PaneTabVisibility>;
};

function createMarkdownState(props: MarkdownProps, visibility: Accessor<PaneTabVisibility>): MarkdownState {
    // `text` is read via props.text inside the resolvedText memo so
    // streaming markdown (where the parent passes a continuously
    // growing string) re-renders. Other props are mostly static (atom
    // refs, style, class) — destructure those for terseness without
    // losing reactivity on the one prop that needs it.
    // (codex P1 on PR #786 — the streaming buffer keeps MarkdownBlock
    // mounted across token deltas, but Markdown's own destructuring
    // froze the captured `text` value at first mount.)
    const {
        textAtom,
        showTocAtom,
        style,
        class: className,
        contentClass: contentClassName,
        fontSizeOverride,
        fixedFontSizeOverride,
        scrollable = true,
        rehype = true,
        onClickExecute,
    } = props;
    const [focusedHeading, setFocusedHeading] = createSignal<string | null>(null);

    const [idPrefix] = createSignal<string>(crypto.randomUUID());

    const { showToc, transformedText, contentBlocksMap } = createTextMemos(props, textAtom, showTocAtom);

    const markdownComponents = createMarkdownComponents({ props, setFocusedHeading, onClickExecute, contentBlocksMap, visibility });

    // Counts WORK, not milliseconds — deliberately.
    //
    // The regression these guard against is algorithmic (re-parsing the whole
    // message per streaming commit, and rebuilding the plugin chain to do it).
    // A wall-clock assertion for that is flaky on shared CI runners to the
    // point of being theater — the position this repo already took in
    // Discussion #1161, and the reason these are counters instead. Counts are
    // deterministic, machine-independent, and fail for a comprehensible
    // reason. See ANALYSIS_AGENT_PANE_TYPING_UNDER_LOAD_2026_09_22
    // and markdown-render-work.test.tsx, which asserts on them.
    //
    // Cost when nobody is looking: three integer adds per render.
    // eslint-disable-next-line
    const stats = __markdownRenderStats;

    // Stable across commits, deliberately: the processor (`buildProcessor`) closes over
    // these once, and each render run refreshes their CONTENTS rather than
    // rebinding them. That is what lets one processor outlive a commit.
    const tocRef: TocItem[] = [];
    const blocksRef = new Map<string, any>();

    const jsxRuntimeOptions = createJsxRuntimeOptions(markdownComponents);

    // Kill switch (`markdown:streamtailinplace` = false): always rebuild the
    // tail, as before. Read once per instance, untracked — a flip applies to
    // messages rendered after it, never mid-render.
    const tailInPlace = untrack(() => getSettingsKeyAtom("markdown:streamtailinplace")()) !== false;

    const { highlightOn, streamingOn } = createRenderFlags(props);

    return {
        rehype,
        style,
        className,
        contentClassName,
        scrollable,
        fontSizeOverride,
        fixedFontSizeOverride,
        focusedHeading,
        setFocusedHeading,
        contentsEl: undefined,
        tocEl: undefined,
        idPrefix,
        showToc,
        transformedText,
        contentBlocksMap,
        stats,
        tocRef,
        blocksRef,
        frozen: null,
        tail: null,
        tailInPlace,
        jsxRuntimeOptions,
        highlightOn,
        streamingOn,
        entities: () => props.entities,
        plainProcessor: undefined,
    };
}

function createTextMemos(
    props: MarkdownProps,
    textAtom: MarkdownProps["textAtom"],
    showTocAtom: MarkdownProps["showTocAtom"],
): Pick<MarkdownState, "showToc" | "transformedText" | "contentBlocksMap"> {
    // `useAtomValueSafe(textAtom)` must be called INSIDE the memo, not hoisted
    // to a plain outer `const`. `textAtom` (e.g. the editor's `() => liveDoc()`)
    // is a live reactive getter — calling it once at component-setup time
    // (before setup, before any effect has had a chance to seed the real
    // value) froze the memo's only input, so it never recomputed again for
    // the lifetime of this component instance. On a freshly-mounted markdown
    // preview this snapshot was almost always "" (the seed value hasn't
    // landed yet), producing a permanently blank preview — "fixed" only by
    // remounting the component (e.g. toggling Source → Preview), which
    // re-captures a fresh (by-then-correct) snapshot. Reading the accessor
    // here makes the memo properly track its underlying signal.
    const resolvedText = createMemo(() => useAtomValueSafe<string>(textAtom as any) ?? props.text ?? "");
    const showToc = createMemo(() => useAtomValueSafe(showTocAtom) ?? false);

    const transformedOutput = createMemo(() => transformBlocks(resolvedText()));
    const transformedText = createMemo(() => transformedOutput().content);
    const contentBlocksMap = createMemo(() => transformedOutput().blocks);
    return { showToc, transformedText, contentBlocksMap };
}

function createRenderFlags(props: MarkdownProps): Pick<MarkdownState, "highlightOn" | "streamingOn"> {
    // Resolved ONCE as boolean memos. Callers pass these as getters over
    // their own signal (MarkdownBlock: `streaming={view().streaming}`, where
    // `view()` is a new object every streaming commit). Reading the prop
    // directly inside the processor memo tracked that upstream signal, so the
    // whole plugin chain was rebuilt once per commit even though the boolean
    // never changed — live counters read `processorBuilds == commits` under
    // real streaming while the static-prop test stayed green. A memo compares
    // the resolved boolean, so only a real flip propagates.
    // (ANALYSIS_AGENT_PANE_FLUSH_REMOUNT_CHURN_2026_09_23 §6.)
    const highlightOn = createMemo<boolean>(() => props.highlight ?? true);
    const streamingOn = createMemo<boolean>(() => props.streaming ?? false);
    return { highlightOn, streamingOn };
}

function createJsxRuntimeOptions(markdownComponents: ReturnType<typeof createMarkdownComponents>): MarkdownState["jsxRuntimeOptions"] {
    // One options object for every hast → DOM render in `hastToElement` (whole
    // document, frozen segment, trailing block); the casts are the same ones the
    // single pre-incremental call site carried.
    return {
        jsx: jsx as any,
        jsxs: jsxs as any,
        Fragment: Fragment as any,
        passKeys: false,
        components: markdownComponents as any,
    };
}

function createMarkdownComponents({ props, setFocusedHeading, onClickExecute, contentBlocksMap, visibility }: MarkdownComponentDeps) {
    const markdownComponents: Record<string, any> = {
        a: (linkProps: any) => <Link props={linkProps} setFocusedHeading={setFocusedHeading} media={props.media} places={Boolean(props.entities)} icons={props.linkIcons ?? Boolean(props.entities)} />,
        p: (props: any) => <div class="paragraph" {...props} />,
        h1: (props: any) => <Heading props={props} hnum={1} />,
        h2: (props: any) => <Heading props={props} hnum={2} />,
        h3: (props: any) => <Heading props={props} hnum={3} />,
        h4: (props: any) => <Heading props={props} hnum={4} />,
        h5: (props: any) => <Heading props={props} hnum={5} />,
        h6: (props: any) => <Heading props={props} hnum={6} />,
        img: (imgProps: any) => <MarkdownImg props={imgProps} media={props.media} />,
        code: (codeProps: any) => <Code {...codeProps} visibility={visibility} />,
        pre: (props: any) => <CodeBlock children={props.children} onClickExecute={onClickExecute} />,
        table: (props: any) => <TableBlock>{props.children}</TableBlock>,
        thead: (props: any) => <thead class="border-b border-border bg-hover">{props.children}</thead>,
        tbody: (props: any) => <tbody>{props.children}</tbody>,
        tr: (props: any) => <tr class="border-b border-border/40 last:border-0">{props.children}</tr>,
        th: (props: any) => {
            // Spread sanitizer-survived attributes (colspan, rowspan,
            // scope) so raw HTML tables retain their structure. Codex
            // P2 on PR #754. Override className so alignment classes
            // from rehypeAlignToClass + the cell's typography classes
            // both apply.
            const { children, className, ...rest } = props;
            return (
                <th
                    {...rest}
                    class={cn(
                        "px-3 py-2 text-xs font-semibold uppercase tracking-wide text-primary",
                        // Left unless the column is aligned (rehype-align-to-class):
                        // cn no longer drops one of two clashing classes.
                        !ALIGN_CLASS_REGEX_ANY.test(className ?? "") && "text-left",
                        className,
                    )}
                >
                    {children}
                </th>
            );
        },
        td: (props: any) => {
            const { children, className, ...rest } = props;
            return (
                <td
                    {...rest}
                    class={cn("px-3 py-2 text-sm text-secondary", className)}
                >
                    {children}
                </td>
            );
        },
        waveblock: (props: any) => <MuxBlock {...props} blockmap={contentBlocksMap()} />,
        mermaidblock: (props: any) => {
            const getTextContent = (children: any): string => {
                if (typeof children === "string") return children;
                if (Array.isArray(children)) return children.map(getTextContent).join("");
                if (children && typeof children === "object" && children.props?.children)
                    return getTextContent(children.props.children);
                return String(children || "");
            };
            const chartText = getTextContent(props.children);
            return (
                <ErrorBoundary fallback={<MermaidErrorFallback chart={chartText} />}>
                    <Mermaid chart={chartText} visibility={visibility} />
                </ErrorBoundary>
            );
        },
    };
    return markdownComponents;
}

function watchHeadingScroll(s: MarkdownState): void {
    createEffect(() => {
        const heading = s.focusedHeading();
        if (!heading) return;
        const viewport = s.contentsEl;
        if (!viewport) return;
        const el = document.getElementById(s.idPrefix() + heading.slice(1));
        if (el) {
            const headingRect = el.getBoundingClientRect();
            const viewportRect = viewport.getBoundingClientRect();
            viewport.scrollBy({ top: headingRect.top - viewportRect.top });
        }
    });
}

function createMergedStyle(s: MarkdownState): Accessor<JSX.CSSProperties> {
    return createMemo((): JSX.CSSProperties => {
        const merged: Record<string, any> = { ...(s.style ?? {}) };
        if (s.fontSizeOverride != null) {
            merged["--markdown-font-size"] = `${boundNumber(s.fontSizeOverride, 6, 64)}px`;
        }
        if (s.fixedFontSizeOverride != null) {
            merged["--markdown-fixed-font-size"] = `${boundNumber(s.fixedFontSizeOverride, 6, 64)}px`;
        }
        return merged;
    });
}

function disposeFrozen(s: MarkdownState): void {
    if (!s.frozen) return;
    for (const d of s.frozen.disposers) d();
    s.frozen = null;
}

function disposeTail(s: MarkdownState): void {
    if (!s.tail) return;
    s.tail.dispose();
    s.tail = null;
}

function hastToElement(s: MarkdownState, children: any[]): JSX.Element {
    return toJsxRuntime({ type: "root", children } as any, s.jsxRuntimeOptions) as JSX.Element;
}

/** Render one independent hast segment to DOM under its own owner. */
function renderSegment(s: MarkdownState, children: any[]): { element: JSX.Element; dispose: () => void } {
    return createRoot((dispose) => {
        s.stats.domSegmentRenders++;
        try {
            // Resolved here so the segment's components are owned by THIS
            // root (see resolveHyperElements), not by the insert effect.
            return { element: resolveHyperElements(flatNodes(hastToElement(s, children))), dispose };
        } catch (e) {
            // The root exists the moment createRoot runs its callback; if
            // the render throws, nothing above ever receives `dispose`, so
            // the root's reactive scope would leak. Tear it down here and
            // let the render memo's catch handle the error as before.
            // (ReAgent P2 on PR #3559.)
            dispose();
            throw e;
        }
    });
}

/** Render (or patch) the open tail from its hast; returns its DOM nodes. */
function renderTail(s: MarkdownState, children: HastLike[], toc: TocItem[]): { nodes: JSX.Element[]; toc: TocItem[] } {
    const desc = describeTail(children);
    const prev = s.tail;
    const samePatchableShape =
        s.tailInPlace &&
        prev !== null &&
        desc.patchIndex >= 0 &&
        prev.desc.shape === desc.shape &&
        prev.desc.patchIndex === desc.patchIndex &&
        prev.desc.texts.every((t, i) => i === desc.patchIndex || t === desc.texts[i]);
    // Located lazily: Solid inserts a render's children through render
    // effects that run only after this memo finishes, so the text node
    // does not exist yet when the tail is first built.
    if (samePatchableShape && prev.textNode === null) {
        prev.textNode = findTextNode(prev.nodes, prev.desc.texts[prev.desc.patchIndex], prev.desc.patchParentTag);
    }
    if (samePatchableShape && prev.textNode?.isConnected) {
        const next = desc.texts[desc.patchIndex];
        if (prev.textNode.data !== next) prev.textNode.data = next;
        prev.desc = desc;
        s.stats.tailInPlaceUpdates++;
        // Same shape and no heading text changed, so the TOC is unchanged.
        return { nodes: prev.nodes, toc: prev.toc };
    }

    disposeTail(s);
    const rendered = createRoot((dispose) => {
        try {
            return { nodes: resolveHyperElements(flatNodes(hastToElement(s, children))), dispose };
        } catch (e) {
            dispose();
            throw e;
        }
    });
    const nodes = rendered.nodes;
    s.tail = { desc, nodes, toc, textNode: null, dispose: rendered.dispose };
    s.stats.tailRebuilds++;
    return { nodes, toc };
}

/** Solid accepts nested arrays, but flatten so the reconcile sees one flat node list.
 *  (Hand-rolled: `Array#flat(Infinity)` over `JSX.Element` trips TS2589.) */
function flatNodes(v: JSX.Element): JSX.Element[] {
    if (!Array.isArray(v)) return [v];
    const out: JSX.Element[] = [];
    for (const item of v) out.push(...flatNodes(item));
    return out;
}

function buildProcessor(s: MarkdownState, withHighlight: boolean) {
    s.stats.processorBuilds++;
    const rehypePlugins: any[] = s.rehype
        ? [
              rehypeRaw,
              rehypeLocalImageSrc,
              rehypeAlignToClass,
              // The files an agent's message names are the entity layer's, so the web linker leaves them alone.
              rehypeLinkifyWith(() => {
                  const author = s.entities()?.author;
                  return author?.kind === "agent" && !author.remote;
              }),
              () => rehypeEntities(s.entities),
              () =>
                  rehypeSanitize({
                      ...defaultSchema,
                      attributes: {
                          ...defaultSchema.attributes,
                          // The default's own `className` entry (a footnote's) is replaced, not joined: two entries for
                          // one property leave only the first. Only the classes of the links `rehypeEntities` makes
                          // are added to it.
                          a: [
                              ...(defaultSchema.attributes?.a || []).filter((x) => !(Array.isArray(x) && x[0] === "className")),
                              ["className", "data-footnote-backref", ...ENTITY_LINK_CLASSES],
                          ],
                          span: [
                              ...(defaultSchema.attributes?.span || []),
                              // The semantic colour set agents may use. Code
                              // colour comes after the sanitizer (shiki,
                              // markdown-codeblock.tsx), not as classes here.
                              ["className", ...AM_SPAN_CLASSES],
                          ],
                          th: [
                              ...(defaultSchema.attributes?.th || []),
                              ["className", ALIGN_CLASS_REGEX],
                          ],
                          td: [
                              ...(defaultSchema.attributes?.td || []),
                              ["className", ALIGN_CLASS_REGEX],
                          ],
                          // GitHub-style callouts (remark-github-alerts).
                          div: [...(defaultSchema.attributes?.div || []), ["className", ...ALERT_CLASSES]],
                          waveblock: [["blockkey"]],
                      },
                      tagNames: [
                          // Not <picture>/<source>: a remote `srcset` beside
                          // a local image would load with no click (§4.3).
                          ...(defaultSchema.tagNames || []).filter((t) => t !== "picture" && t !== "source"),
                          "span",
                          "waveblock",
                          "mermaidblock",
                      ],
                      // `file:` carries a Windows drive path through
                      // (rehype-local-image-src); `data:` lets an inline
                      // image render (no request). An image src is only
                      // ever loaded by MarkdownImg, which decides what may
                      // be fetched; the sanitizer isn't that gate.
                      //
                      // A link's `file:` (a local path, drive paths included) and `agentmux:` (a task) are
                      // only ever navigated by the click handler (link-open.ts, link-target.ts), which
                      // opens a pane for them and hands nothing else to the OS. `javascript:` stays out.
                      protocols: {
                          ...defaultSchema.protocols,
                          src: [...(defaultSchema.protocols?.src || []), "file", "data"],
                          href: [...(defaultSchema.protocols?.href || []), "file", "agentmux"],
                      },
                  }),
              () => rehypeSlug({ prefix: s.idPrefix() }),
              // After the sanitizer: marks fenced blocks for shiki
              // (markdown-codeblock.tsx), unless this render skips colour.
              ...(withHighlight ? [rehypeMarkCodeLang] : []),
          ]
        : [];

    const remarkPlugins: any[] = [
        remarkGithubAlerts,
        remarkMermaidToTag,
        remarkGfm,
        [RemarkFlexibleToc, { tocRef: s.tocRef }],
        [createContentBlockPlugin, { blocks: s.blocksRef }],
    ];

    return unified()
        .use(remarkParse)
        .use(remarkPlugins as any)
        .use(remarkRehype as any, { allowDangerousHtml: true })
        .use(rehypePlugins as any);
}

/**
 * Renders the trailing open block. While streaming it skips highlighting:
 * that block is re-rendered on every commit, and highlighting a code block
 * that is still growing is the expensive part. Everything else about the
 * two processors is identical, so the tail looks the same apart from
 * colour until it closes or the stream settles.
 *
 * The frozen prefix never uses this. It used to be rendered with whichever
 * processor the current commit had, so each streaming ↔ settled flip —
 * which MarkdownBlock infers from a 90 ms quiet gap, and which real
 * streams cross constantly — invalidated it and re-parsed the WHOLE
 * message (TRACKING_AGENT_PANE_BOUNDED_LIVE_WINDOW_2026_09_23.md §3.4;
 * MarkdownBlock.stream-pauses.test.tsx).
 */
function tailProcessor(s: MarkdownState, processor: Accessor<Processor>): Processor {
    return s.highlightOn() && s.streamingOn() ? (s.plainProcessor ??= buildProcessor(s, false)) : processor();
}

function createRenderedMarkdown(s: MarkdownState): Accessor<RenderedMarkdown> {
    // The unified processor used to be constructed INSIDE the render memo, so
    // the entire plugin chain was rebuilt on every streaming commit — ~11x a
    // second per streaming pane, measured at roughly 4ms of the per-commit
    // cost (ANALYSIS_AGENT_PANE_TYPING_UNDER_LOAD_2026_09_22
    // §6.5). It depends only on `highlight` and the slug prefix, never on the
    // text, so it is memoized on those and reused. This matters more, not
    // less, once per-commit parse cost comes down: at ~1ms of parse, a 4ms
    // rebuild would dominate what it is rebuilding.

    /** Renders closed blocks: the document's final quality. */
    const processor = createMemo(() => buildProcessor(s, s.highlightOn()));
    return createMemo(() => renderCommit(s, processor));
}

/**
 * Parse ONE independent segment. `tocRef` is cleared per call, not per
 * commit, because a commit may now run this more than once and each
 * segment's headings have to be collected separately before the next
 * call wipes them.
 */
function runSegment(s: MarkdownState, src: string, proc: Processor, open = false): { children: any[]; toc: TocItem[] } {
    s.tocRef.length = 0;
    s.stats.parsedChars += src.length;
    // `open`: the segment is the one still growing, so a link touching its end waits (links/rehype-entities.ts).
    const hast: any = proc.runSync(proc.parse(src), { data: { open } } as any);
    return { children: hast.children ?? [], toc: s.tocRef.slice() };
}

function renderCommit(s: MarkdownState, processor: Accessor<Processor>): RenderedMarkdown {
    const txt = s.transformedText();
    s.stats.commits++;
    markStart("markdown-render");

    // Refresh the contents the memoized processor's plugins read at
    // transform time. `tocRef` must be CLEARED, not replaced — it is now
    // shared with the processor, and carrying entries across runs would
    // reintroduce the duplicate/stale-heading accumulation fixed in
    // issue #789.
    s.blocksRef.clear();
    for (const [k, v] of s.contentBlocksMap()) s.blocksRef.set(k, v);

    // The frozen prefix's cache key is the FINAL highlight setting only —
    // never `streaming`, which affects the open tail alone (see
    // `tailProcessor`). Reading both here keeps this memo tracking both.
    const highlight = s.highlightOn();
    const tailProc = tailProcessor(s, processor);
    const blocks = blocksSignature(s.contentBlocksMap());
    // While streaming, a colour span's tag can arrive half-typed, and
    // markdown shows an unclosed `<span` as literal text. Hold that
    // fragment back until its `>` arrives
    // (SPEC_AGENT_PANE_RICH_OUTPUT_2026_09_27.md §2.4). A link's destination
    // is likewise shown compact from its first character, not raw until its
    // `)`, and that holds for the settled render too: a stream that pauses
    // for the settle window is rendered settled (MarkdownBlockState.ts) with
    // more text still to come. Only the open tail is ever affected, and the
    // half-typed tag is only held back while streaming.
    const streamingNow = s.streamingOn();
    const openTail = (text: string) => (streamingNow ? settleOpenTail(text) : settleOpenLink(text));
    const c: Commit = { txt, highlight, blocks, processor, tailProc, openTail };

    try {
        // Incremental path: freeze the part of the message that can no
        // longer change meaning and parse only the trailing open block, so
        // each byte is parsed once instead of once per commit. Falls back
        // to a whole-document parse whenever a split cannot be PROVEN safe
        // (see markdown-incremental.ts) — that fallback is just today's
        // behavior, so the worst case is unchanged.
        const splitAt = findSafeSplitPoint(txt);
        const { element, toc } = splitAt <= 0 ? renderWhole(s, c) : renderIncremental(s, c, splitAt);

        // `toc` is assembled from per-segment copies (`renderWhole`, `renderIncremental`), never the live
        // `tocRef` — that array is cleared on the next `runSegment` call,
        // so handing it out would let a consumer observe it empty later.
        // Assembling per segment is also what preserves issue #789's
        // guarantee that the toc reflects only the current text.
        return { element, toc };
    } catch (e) {
        console.error("Markdown render error:", e);
        // A failed incremental parse must not leave a poisoned cache
        // behind for the next commit to build on.
        disposeFrozen(s);
        disposeTail(s);
        return { element: <pre>{txt}</pre>, toc: [] as TocItem[] };
    } finally {
        markEnd("markdown-render", `len=${txt.length}`);
    }
}

function renderWhole(s: MarkdownState, c: Commit): RenderedMarkdown {
    const { txt, tailProc, openTail } = c;
    disposeFrozen(s);
    // Nothing is provably closed, so all of it is the open tail.
    const whole = runSegment(s, openTail(txt), tailProc, s.streamingOn());
    const t = renderTail(s, whole.children, whole.toc);
    return { element: t.nodes, toc: t.toc };
}

function renderIncremental(s: MarkdownState, c: Commit, splitAt: number): RenderedMarkdown {
    const { txt, highlight, blocks, processor, tailProc, openTail } = c;
    // The cache is only valid if this really is the same document
    // growing. A non-append edit (history restore, switching
    // messages) or a `highlight` flip invalidates it — the frozen
    // DOM was produced by a different processor in that case. A
    // `streaming` flip does not: frozen segments are closed, so
    // they are always rendered with the final processor.
    // Content-block data is a third input: an `@@@start … @@@end`
    // block becomes a `<waveblock>` placeholder whose text doesn't
    // change when the block's body does, and MuxBlock reads its
    // `blockmap` once at creation — so a frozen placeholder would
    // keep showing the old block. (Codex P2 on #3559.)
    if (s.frozen && (s.frozen.highlight !== highlight || s.frozen.blocks !== blocks || !txt.startsWith(s.frozen.source))) {
        disposeFrozen(s);
    }
    if (!s.frozen || splitAt > s.frozen.end) {
        const from = s.frozen ? s.frozen.end : 0;
        const seg = runSegment(s, txt.slice(from, splitAt), processor());
        const rendered = renderSegment(s, seg.children);
        s.frozen = {
            end: splitAt,
            source: txt.slice(0, splitAt),
            highlight,
            blocks,
            toc: s.frozen ? s.frozen.toc.concat(seg.toc) : seg.toc,
            elements: s.frozen ? s.frozen.elements.concat(flatNodes(rendered.element)) : flatNodes(rendered.element),
            disposers: s.frozen ? s.frozen.disposers.concat(rendered.dispose) : [rendered.dispose],
        };
    }
    // Only the trailing open block is parsed per commit, and only
    // rebuilt when more than its last text run changed (see
    // `renderTail`). Solid's array reconcile keeps identical node
    // references, so `frozen.elements` — and a patched tail — are
    // left in place.
    const parsedTail = runSegment(s, openTail(txt.slice(splitAt)), tailProc, s.streamingOn());
    const t = renderTail(s, parsedTail.children, parsedTail.toc);
    const element = s.frozen.elements.concat(t.nodes);
    const toc = s.frozen.toc.concat(t.toc);
    return { element, toc };
}

const Markdown = (props: MarkdownProps) => {
    const surfaceVisibility = usePaneSurfaceVisibility();
    const s = createMarkdownState(props, surfaceVisibility);
    watchHeadingScroll(s);
    onCleanup(() => disposeFrozen(s));
    onCleanup(() => disposeTail(s));
    const renderedMarkdown = createRenderedMarkdown(s);

    // Reactive TOC, derived from the render memo. Re-derives whenever the text
    // changes so streaming markdown keeps the TOC in sync, instead of the old
    // non-reactive array that stayed stuck on the first heading set.
    const tocItems = createMemo<TocItem[]>(() => renderedMarkdown().toc);

    const mergedStyle = createMergedStyle(s);

    return (
        <div class={clsx("markdown", s.className)} style={mergedStyle() as any}>
            <Show
                when={s.scrollable}
                fallback={
                    <div class={cn("content non-scrollable", s.contentClassName)}>
                        {renderedMarkdown().element}
                    </div>
                }
            >
                <div class={cn("content", s.contentClassName)} ref={(el) => (s.contentsEl = el)}>
                    <div class="markdown-content-inner">
                        {renderedMarkdown().element}
                    </div>
                </div>
            </Show>
            <Show when={s.showToc() && tocItems().length > 0}>
                <div class="toc mt-1" ref={(el) => (s.tocEl = el)}>
                    <div class="toc-inner">
                        <h4 class="font-bold">{t("markdownToc.title")}</h4>
                        {tocItems().map((item) => (
                            <a
                                class="toc-item"
                                style={{ "--indent-factor": item.depth } as any}
                                onClick={() => s.setFocusedHeading(item.href)}
                            >
                                {item.value}
                            </a>
                        ))}
                    </div>
                </div>
            </Show>
            <Show when={s.showToc() && tocItems().length === 0}>
                <div class="toc mt-1">
                    <div class="toc-inner">
                        <h4 class="font-bold">{t("markdownToc.title")}</h4>
                        <div class="toc-item toc-empty text-secondary" style={{ "--indent-factor": 2 } as any}>
                            {t("markdownToc.empty")}
                        </div>
                    </div>
                </div>
            </Show>
        </div>
    );
};

export { Markdown };
