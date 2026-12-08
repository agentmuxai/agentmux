// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The parts of the Whisper voice engine (whisperVoiceEngine.ts) that decide things, kept free of the microphone, the
 * network and the DOM so each is tested on its own:
 *
 * - [`vadStep`]: when to cut the audio into a chunk and send it while the person is still talking, and the voice gate that
 *   keeps a television in the next room from becoming text;
 * - [`createOrdered`]: chunks are uploaded at once and their text is applied in the order they were spoken, however the
 *   answers arrive, so no words are lost, doubled or scrambled at a chunk boundary;
 * - [`createDictationClock`]: the one `[perf] voice` line per dictation.
 */

/** Below this a frame counts as quiet (a speech already begun goes on above it). */
export const SILENCE_RMS = 0.012;
/**
 * The voice gate's loudness floor: a chunk counts as speech only after frames at least this loud. Someone at the mic is
 * well above it; a television or a conversation across the room, even with the mic's own gain, mostly is not.
 */
export const SPEECH_START_RMS = 0.03;
/** How many loud frames make speech. One: the floor is the gate, and a blip shorter than MIN_SEGMENT_MS is dropped. */
export const MIN_VOICED_FRAMES = 1;
/** A pause this long ends a chunk. */
export const SILENCE_MS = 600;
/** A chunk this old is sent at the next short pause, so only the last one waits after the person stops. */
export const SOFT_SEGMENT_MS = 6_000;
/** The short pause that ends a chunk that is past `SOFT_SEGMENT_MS`. */
export const SOFT_PAUSE_MS = 250;
/** No chunk is longer than this, pause or not. */
export const MAX_SEGMENT_MS = 12_000;
/** A chunk shorter than this is dropped: a blip with no real speech. */
export const MIN_SEGMENT_MS = 350;

/** What the cut decision keeps between frames. */
export interface VadState {
    /** The voice gate has passed: this chunk holds speech. */
    sawSpeech: boolean;
    /** Loud frames in a row so far. */
    voiced: number;
    /** When the quiet began after speech, 0 when it has not. */
    silenceStart: number;
    segmentStart: number;
}

export function newVad(now: number): VadState {
    return { sawSpeech: false, voiced: 0, silenceStart: 0, segmentStart: now };
}

/** Starts the next chunk. */
export function resetVad(v: VadState, now: number): void {
    v.sawSpeech = false;
    v.voiced = 0;
    v.silenceStart = 0;
    v.segmentStart = now;
}

/** One frame of level `rms` at `now`: whether the audio so far should be cut and sent. */
export function vadStep(v: VadState, rms: number, now: number): boolean {
    if (rms >= SPEECH_START_RMS) {
        v.voiced++;
        if (v.voiced >= MIN_VOICED_FRAMES) v.sawSpeech = true;
        v.silenceStart = 0;
    } else if (rms >= SILENCE_RMS) {
        // Between the floor and the gate: it carries speech already begun on, and never begins one.
        if (v.sawSpeech) v.silenceStart = 0;
        else v.voiced = 0;
    } else {
        v.voiced = 0;
        if (v.sawSpeech) {
            if (v.silenceStart === 0) v.silenceStart = now;
            const quiet = now - v.silenceStart;
            if (quiet >= SILENCE_MS) return true;
            if (now - v.segmentStart >= SOFT_SEGMENT_MS && quiet >= SOFT_PAUSE_MS) return true;
        }
    }
    // The hard cap fires with no speech too, so a buffer cannot grow without bound under steady low noise: a cut with
    // no speech discards the chunk.
    return now - v.segmentStart >= MAX_SEGMENT_MS;
}

/** Whether a chunk that was cut is worth sending: it held speech and was long enough. */
export function worthSending(v: VadState, now: number): boolean {
    return v.sawSpeech && now - v.segmentStart >= MIN_SEGMENT_MS;
}

/**
 * Chunks go to the engine at once, and their text is handed on one at a time in the order they were submitted: a later
 * chunk that is answered first waits for the earlier one, and a chunk that failed (`null`) is passed over, not waited for
 * forever. `submit` returns when this chunk's turn has been taken.
 */
export function createOrdered(): { submit: (work: Promise<string | null>, apply: (text: string) => void) => Promise<void> } {
    let tail: Promise<void> = Promise.resolve();
    return {
        submit(work, apply) {
            const answer = work.then(
                (text) => text,
                () => null
            );
            tail = tail.then(() => answer).then((text) => {
                try {
                    if (text) apply(text);
                } catch {
                    // A pane that throws while its text is applied must not keep the chunks after it from being applied.
                }
            });
            return tail;
        },
    };
}

/** The phrase that sends when it ends a dictation, unless the person changed it or turned it off. */
export const DEFAULT_SEND_PHRASE = "send it";

/**
 * The send phrase (default "send it") at the end of what was said is a command, not words, when it stands as a
 * sentence of its own: the whole chunk, or after a full stop, question mark or exclamation mark. "Tell it to send it"
 * keeps its words. Case and the punctuation after it do not matter. A blank phrase never sends.
 */
export function splitSendIt(text: string, phrase: string = DEFAULT_SEND_PHRASE): { text: string; send: boolean } {
    const words = phrase.trim().replace(/[.!?]+$/, "").split(/\s+/).filter(Boolean);
    if (words.length === 0) return { text, send: false };
    const spoken = words.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("\\s+");
    const t = text.trim();
    const m = new RegExp(`(^|[.!?]['")\\]]*\\s+)${spoken}\\s*[.!?]*$`, "i").exec(t);
    if (!m) return { text, send: false };
    return { text: t.slice(0, m.index + m[1].trimEnd().length), send: true };
}

/** Joins what chunks said into the composer's text: one space between, none doubled. */
export function joinText(before: string, next: string): string {
    const a = before.trimEnd();
    const b = next.trim();
    if (!a) return b;
    if (!b) return a;
    return `${a} ${b}`;
}

/**
 * Times one dictation: from the stop click to the text of its last chunk in the composer. One chunk at a time is
 * followed through the steps; the totals are of all the chunks.
 */
export interface DictationClock {
    /** A chunk was cut and its audio is encoded: `audioMs` of speech in `bytes`. */
    chunkReady(now: number, audioMs: number, bytes: number): number;
    /** The chunk's answer arrived; `engineMs` is what the server says the engine took, when it says. */
    chunkAnswered(id: number, now: number, engineMs?: number): void;
    /** The chunk's text is in the composer (or it said nothing). */
    chunkApplied(id: number, now: number): void;
    /** The stop click. */
    stopped(now: number): void;
    /** The line, once the dictation has stopped and every chunk is settled; otherwise null. Returned once. */
    line(): string | null;
}

interface ChunkTimes {
    ready: number;
    answered: number;
    applied: number;
    engineMs?: number;
}

export function createDictationClock(): DictationClock {
    const chunks: ChunkTimes[] = [];
    let audioMs = 0;
    let bytes = 0;
    let stopAt = 0;
    let said = false;
    return {
        chunkReady(now, ms, size) {
            audioMs += ms;
            bytes += size;
            chunks.push({ ready: now, answered: 0, applied: 0 });
            return chunks.length - 1;
        },
        chunkAnswered(id, now, engineMs) {
            const c = chunks[id];
            if (c) {
                c.answered = now;
                c.engineMs = engineMs;
            }
        },
        chunkApplied(id, now) {
            const c = chunks[id];
            if (c) c.applied = now;
        },
        stopped(now) {
            stopAt = now;
        },
        line() {
            if (said || stopAt === 0 || chunks.length === 0 || chunks.some((c) => c.applied === 0)) return null;
            said = true;
            const last = chunks.reduce((a, c) => (c.applied > a.applied ? c : a));
            // A chunk that was cut before the stop click was applied before it, or while it was being waited for.
            const wait = Math.max(0, last.applied - stopAt);
            const stopToReady = Math.max(0, last.ready - stopAt);
            const post = Math.max(0, last.answered - last.ready);
            const apply = Math.max(0, last.applied - last.answered);
            const engine = last.engineMs === undefined ? "" : ` engine=${Math.round(last.engineMs)}ms`;
            return (
                `[perf] voice chunks=${chunks.length} audio=${(audioMs / 1000).toFixed(1)}s bytes=${bytes} ` +
                `stop-to-text=${Math.round(wait)}ms (encode=${Math.round(stopToReady)}ms post=${Math.round(post)}ms${engine} apply=${Math.round(apply)}ms)`
            );
        },
    };
}
