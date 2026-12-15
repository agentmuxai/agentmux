# Building the Patched libcef.so for AgentMux

**Audience:** AgentMux maintainers building a Linux release binary that needs left-click window drag (and, eventually, transparency).
**Time:** First build ~3-6 hours wall-clock on a 32-core box (CPU-bound chromium compile).
**Disk:** ~99 GB chromium working tree + ~8 GB build output.
**Output:** A `libcef.so` (~613 MB stripped) with two AgentMux-specific patches that aren't in upstream CEF or its prebuilt binary distribution.

---

## What this libcef contains that upstream's doesn't

1. **`CefWindow::BeginWindowDrag()`** — appended to the `_cef_window_t` C struct, called via raw FFI by `crates/cef/src/ui_tasks.rs::StartWindowDragTask` to dispatch `xdg_toplevel.move` (Wayland) / `_NET_WM_MOVERESIZE` (X11/XWayland) on the user's left-click drag of the title-bar area.
2. **Right-click passthrough on HTCAPTION** — lets right-clicks on the drag region reach the renderer (for the pane-header context menu).
3. **Transparency broadening** — deferred `SetBackgroundOpaque(false)` + WebContents transparency cascade. Foundation for Wayland window transparency. Root cause identified (views::SolidBackground / kColorPrimaryBackground); fix in progress.

Patches live in the AgentMux fork of CEF:
- **Repo:** https://github.com/agentmuxai/cef (canonical) / https://github.com/a5af/cef (personal fork, kept in sync)
- **Branch:** `7778` — the **integration** branch for the milestone. Never build
  from a feature branch such as `agentmux/7778-drag-rightclick-and-transparency`:
  it may look newer and still be missing part of the carry-set. Verify with §5 of
  [CEF_FORK_MAINTENANCE.md](./CEF_FORK_MAINTENANCE.md) (expect **21 `OK`**) first.
- **Base:** Chromium 148 (CEF branch 7778)
- **HEAD:** do not hard-code one here. This previously pinned `c87bca497`, a
  commit on the now-dead feature branch, which contradicts the branch above.
  Capture the SHA at build time (`git rev-parse --short HEAD`) and record it in
  the release notes — see CEF_FORK_MAINTENANCE.md §8 (P1).
- **Rust binding:** `agentmuxai/cef-rs@agentmux/148-begin-window-drag` — adds `begin_window_drag` field to `_cef_window_t` in the linux_x86_64 binding (the org fork; the 152 branch the workspace pins today is `agentmux/fix-links-collision-152` on the same repo — see `SPEC_CEF_RS_BINDING_FORK_UNDER_ORG_2026_09_22.md`)
- **Workspace patch in `Cargo.toml`:** `[patch.crates-io] cef-dll-sys = { git = "…agentmuxai/cef-rs", rev = "<pinned rev>" }` — read the rev from the root `Cargo.toml`, not from here

> **Annotation history:** `BeginWindowDrag` was annotated `added=14600` on the old CEF 146 branch, then briefly changed to `added=NEXT` during the 148 port (this caused a CppToC type-tag mismatch making all drags silently no-op), then corrected to `added=14800`. The current branch has the correct `added=14800` annotation.

---

## Prerequisites

- Linux x86-64 host (Ubuntu 22.04+ tested).
- ≥ 32 GB RAM. Build peak hits ~25 GB at `-j 12 -l 16`. Lower job counts work but slower.
- ≥ 120 GB free disk.
- `python3`, `git`, `clang`, GCC. The chromium `build/install-build-deps.sh` will list anything missing.
- `systemd-run` available (default on systemd distros).

---

## Build steps

### 1. Initial setup

```bash
mkdir -p ~/cef-build
cd ~/cef-build

# Get the chromium depot_tools
git clone https://chromium.googlesource.com/chromium/tools/depot_tools.git
export PATH="$PWD/depot_tools:$PATH"

# Get the CEF automate-git script
mkdir -p chromium_git
cd chromium_git
wget https://bitbucket.org/chromiumembedded/cef/raw/master/tools/automate/automate-git.py

# First sync (downloads chromium ~99 GB, takes hours)
python3 automate-git.py \
  --download-dir=$(pwd) \
  --branch=7778 \
  --no-distrib \
  --no-build
```

### 2. Switch to the AgentMux fork

> **Build from the integration branch, never a feature branch.**
> [`docs/cef-build/CEF_FORK_MAINTENANCE.md`](CEF_FORK_MAINTENANCE.md) §4 (R3). A feature branch may look
> newer and still be missing part of the carry-set — that is exactly how the
> 2026-07 transparency gap happened. Run §5 of that doc against this checkout
> before building; it must report **21 `OK`**. If it does not, the integration
> branch is incomplete and must be fixed first — do not build around it.

```bash
cd ~/cef-build/chromium_git/cef
git remote add agentmuxai https://github.com/agentmuxai/cef.git
git fetch agentmuxai --prune
git checkout agentmuxai/7778   # integration branch for the milestone

# Mirror to the chromium-side cef checkout
rsync -a --delete --exclude=.git ~/cef-build/chromium_git/cef/ ~/cef-build/chromium_git/chromium/src/cef/
```

### 3. Apply CEF patches to chromium

```bash
cd ~/cef-build/chromium_git/chromium/src
# Reset to clean state — patcher is NOT idempotent; double-apply produces .rej files
git reset --hard HEAD
find . -name '*.rej' -delete
# Now apply.
# patcher.py takes NO arguments in its normal mode — it reads
# cef/patch/patch.cfg itself, and accepts ONLY --patch-file / --patch-dir
# (verified against tools/patcher.py's own OptionParser). Passing --root-dir
# makes it fail, and a wrapper script swallowed exactly that as a non-fatal
# WARN and continued with ZERO of 112 patches applied, nearly shipping an
# unpatched macOS framework. Run from inside cef/ with no args:
( cd cef && python3 tools/patcher.py )

# Verify it actually did something. A CLEAN tree here means zero patches
# applied — that is the silent-failure signature, not success.
git status --porcelain | head -5
```

If you see "class member cannot be redeclared" compile errors later, the patcher likely double-applied — repeat the reset and re-run.

### 4. Configure the build

The canonical GN args are version-controlled at **[`scripts/cef-build/args.gn`](../../scripts/cef-build/args.gn)** in
the agentmux repo — the exact configuration that built the shipped v0.45.0 libcef.
Use the configure script: it regenerates the gitignored C-API wrappers (gotcha #1
below), installs those args into the build tree, and runs `gn gen`:

```bash
# Run from your agentmux repo checkout. Defaults to ~/cef-build/chromium_git/chromium/src;
# set AGENTMUX_CEF_SRC=/path/to/chromium/src if your tree is elsewhere.
bash scripts/cef-build/configure-cef-build.sh
```

Equivalent manual steps, if you'd rather drive `gn` yourself:

```bash
cd ~/cef-build/chromium_git/chromium/src
( cd cef && python3 tools/translator.py --root-dir . )           # regen wrappers FIRST
cp /path/to/agentmux/scripts/cef-build/args.gn out/Release_GN_x64/args.gn
./buildtools/linux64/gn gen out/Release_GN_x64
```

> **`use_sysroot=true` is the glibc floor — do not turn it off.** The libraries are then built against
> Chromium's Debian sysroot (glibc 2.31) and run on any distro from Ubuntu 22.04 / Debian 12 / Fedora 41
> up. With `use_sysroot=false` they need the build host's glibc: r1-r4 were built on a host with glibc
> 2.43, so libcef.so, libGLESv2.so, libvk_swiftshader.so and libvulkan.so.1 asked for `GLIBC_2.43` and
> AgentMux 0.60.14 would not start on Ubuntu 24.04, Debian 13 or Fedora 42. `configure-cef-build.sh`
> installs the sysroot (`build/linux/sysroot_scripts/install-sysroot.py --arch=amd64`); after any change
> to the args, check the result with `bash scripts/cef-build/verify-glibc-floor.sh <runtime dir>`
> (no file may need more than `GLIBC_2.34`). The packager (`stage-linux-runtime.sh`) runs the same check.
>
> **`is_official_build=true` is the size lever — do not omit it.** It enables
> thin-LTO + identical-code-folding + full optimization. Without it (a plain
> `is_debug=false` Release), `libcef.so` is **~2x** the official size:
> ~414 MB stripped vs **~263 MB** with it — and the Linux AppImage ~190 vs
> **~135 MB**. `is_cfi=false` and `chrome_pgo_phase=0` are disabled only to skip
> their data/setup deps (they don't drive size). `symbol_level=1` keeps the
> unstripped `.so` large (~1.5 GB of debug info) but `strip --strip-all` removes
> all of it; ship the stripped binary. Verified 2026-06-14 on CEF 148.0.7778.180.
>
> Two gotchas after changing args on an existing tree:
> 1. **Regenerate the gitignored wrappers first** or the build dies instantly on
>    `cef/libcef_dll/ctocpp/views/window_ctocpp.cc` "missing and no known rule":
>    `cd cef && python3 tools/translator.py --root-dir .` (the tree stays clean —
>    identical API rewrite — so no `version_manager.py` needed).
> 2. **Copy the new `v8_context_snapshot.bin`** alongside `libcef.so` —
>    `is_official_build` rebuilds V8, and a stale snapshot crashes the host on a
>    checksum mismatch. (`snapshot_blob.bin` was removed in CEF 133+ — only
>    `v8_context_snapshot.bin` and `icudtl.dat` remain.)

### 5. Build (use the OOM-resistant wrapper)

The default `ninja -j$(nproc)` peak-allocates 40+ GiB → OOM-kills the terminal cgroup → can cascade into a system reboot. Use `-j 12 -l 16` AND launch under `systemd-run --user --scope` to isolate the build from your shell:

```bash
# First, set up the wrapper script (one-time)
cat > ~/cef-build/ninja-with-retry.sh <<'EOF'
#!/bin/bash
set -uo pipefail
cd ~/cef-build/chromium_git/chromium/src
for attempt in 1 2 3; do
    # -k 0: with use_sysroot=true the cefclient test app (not shipped) cannot compile (no gtk headers).
    # ninja would stop there, before it links libcef.so, so keep going past it.
    ninja -k 0 -j 12 -l 16 -C out/Release_GN_x64 cef
    if ninja -j 12 -l 16 -C out/Release_GN_x64 libcef.so; then
        echo "==================== NINJA SUCCESS on attempt $attempt at $(date) ===================="
        exit 0
    fi
    echo "==================== NINJA FAILED attempt $attempt — retrying in 60s ===================="
    sleep 60
done
exit 1
EOF
chmod +x ~/cef-build/ninja-with-retry.sh

# Build under an isolated cgroup
systemd-run --user --scope --collect --unit=cef-build.scope \
  ~/cef-build/ninja-with-retry.sh
```

Expect ~3-6 hours on first build with cold ccache. Subsequent rebuilds (modifying just the patches) are 5-30 minutes depending on what touched.

### 6. Strip the output

The default build produces a `libcef.so` ~1.3 GB with full debug info. Strip it for distribution:

```bash
cd ~/cef-build/chromium_git/chromium/src/out/Release_GN_x64
strip --strip-debug libcef.so   # → ~613 MB
```

(The AgentMux AppImage build script does this strip step automatically when assembling the package, but doing it once after the source build keeps the bundling step cheap.)

### 7. Verify it boots

```bash
cd ~/cef-build/chromium_git/cef/tests
out/Release_GN_x64/cefsimple --no-sandbox --url=https://example.com
```

A window with example.com proves the libcef is functional. (The `BeginWindowDrag` patch isn't exercised by cefsimple — verification of THAT happens via `task package:linux` + the AgentMux app.)

To check the patch is present without launching anything:

```bash
bash scripts/verify-cef-patch.sh ~/cef-build/chromium_git/chromium/src/out/Release_GN_x64
# exit 0 = patched · exit 1 = unpatched upstream · exit 2 = stripped (run on the unstripped build)
```

`task bundle:linux` runs this **advisorily** (a warning, so `task dev` still works on the
upstream cef-dll-sys fallback); [`scripts/build-appimage-linux.sh`](../../scripts/build-appimage-linux.sh) runs it as a **hard
release gate** that refuses to package an AppImage whose libcef.so lacks the patch.
The symbol it keys on (`window_begin_window_drag_<apiver>`) lives in `.symtab` — present
in the unstripped build, gone after `strip` — so the gate must (and does) run **before**
the packaging strip. Override the gate with `AGENTMUX_SKIP_CEF_PATCH_CHECK=1` (emergency only).

### 8. Package + upload as a GitHub release (for CI)

Local AgentMux builds resolve the libcef from `~/cef-build/.../Release_GN_x64` directly
([`scripts/resolve-cef-runtime.sh`](../../scripts/resolve-cef-runtime.sh)), so this step is **only for CI** — which has no build
tree and pulls the patched runtime from a release in `agentmuxai/cef`.

**Do NOT strip first.** [`scripts/build-appimage-linux.sh`](../../scripts/build-appimage-linux.sh) strips at bundle time, and the
patch-verification gate keys on `.symtab` symbols that `strip` removes — upload the
**unstripped** `libcef.so`.

```bash
CEF_OUT=~/cef-build/chromium_git/chromium/src/out/Release_GN_x64
# CEF API version from cef_version.h's CEF_VERSION (e.g. 148.0.20), NOT the chromium build number.
CEF_VERSION="148.0.20"

bash ~/agentmux/scripts/verify-cef-patch.sh "$CEF_OUT"   # must exit 0

cd "$CEF_OUT"
tar -czf "cef-linux-x86_64-${CEF_VERSION}.tar.gz" \
  libcef.so libEGL.so libGLESv2.so \
  libvk_swiftshader.so libvulkan.so.1 vk_swiftshader_icd.json \
  chrome_crashpad_handler \
  icudtl.dat v8_context_snapshot.bin \
  chrome_100_percent.pak chrome_200_percent.pak resources.pak \
  headless_command_resources.pak locales/

# Record the exact fork commit this artifact came from -- the only thing tying
# the three platforms' tags together. See CEF_FORK_MAINTENANCE.md section 8 (P1).
#
# Locate the fork clone rather than assuming a path. The mirrored copy under
# chromium/src/cef is created with `rsync --exclude=.git`, so it has no .git of
# its own -- and `git -C` on such a directory does not fail, it silently WALKS UP
# and answers from the enclosing Chromium checkout, returning CHROMIUM's HEAD. A
# SHA that does not exist in agentmuxai/cef would end up in --target and in the
# notes, with no error. Layouts also differ: some trees clone the fork directly
# at chromium/src/cef, others mirror into it from an outer clone.
#
# An explicit CEF_CLONE is a HARD requirement: validated, then used or fatal.
# Falling through to a standard path when the override is wrong would record a
# DIFFERENT checkout's HEAD -- a valid-looking but unrelated fork SHA -- and
# look entirely successful.
if [ -n "${CEF_CLONE:-}" ]; then
  [ "$(git -C "$CEF_CLONE" rev-parse --show-toplevel 2>/dev/null)" = "$(cd "$CEF_CLONE" 2>/dev/null && pwd -P)" ] \
    && git -C "$CEF_CLONE" remote -v 2>/dev/null | grep -q 'agentmuxai/cef' \
    || { echo "FATAL: CEF_CLONE=$CEF_CLONE is not an agentmuxai/cef git root." >&2; CEF_CLONE=; }
else
  # No override: probe. First candidate that is BOTH its own git root AND has
  # the agentmuxai/cef remote. A .git-less mirror is not a git root, so this
  # rejects the case where `git -C` would walk up into the Chromium checkout.
  for _c in "$HOME/cef-build/chromium/chromium/src/cef" \
            "$HOME/cef-build/chromium/cef" \
            "$HOME/cef-build/chromium_git/cef"; do
    [ "$(git -C "$_c" rev-parse --show-toplevel 2>/dev/null)" = "$(cd "$_c" 2>/dev/null && pwd -P)" ] || continue
    git -C "$_c" remote -v 2>/dev/null | grep -q 'agentmuxai/cef' || continue
    CEF_CLONE="$_c"; break
  done
fi
echo "fork clone: ${CEF_CLONE:-<none>}"

# FULL sha: `gh release create --target` takes a branch or a full commit SHA.
#
# The :? on CEF_CLONE is load-bearing, not decoration. `git -C "" rev-parse HEAD`
# does NOT fail -- git treats an empty -C as "unchanged directory", exits 0, and
# answers for the CURRENT directory, which by this point is inside the Chromium
# checkout. An unmatched probe would then yield Chromium's HEAD: a real-looking
# SHA, so a downstream emptiness check never fires. Failing at expansion time,
# before git runs at all, is what removes that path.
CEF_FORK_SHA=$(git -C "${CEF_CLONE:?FATAL: no agentmuxai/cef clone found (a .git-less mirror does not count); set CEF_CLONE}" rev-parse HEAD)
: "${CEF_FORK_SHA:?refusing to publish without a recorded fork commit}"

gh release create "cef-linux-x86_64-${CEF_VERSION}" --repo agentmuxai/cef \
  --target "${CEF_FORK_SHA}" \
  --title "Patched libcef.so — Linux x86_64 CEF ${CEF_VERSION}" \
  --notes "BeginWindowDrag + right-click passthrough. Built from agentmuxai/cef ${CEF_FORK_SHA:0:12} (branch 7778)." \
  "cef-linux-x86_64-${CEF_VERSION}.tar.gz"
```

> **Pin the new tag with its hash.** `scripts/cef-build/cef-runtime-pins.sh` carries `CEF_LINUX_RUNTIME_TAG` and
> `CEF_LINUX_RUNTIME_SHA256` (`sha256sum` of the tarball, also shown as the asset's digest on the release). The
> Linux build checks the download against it (`verify-runtime-archive.sh`), so a changed archive under a pinned
> tag fails the build. Both lines move in the same PR as the tag.

> **`chrome-sandbox` is intentionally omitted** from the tarball. AgentMux's Linux sandbox
> (the `agentmux-cef` `sandbox` Cargo feature, **default-on** — `default = ["sandbox"]`)
> uses Chromium's **kernel namespace sandbox**, not the setuid `chrome-sandbox` helper:
> `app.rs` appends `disable-setuid-sandbox`. The `chrome_sandbox` ninja target isn't built
> and isn't needed (the bundle copies it best-effort, `|| true`, and ships fine without it).
> **The sandbox requires no special libcef build** — namespace-sandbox support is compiled
> into any default Chromium build (`args.gn` carries no sandbox flags), so the same
> `BeginWindowDrag`-patched libcef serves both the drag patch and the sandbox.

---

## Using the built libcef in AgentMux

The AgentMux build pipeline finds your patched libcef automatically if it's in the standard location. Two options:

### Option A: Default location

If you built at `~/cef-build/chromium_git/chromium/src/out/Release_GN_x64/`, `task bundle:linux` and `task package:linux` find it through the resolver in [`scripts/resolve-cef-runtime.sh`](../../scripts/resolve-cef-runtime.sh) — but only when the build's embedded CEF version matches `CEF_LINUX_RUNTIME_TAG` in [`scripts/cef-build/cef-runtime-pins.sh`](../../scripts/cef-build/cef-runtime-pins.sh). A stale local tree is not bundled against a newer pin: the resolver downloads the pinned release into `~/.cache/agentmux/cef-runtime/<tag>/` (checked against `CEF_LINUX_RUNTIME_SHA256`) and uses that instead.

To use a local build that deliberately differs from the pin, opt in:

```bash
export AGENTMUX_CEF_ALLOW_LOCAL_BUILD=1
task bundle:linux
```

### Option B: Explicit override

If your build is somewhere else, set the env var:

```bash
export AGENTMUX_CEF_RUNTIME_DIR=/path/to/your/Release_GN_x64
task bundle:linux
```

The resolver prints which path it picked at the start of the bundle step:

```
Using CEF runtime from: /home/you/cef-build/chromium_git/chromium/src/out/Release_GN_x64
```

If you see a `WARNING: libcef.so at ... is 1272 MB (>1 GB) — likely unpatched upstream debug build`, the resolver fell through to the cef-dll-sys cargo cache because no patched build was found at either of the higher-priority locations. The bundle will still produce a runnable AgentMux, but left-click window drag will silently no-op (the runtime ABI guard logs a warning).

---

## Re-building after patch changes

You don't need to re-run `patcher.py` if you're modifying within the already-patched tree. Just edit, mirror, **regenerate the api file**, ninja:

```bash
# Edit in the cef checkout (where you actually develop)
cd ~/cef-build/chromium_git/cef
# ... edit ...

# Mirror to the chromium-side
rsync -a --delete --exclude=.git ~/cef-build/chromium_git/cef/ ~/cef-build/chromium_git/chromium/src/cef/

# GOTCHA 1: `rsync --delete` deletes the gitignored generated file
# `cef_api_untracked.json` (the dev checkout doesn't have it). Without it the
# build dies: "cef_api_untracked.json … needed by gen/cef/include/cef_api_versions.h,
# missing and no known rule to make it". Regenerate it (also re-emits the
# translator wrappers; leaves the *versioned* cef_api_versions.json untouched as
# long as you didn't change the public API struct layout):
( cd ~/cef-build/chromium_git/chromium/src/cef && python3 tools/version_manager.py -u )

# Re-build (incremental; usually 5-30 min for a few files + the thinLTO relink).
# GOTCHA 2: target `libcef.so` directly. The `ninja-with-retry.sh` wrapper builds
# the **phony `cef`** meta-target, which does NOT relink libcef.so after a
# source-only change (it "succeeds" doing nothing). Build the library output:
systemd-run --user --scope --collect --unit=cef-build.scope \
  ~/cef-build/chromium_git/chromium/src/third_party/ninja/ninja \
  -j 12 -l 16 -C ~/cef-build/chromium_git/chromium/src/out/Release_GN_x64 libcef.so

# Verify the patch survived, then re-strip
bash ~/agentmux/scripts/verify-cef-patch.sh ~/cef-build/chromium_git/chromium/src/out/Release_GN_x64   # exit 0
strip --strip-debug ~/cef-build/chromium_git/chromium/src/out/Release_GN_x64/libcef.so
```

> Note: editing a widely-included **header** (e.g. `libcef/browser/context.h`)
> cascades the recompile to everything that includes it (~400+ files here), so a
> "small" comment/logic change can still be a 20–60 min rebuild dominated by the
> compiles + the final thinLTO link.

---

## Known gotchas

- **`automate-git.py --fast-update` does not always trigger `gclient sync`** if the top-level checkout already matches. Run `gclient sync --nohooks --with_branch_heads` directly to force.
- **Don't pass `--reset --delete_unversioned_trees`** to `gclient sync` — it reverts all 114 applied CEF patches.
- **`tools/patcher.py` is NOT idempotent.** Always precede with `git reset --hard HEAD && find . -name '*.rej' -delete`.
- **`.gclient` has `'managed': False`** — gclient is lazy. Dirs in broken half-clone state get silently skipped. Symptom: a missing dep at compile time. Fix: `rm -rf` the broken dep dir and re-sync.

---

## Future: upstreaming `BeginWindowDrag`

The whole `~/cef-build/...` machinery exists to host one (eventually two) patches not in upstream CEF. The long-term cure is to upstream `BeginWindowDrag` to chromiumembedded/cef and bump cef-dll-sys past it; then this whole document becomes obsolete. There's no open upstream PR yet — tracked separately.
