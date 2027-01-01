# Acknowledgements

AgentMux builds on the work of many open-source projects and the people who
maintain them. Thank you.

## Origin

AgentMux is a fork of **Wave Terminal**, originally developed by
**Command Line Inc.**, licensed under the Apache License 2.0.

- Upstream: https://github.com/wavetermdev/waveterm
- See also: [NOTICE](./NOTICE)

## Key Third-Party Software

The shipped binaries include or link against, among others:

**Runtime & UI**

- Chromium Embedded Framework (CEF) — BSD-3-Clause
- xterm.js — MIT
- CodeMirror 6 — MIT
- SolidJS — MIT
- ELK layout engine (elkjs 0.12.2, unmodified) — EPL-2.0 option. Source: https://github.com/kieler/elkjs; full licence text in `THIRD_PARTY_NOTICES.txt`
- unbash — ISC, Copyright (c) Lars Kappert (parses a Bash command so the agent pane can lay it out for reading)
- [Font Awesome Free](https://fontawesome.com) 6.7.2 — icons CC BY 4.0, fonts
  SIL OFL 1.1, CSS MIT. Copyright Fonticons, Inc. Shipped as web fonts in
  [`public/fontawesome/`](public/fontawesome) (licence: [`public/fontawesome/LICENSE.txt`](public/fontawesome/LICENSE.txt)). The
  `custom-icons` font there holds Wave Terminal's own glyphs (Apache 2.0).
- Fonts: Hack Nerd Font Mono (Hack: MIT and Bitstream Vera licence; Nerd
  Fonts: OFL 1.1 and MIT), Inter (SIL OFL 1.1), and DejaVu Sans Mono glyphs in
  the launcher's splash screen (Bitstream Vera licence)
- Windows packages also include jq (MIT, with Oniguruma, BSD-2-Clause) and
  ripgrep (MIT or Unlicense)

**Look and palettes**

- [Omarchy](https://omarchy.org) — MIT, Copyright (c) David Heinemeier Hansson. AgentMux's default look (its styles and concept) is inspired by and adapted from Omarchy, and its 24 colour palettes are Omarchy's themes (omacom/omarchy, commit 2898423976d5), used under the MIT licence; the notice is in [`licenses/bundled/omarchy-themes.txt`](licenses/bundled/omarchy-themes.txt) and in `THIRD_PARTY_NOTICES.txt`. The palettes inside Omarchy's themes come from other projects (Catppuccin, Tokyo Night, Gruvbox, Nord, Rose Pine, Kanagawa, Everforest, Flexoki and others) under their own licences. AgentMux is not affiliated with or endorsed by Omarchy. The Omarchy look's type is JetBrains Mono NL, the no-ligatures build (JetBrains Mono, SIL OFL 1.1, Copyright 2020 The JetBrains Mono Project Authors), bundled in `public/fonts/` with its licence in [`licenses/bundled/fonts-jetbrains-mono-nl.txt`](licenses/bundled/fonts-jetbrains-mono-nl.txt).

**Rust backend**

- Tokio, Axum, SQLx, portable-pty, serde, tracing, and many others — see
  [`Cargo.toml`](Cargo.toml) and [`Cargo.lock`](Cargo.lock)

**Build & test**

- Vite, Vitest, Prettier, ESLint, Stylelint — MIT / various permissive
- [Task](https://taskfile.dev) — MIT

Every AgentMux package carries the full list, with each component's licence
text, in `THIRD_PARTY_NOTICES.txt` in the app's `frontend/licenses/` folder,
next to AgentMux's own `LICENSE.txt` and `NOTICE.txt`. The build generates it
([`scripts/third-party-notices.mjs`](scripts/third-party-notices.mjs)) from what it actually ships: the
JavaScript packages in the bundle, the Rust crates in the programs, and the
fonts and tools in [`licenses/bundled/`](licenses/bundled). A production build writes it to
`dist/frontend/licenses/`.

## License Compliance

If you redistribute AgentMux, you must comply with the Apache License 2.0
(see [LICENSE](./LICENSE)), preserve [NOTICE](./NOTICE), and keep the
third-party notices described above with every copy.

## Reporting Attribution Issues

If your work is included here without proper attribution, please email
**legal@agentmux.ai** and we will fix it promptly.
