// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * MemoryContent — a memory's content, read-only or as an editor, filling the
 * bottom region of a `PinnedEditorLayout`. The content half of what was
 * `NativeMemoryHistoryPanel` (the history half is `MemoryHistory`), and the
 * one place the three memory surfaces render their view/edit body.
 * docs/specs/SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.3/§2.4.
 */

import { holdUnsaved } from "@/app/view/editor/unsaved-holders";
import { Show, type JSX } from "solid-js";
import { Markdown } from "@/app/element/markdown";
import { showTextInputContextMenu } from "@/app/store/contextmenu";
import { focusOnOpen } from "@/util/focusutil";
import { TextArea } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";

interface MemoryContentProps {
    /** Saved content; `null` = not loaded (or failed — see `error`). */
    content: string | null;
    loading?: boolean;
    error?: string | null;
    /** When set, render an editor on `draft` instead of the content. */
    editing: boolean;
    /** The draft differs from what is saved: the pane asks before it goes. */
    unsaved?: boolean;
    draft?: string;
    onDraftInput?: (value: string) => void;
    /** "markdown" renders the read-only view as Markdown (Memory);
     *  "plain" as preformatted text (no current caller). */
    view?: "markdown" | "plain";
    placeholder?: string;
    emptyText?: string;
    textareaLabel?: string;
    /** Give the editor the caret when the user switches to editing. */
    autoFocus?: boolean;
}

export function MemoryContent(props: MemoryContentProps): JSX.Element {
    return (
        <div ref={holdUnsaved(() => (props.unsaved ? t("unsaved.memory") : null))} class="memory-content" data-testid="memory-content">
            <Show
                when={props.editing}
                fallback={
                    <>
                        <Show when={props.error}>
                            <div class="memory-content-error">{props.error}</div>
                        </Show>
                        <Show when={props.loading && props.content === null}>
                            <p class="memory-content-status">{t("memoryEditor.content.loading")}</p>
                        </Show>
                        <Show when={props.content !== null}>
                            <Show
                                when={props.content !== ""}
                                fallback={<p class="memory-content-status">{props.emptyText ?? t("memoryEditor.content.empty")}</p>}
                            >
                                <Show
                                    when={props.view !== "plain"}
                                    fallback={<pre class="memory-content-pre">{props.content}</pre>}
                                >
                                    <div class="memory-content-markdown">
                                        <Markdown
                                            text={props.content ?? ""}
                                            scrollable={true}
                                            contentClass="memory-content-markdown-content"
                                        />
                                    </div>
                                </Show>
                            </Show>
                        </Show>
                    </>
                }
            >
                <TextArea variant="plain"
                    class="memory-content-textarea"
                    aria-label={props.textareaLabel ?? t("memoryEditor.content.aria")}
                    value={props.draft ?? ""}
                    onInput={(e) => props.onDraftInput?.(e.currentTarget.value)}
                    onContextMenu={showTextInputContextMenu}
                    placeholder={props.placeholder}
                    spellcheck={false}
                    ref={(el) => {
                        if (props.autoFocus) focusOnOpen(el);
                    }}
                />
            </Show>
        </div>
    );
}
