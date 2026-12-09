// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The line above the composer that says voice input is not set up, shown when this pane's mic was asked
 * for and the transcription engine has nothing to transcribe with (`VoiceSession.notSetUp`). The mic does
 * not record in that case, so without the line a click on it did nothing a person could read. It stays
 * until it is dismissed or the mic next records. It names the setting that fixes it as a link, and its button opens
 * the same place: the engine, or the switch when voice input is off (deep links R17, R26).
 */
import { Show, type JSX } from "solid-js";
import { Button, Notice } from "@/app/element/ui";
import { getVoiceSession, type VoiceSetupGap } from "@/app/hook/useVoiceInput";
import { placeText } from "@/app/deeplinks/place-markup";
import { PlaceText } from "@/app/element/PlaceLink";
import { t } from "@/app/i18n/i18n";
import { openDestination } from "@/app/deeplinks/open";

/** The setting that fixes each gap: the switch when voice input is off, else the engine. */
const ENGINE = "agentmux://settings/recording#recording.engine";
const SWITCH = "agentmux://settings/recording#recording.enable_voice_input";

/** A failure that settings cannot fix: the notice says it and offers no settings link. */
export function voiceFailureIsTransient(gap: Pick<VoiceSetupGap, "missing">): boolean {
    return gap.missing === "groq-rate-limited" || gap.missing === "groq-unavailable" || gap.missing === "groq-network";
}

/** The notice's title: what happened, when it is not simply that voice input needs setting up. */
export function voiceSetupTitle(gap: Pick<VoiceSetupGap, "missing">): string {
    if (gap.missing === "off") return t("voice.setupNotice.offTitle");
    if (gap.missing === "groq-key-refused") return "Voice input: Groq refused the key";
    if (voiceFailureIsTransient(gap)) return "Voice input could not transcribe";
    return t("voice.notSetUp.title");
}

/** What is missing, in the person's words. srv's own sentence names settings keys, which only help in a file. */
export function voiceSetupText(gap: Pick<VoiceSetupGap, "missing">): string {
    switch (gap.missing) {
        case "groq-key-refused":
            return "Groq refused the key, so nothing was transcribed. Choose a valid key.";
        case "groq-rate-limited":
            return "Groq is limiting requests right now, so nothing was transcribed. Try again in a minute.";
        case "groq-unavailable":
            return "Groq is not answering right now, so nothing was transcribed. Try again shortly.";
        case "groq-network":
            return "Groq could not be reached, so nothing was transcribed. Check the network connection.";
        case "whisper-cli":
            return "Local Whisper is chosen but its program isn't set: give the path to whisper-cli, or add a Groq key.";
        case "whisper-model":
            return "Local Whisper is chosen but its model file wasn't found: pick a model, or add a Groq key.";
        case "off":
            return placeText("voice.setupNotice.off");
        default:
            return "It needs a transcription engine: add a Groq key, or choose local Whisper.";
    }
}

export function VoiceSetupNotice(props: { blockId: string }): JSX.Element {
    const voice = getVoiceSession();
    const gap = () => {
        const g = voice.notSetUp?.();
        return g && g.blockId === props.blockId ? g : undefined;
    };
    const dismiss = () => {
        voice.notSetUp?._set(null);
        // The mic goes back to its plain look: the next click asks again.
        if (voice.lastError() === "not-configured") voice.lastError._set(null);
    };
    return (
        <Show when={gap()}>
            {(g) => (
                <Notice
                    tone="warning"
                    icon="microphone-slash"
                    class="agent-voice-setup-notice"
                    title={voiceSetupTitle(g())}
                    actions={
                        <Show when={!voiceFailureIsTransient(g())}>
                            <Button
                                tone="accent"
                                onClick={() => void openDestination(g().missing === "off" ? SWITCH : ENGINE, { source: { kind: "person", via: "notice" } })}
                            >
                                {t("voiceSetupNotice.openSettings")}
                            </Button>
                        </Show>
                    }
                    onDismiss={dismiss}
                >
                    {g().missing === "off" ? (
                        <PlaceText k="voice.setupNotice.off" via="notice" />
                    ) : voiceFailureIsTransient(g()) ? (
                        voiceSetupText(g())
                    ) : (
                        <>
                            {voiceSetupText(g())} <PlaceText k="voice.notSetUp.where" via="notice" />
                        </>
                    )}
                </Notice>
            )}
        </Show>
    );
}
