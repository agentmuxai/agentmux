// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import clsx from "clsx";
import { createSignal, JSX, onCleanup } from "solid-js";
import "./copybutton.scss";
import { DeclIconButton } from "@/app/element/ui/DeclIconButton";
import { t } from "@/app/i18n/i18n";

type CopyButtonProps = {
    title: string;
    className?: string;
    onClick: (e: MouseEvent) => void | Promise<void>;
};

const CopyButton = ({ title, className, onClick }: CopyButtonProps): JSX.Element => {
    const [isCopied, setIsCopied] = createSignal(false);
    // Why the last copy failed, while the button says so.
    const [failed, setFailed] = createSignal<string | null>(null);
    const [isPending, setIsPending] = createSignal(false);
    let timeoutRef: ReturnType<typeof setTimeout> | null = null;

    const handleOnClick = async (e: MouseEvent) => {
        if (isCopied() || isPending()) {
            return;
        }
        if (timeoutRef) {
            clearTimeout(timeoutRef);
            timeoutRef = null;
        }
        // Locks out re-entrant clicks for the duration of the (async) write —
        // without this, rapid clicks fire concurrent writes whose completion
        // order isn't guaranteed, letting an older attempt clobber a newer
        // one's success/error state.
        setIsPending(true);

        try {
            await onClick?.(e);
            setFailed(null);
            setIsCopied(true);
        } catch (err) {
            console.error("copy failed:", err);
            setIsCopied(false);
            setFailed(err instanceof Error ? err.message : String(err));
        } finally {
            setIsPending(false);
        }

        timeoutRef = setTimeout(() => {
            setIsCopied(false);
            setFailed(null);
            timeoutRef = null;
        }, 2000);
    };

    onCleanup(() => {
        if (timeoutRef) {
            clearTimeout(timeoutRef);
        }
    });

    return (
        <DeclIconButton
            decl={{
                elemtype: "iconbutton",
                icon: isCopied() ? "check" : failed() !== null ? "triangle-exclamation" : "copy",
                title: failed() !== null ? t("copyButton.failed", { reason: failed()! }) : title,
                className: clsx("copy-button", { copied: isCopied(), error: failed() !== null }),
                disabled: isPending(),
                click: handleOnClick,
            }}
            className={className}
        />
    );
};

export { CopyButton };
