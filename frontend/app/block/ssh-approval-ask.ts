// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** An SSH question as the host gives it, and the answer a panel sends back. */

export type SshApprovalKind = "consent" | "secret" | "yesno" | "info";

export type SshApprovalMeta = {
    approvalId: string;
    kind: SshApprovalKind;
    title: string;
    message: string;
    checkbox: string;
    okLabel: string;
    cancelLabel: string;
    /** The OK answer destroys something (Remove, End Session): danger tone. */
    destructive: boolean;
};

const KINDS: SshApprovalKind[] = ["consent", "secret", "yesno", "info"];

/** What a panel sends: the secret only with OK, and the box as the user
 *  left it, whichever button. Each question decides what a ticked box means
 *  with its answer: Not now with "Don't ask again" ticked is Never for the
 *  helper's install, and agent access reads it only with Allow. */
export function sshApprovalAnswer(
    kind: SshApprovalKind,
    approve: boolean,
    secret: string,
    checked: boolean,
): { approve: boolean; text: string; checkbox: boolean } {
    return { approve, text: approve && kind === "secret" ? secret : "", checkbox: checked };
}

export function parseSshApprovalMeta(raw: string | null): SshApprovalMeta | null {
    if (!raw) return null;
    try {
        const p = JSON.parse(raw);
        if (typeof p?.approval_id !== "string" || !p.approval_id) return null;
        const str = (v: unknown, fallback: string) => (typeof v === "string" && v ? v : fallback);
        const kind: SshApprovalKind = KINDS.includes(p.kind) ? p.kind : "yesno";
        return {
            approvalId: p.approval_id,
            kind,
            title: str(p.title, "SSH"),
            message: str(p.message, ""),
            checkbox: typeof p.checkbox === "string" ? p.checkbox : "",
            okLabel: str(p.ok_label, kind === "consent" ? "Allow" : kind === "yesno" ? "Yes" : "OK"),
            cancelLabel: str(p.cancel_label, kind === "consent" ? "Deny" : kind === "yesno" ? "No" : "Cancel"),
            destructive: p.destructive === true,
        };
    } catch {
        return null;
    }
}
