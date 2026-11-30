// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Sound player — owns the AudioContext, the per-id AudioBuffer cache,
 * and the master GainNode. One instance per renderer (the sound
 * service holds it). Plays via `AudioBufferSourceNode` when an asset
 * is loaded; falls back to the synth tone otherwise.
 *
 * Spec: SPEC_SOUND_NOTIFICATIONS_2026_06_05.md §4.5.
 *
 * Autoplay policy: Chromium blocks new AudioContexts from playing
 * before a user gesture. `prime()` MUST be called from inside a
 * user-gesture event handler (typically the first pointerdown /
 * keydown after app load — wired in `sound-service.ts`).
 */

import { createLimiter, VoiceGate, type VoiceTake } from "./sound-limiter";
import { playSynthFallback, synthLoad } from "./synth-fallback";
import type { SoundDef } from "./sounds";
import { SOUNDS } from "./sounds";
import { DEFAULT_MASTER_VOLUME } from "./sound-defaults";

export class SoundPlayer {
    private ctx: AudioContext | null = null;
    private masterGain: GainNode | null = null;
    private buffers = new Map<string, AudioBuffer>();
    private primed = false;
    private masterGainValue = DEFAULT_MASTER_VOLUME;
    private voices = new VoiceGate();
    /** What the last `play` found: tones sounding and their sum before the limiter, for the log line. */
    lastTake: VoiceTake = { ok: true, voices: 0, peak: 0 };

    /** Whether the AudioContext has been created. */
    isPrimed(): boolean {
        return this.primed;
    }

    /**
     * Direct access to the AudioContext. Returns null before `prime()`
     * has been called. Used by sibling subsystems (e.g. the tool-tones
     * player) to hook into the same context.
     */
    getAudioContext(): AudioContext | null {
        return this.ctx;
    }

    /**
     * Direct access to the master GainNode. Returns null before
     * `prime()` has been called. Used by sibling subsystems to layer
     * additional gain/filter chains below the master volume.
     */
    getMasterGain(): GainNode | null {
        return this.masterGain;
    }

    /**
     * Initialize the AudioContext and preload assets. Idempotent.
     * Under Chromium's autoplay policy a context made before a user
     * gesture starts suspended; `resume()` after a gesture lets it run.
     * The constructor opens the machine's audio device and blocks the
     * page while it does (open-when-idle.ts).
     */
    async prime(): Promise<void> {
        if (this.primed) return;
        const Ctor =
            (window as unknown as { AudioContext?: typeof AudioContext })
                .AudioContext ??
            (window as unknown as { webkitAudioContext?: typeof AudioContext })
                .webkitAudioContext;
        if (!Ctor) {
            console.warn("[sound] AudioContext unavailable — sound disabled");
            return;
        }
        this.ctx = new Ctor();
        this.masterGain = this.ctx.createGain();
        this.masterGain.gain.value = this.masterGainValue;
        // Everything sounds through the master gain and then the limiter: a sum of tones cannot clip the output.
        const limiter = createLimiter(this.ctx);
        this.masterGain.connect(limiter);
        limiter.connect(this.ctx.destination);
        this.primed = true;
        await Promise.all(
            Object.values(SOUNDS)
                .filter((s): s is SoundDef & { asset: string } => !!s.asset)
                .map((s) => this.loadAsset(s.asset)),
        );
    }

    /** Test helper (never call from production): forget the context so the next `prime()` opens a new one. */
    __reset(): void {
        this.ctx = null;
        this.masterGain = null;
        this.buffers.clear();
        this.voices.reset();
        this.primed = false;
    }

    setMasterGain(value: number): void {
        const clamped = Math.max(0, Math.min(1, value));
        this.masterGainValue = clamped;
        if (this.masterGain) this.masterGain.gain.value = clamped;
    }

    /**
     * Play the given sound definition through the master bus.
     * No-op if the player is not yet primed. Picks the buffer path
     * when the asset is loaded; otherwise routes to the synth fallback.
     *
     * Returns the context time the sound was scheduled at, or null when
     * nothing played (not primed). The activity flash times itself from it.
     */
    play(def: SoundDef, gain = 1): number | null {
        const ctx = this.ctx;
        const out = this.masterGain;
        if (!ctx || !out) return null;
        if (ctx.state === "suspended") {
            // A best-effort resume — the autoplay-prime path should
            // have settled this already; if the context was suspended
            // by an OS interruption (e.g. screen lock), resume now.
            void ctx.resume().catch(() => {
                /* ignore — we'll just synth-fallback */
            });
        }
        const buf = def.asset ? this.buffers.get(def.asset) : undefined;
        const per = Math.max(0, Math.min(1, gain));
        // The gate's clock is the context's, not the page's: a suspended context (opened before the first gesture, or
        // stopped by the OS) holds the tones it was given and starts them together when it runs again, so they count
        // as sounding for as long as the context's time stands still.
        const load = buf ? { lengthMs: buf.duration * 1000, peak: 1 } : synthLoad(def.category);
        const take = this.voices.take(ctx.currentTime * 1000, load.lengthMs, load.peak * per * this.masterGainValue);
        this.lastTake = take;
        if (!take.ok) return null;
        if (buf) {
            const src = ctx.createBufferSource();
            src.buffer = buf;
            const perPlay = ctx.createGain();
            perPlay.gain.value = Math.max(0, Math.min(1, gain));
            src.connect(perPlay).connect(out);
            const startAt = ctx.currentTime;
            src.start(startAt);
            return startAt;
        }
        return playSynthFallback(ctx, out, def.category, gain);
    }

    private async loadAsset(asset: string): Promise<void> {
        if (!this.ctx) return;
        try {
            const resp = await fetch(`/${asset}`);
            if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
            const bytes = await resp.arrayBuffer();
            const buf = await this.ctx.decodeAudioData(bytes);
            this.buffers.set(asset, buf);
        } catch (e) {
            console.warn(`[sound] failed to load ${asset}; using synth fallback`, e);
        }
    }
}
