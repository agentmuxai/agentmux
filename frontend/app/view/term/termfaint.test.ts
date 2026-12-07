// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { Terminal } from "@xterm/xterm";
import { describe, expect, it } from "vitest";
import { faintColour, installFaintAsColour, paletteColour, parseCssColour, setFaintBackground } from "./termfaint";

const THEME = {
    foreground: "#000000",
    background: "#00000000", // what the pane passes: the real background is given to setFaintBackground
    red: "#ff0000",
    brightBlack: "#555555",
};

function makeTerminal(): Terminal {
    const terminal = new Terminal({ allowProposedApi: true, cols: 40, rows: 4, theme: THEME });
    setFaintBackground(terminal, "#ffffff");
    expect(installFaintAsColour(terminal)).toBe(true);
    return terminal;
}

const write = (terminal: Terminal, data: string) => new Promise<void>((resolve) => terminal.write(data, resolve));

/** The first cell of the first row, as the renderer is given it. */
function cellAt(terminal: Terminal, x: number) {
    const cell = terminal.buffer.active.getLine(0)?.getCell(x);
    if (!cell) throw new Error("no cell");
    return {
        char: cell.getChars(),
        dim: !!cell.isDim(),
        bold: !!cell.isBold(),
        rgb: cell.isFgRGB() ? cell.getFgColor().toString(16).padStart(6, "0") : null,
        mode: cell.isFgDefault() ? "default" : cell.isFgRGB() ? "rgb" : "palette",
        palette: cell.isFgPalette() ? cell.getFgColor() : null,
    };
}

describe("faint colour maths", () => {
    it("reads the colours a theme is written in", () => {
        expect(parseCssColour("#fff")).toEqual([255, 255, 255]);
        expect(parseCssColour("#102030")).toEqual([16, 32, 48]);
        expect(parseCssColour("#10203040")).toEqual([16, 32, 48]);
        expect(parseCssColour("rgb(1, 2, 3)")).toEqual([1, 2, 3]);
        expect(parseCssColour("rgba(1 2 3 / 50%)")).toEqual([1, 2, 3]);
        expect(parseCssColour("")).toBeNull();
        expect(parseCssColour("red")).toBeNull();
    });

    it("finds a palette colour: the theme's first 16, then xterm's cube and grey ramp", () => {
        expect(paletteColour(1, { red: "#ff0000" })).toEqual([255, 0, 0]);
        expect(paletteColour(8, { brightBlack: "#555555" })).toEqual([85, 85, 85]);
        expect(paletteColour(16, {})).toEqual([0, 0, 0]);
        expect(paletteColour(196, {})).toEqual([255, 0, 0]);
        expect(paletteColour(231, {})).toEqual([255, 255, 255]);
        expect(paletteColour(232, {})).toEqual([8, 8, 8]);
        expect(paletteColour(255, {})).toEqual([238, 238, 238]);
        expect(paletteColour(300, {})).toBeNull();
        expect(paletteColour(2, {})).toBeNull(); // the theme doesn't name it
    });

    it("keeps half of the text colour over the background", () => {
        expect(faintColour([0, 0, 0], [255, 255, 255])).toEqual([128, 128, 128]);
        expect(faintColour([255, 255, 255], [0, 0, 0])).toEqual([128, 128, 128]);
        expect(faintColour([200, 100, 0], [0, 100, 200])).toEqual([100, 100, 100]);
    });
});

describe("faint text in a terminal", () => {
    it("is what makes the difference: without it xterm keeps the faint flag the renderer paints on a band", async () => {
        const t = new Terminal({ allowProposedApi: true, cols: 10, rows: 2, theme: THEME });
        await write(t, "[2mb");
        expect(cellAt(t, 0)).toMatchObject({ char: "b", dim: true, mode: "default" });
    });

    it("shows faint default-colour text as a grey of its own and no faint flag", async () => {
        const t = makeTerminal();
        await write(t, "a\x1b[2mb\x1b[22mc");
        expect(cellAt(t, 0)).toMatchObject({ char: "a", dim: false, mode: "default" });
        expect(cellAt(t, 1)).toMatchObject({ char: "b", dim: false, rgb: "808080" });
        // 22 puts the program's own colour back: the default one, not our grey.
        expect(cellAt(t, 2)).toMatchObject({ char: "c", dim: false, mode: "default" });
    });

    it("ends faint with a reset or the default colour, and starts it again", async () => {
        const t = makeTerminal();
        await write(t, "\x1b[2mx\x1b[0my\x1b[2mz\x1b[39mw");
        expect(cellAt(t, 0)).toMatchObject({ rgb: "808080" });
        expect(cellAt(t, 1)).toMatchObject({ char: "y", dim: false, mode: "default" });
        expect(cellAt(t, 2)).toMatchObject({ rgb: "808080" });
        // 39 while faint is on: the colour is the default again, faint still on, so grey again.
        expect(cellAt(t, 3)).toMatchObject({ char: "w", dim: false, rgb: "808080" });
    });

    it("mixes the program's colour with the background when the colour is a palette or a truecolor", async () => {
        const t = makeTerminal();
        await write(t, "\x1b[31;2mr\x1b[22mR\x1b[2;38;2;0;100;200mT\x1b[0m");
        expect(cellAt(t, 0)).toMatchObject({ char: "r", dim: false, rgb: "ff8080" });
        // Back to normal intensity: the program's palette red is still the colour.
        expect(cellAt(t, 1)).toMatchObject({ char: "R", dim: false, palette: 1 });
        expect(cellAt(t, 2)).toMatchObject({ char: "T", dim: false, rgb: "80b2e4" });
    });

    it("a colour set while faint is on is shown faint, and faint off shows the program's last colour", async () => {
        const t = makeTerminal();
        await write(t, "\x1b[2m\x1b[31ma\x1b[22mb");
        expect(cellAt(t, 0)).toMatchObject({ rgb: "ff8080" });
        expect(cellAt(t, 1)).toMatchObject({ char: "b", dim: false, palette: 1 });
    });

    it("leaves bold and inverse faint text to the renderer, which has no colour of ours to show", async () => {
        const t = makeTerminal();
        await write(t, "\x1b[1;2mB\x1b[0m\x1b[2;7mI\x1b[0m");
        expect(cellAt(t, 0)).toMatchObject({ char: "B", dim: true, bold: true });
        expect(cellAt(t, 1)).toMatchObject({ char: "I", dim: true });
    });

    it("uses a background guessed from the text colour when it hasn't been told one", async () => {
        const light = new Terminal({ allowProposedApi: true, cols: 10, rows: 2, theme: { foreground: "#ffffff" } });
        expect(installFaintAsColour(light)).toBe(true);
        await write(light, "\x1b[2mx");
        // white text, so a dark background: half way to black
        expect(cellAt(light, 0)).toMatchObject({ rgb: "808080" });
    });

    it("does not touch a terminal whose input handler is not the one it knows", () => {
        const t = new Terminal({ allowProposedApi: true, cols: 10, rows: 2 });
        (t as unknown as { _core: unknown })._core = {};
        expect(installFaintAsColour(t)).toBe(false);
    });
});
