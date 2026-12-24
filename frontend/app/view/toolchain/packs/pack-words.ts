// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import type { WidgetSignatureInfo } from "@/app/store/rpc-api/widgets";

/** Who made a pack, as far as AgentMux can tell. */
export function packMaker(pack: { signature: WidgetSignatureInfo | null; unknownMaker: boolean }): {
    text: string;
    warning: boolean;
} {
    const sig = pack.signature;
    if (pack.unknownMaker) return { text: t("toolchain.packs.maker.unknown"), warning: true };
    if (!sig || sig.state === "unsigned") return { text: t("toolchain.packs.maker.unsigned"), warning: true };
    const who = { publisher: sig.publisher, key: sig.fingerprint ?? "" };
    if (sig.state === "signed_new") return { text: t("toolchain.packs.maker.first", who), warning: false };
    // Only a first install gets here with another key: an installed pack's update is refused before any question.
    if (sig.state === "key_changed") return { text: t("toolchain.packs.maker.otherKey", who), warning: true };
    return { text: t("toolchain.packs.maker.signed", who), warning: false };
}

/** Whether removing this pack can leave its panes' data for a later install: only when its maker can be told apart. */
export function canKeepData(pack: { signature: WidgetSignatureInfo | null; unknownMaker: boolean }): boolean {
    return !pack.unknownMaker && !!pack.signature && pack.signature.state !== "unsigned";
}
