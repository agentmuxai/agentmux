# shellcheck shell=bash
# The one pin for the CEF runtime each platform's CI build fetches. Sourced
# (not run) by release-core.yml's cef-runtime-pins job and by the blank-tag path of
# build-windows.yml, build-linux.yml and build-macos.yml, so a nightly or a
# direct dispatch without an explicit cef-runtime-tag builds exactly what a
# release would, never "whatever agentmuxai/cef published last". Publishing a
# new runtime therefore changes nothing until a PR moves these pins.
#
# Bumping the runtime: change the tags here, and the Linux and macOS hashes, in ONE PR, together
# with windows-runtime-pin.sh (the Windows tag must match its
# CEF_WINDOWS_RELEASE_TAG; release-core.yml fails the release otherwise).
# Windows and macOS are on the 160 line, built from one agentmuxai/cef commit
# (docs/cef-build/CEF_FORK_MAINTENANCE.md §8). Linux stays on the 156 line for now.
CEF_WINDOWS_RUNTIME_TAG="cef-windows-x86_64-160.0.8195.45-r1"
# The Linux runtime is built against Chromium's Debian sysroot (glibc 2.31 floor). Its archive's sha256, and the
# macOS archive's below, are checked by verify-runtime-archive.sh when a build downloads them.
CEF_LINUX_RUNTIME_TAG="cef-linux-x86_64-156.0.8078.159-codecs-r1"
CEF_LINUX_RUNTIME_SHA256="06ac1c247ac8306d6f46b62d8818ee586e3879bb7f18ade483e7e2e96c9fc57b"
# The CEF line the Linux build is compiled against (the version of the `cef` crates it stands for). The About panel
# and Chromium's credits use it on Linux; the other platforms take the version Cargo.lock pins.
CEF_LINUX_LINE="156.4.0+156.0.26"
CEF_MACOS_RUNTIME_TAG="cef-macos-arm64-160.0.8195.45-codecs-r1"
CEF_MACOS_RUNTIME_SHA256="e86881611c5b5ada9f61abeabf55acf16442b0f36e4e36bfd50c6beed3ab3902"

# The SDK kits (CMakeLists.txt, cmake/, include/, libcef_dll/) cef-dll-sys builds the CEF wrapper from when the public
# CEF download has no build of the fork's CEF line. One release in agentmuxai/cef, one asset per platform, made from the
# same fork commit as the runtimes above; scripts/cef-build/prepare-cef-sdk.sh turns a kit plus a runtime into CEF_PATH.
# Linux has none: on the 156 line it takes the stock CEF download.
# The Windows kit is r2: r1 had no bootstrap.exe, the launcher the renderer sandbox needs.
CEF_SDK_TAG="cef-sdk-160.0.8195.45-r1"
CEF_SDK_WINDOWS_ASSET="cef-sdk-windows-x86_64-160.0.8195.45-r2.tar.gz"
CEF_SDK_WINDOWS_SHA256="f816606a25e79317a24768fec14566fe74a099a43438d85ece9f44c0a0aa41e6"
CEF_SDK_MACOS_ASSET="cef-sdk-macos-arm64-160.0.8195.45-r1.tar.gz"
CEF_SDK_MACOS_SHA256="535a89c8400cf290f268c632eb1f0373b7c95ec688b68bb6259cb7925e5bd49d"
