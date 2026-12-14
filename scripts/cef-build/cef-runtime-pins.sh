# shellcheck shell=bash
# The one pin for the CEF runtime each platform's CI build fetches. Sourced
# (not run) by release-core.yml's cef-runtime-pins job and by the blank-tag path of
# build-windows.yml, build-linux.yml and build-macos.yml, so a nightly or a
# direct dispatch without an explicit cef-runtime-tag builds exactly what a
# release would, never "whatever agentmuxai/cef published last". Publishing a
# new runtime therefore changes nothing until a PR moves these pins.
#
# Bumping the runtime: change all three lines here in ONE PR, built from ONE
# agentmuxai/cef commit (docs/cef-build/CEF_FORK_MAINTENANCE.md §8), together
# with windows-runtime-pin.sh (the Windows tag must match its
# CEF_WINDOWS_RELEASE_TAG; release-core.yml fails the release otherwise).
CEF_WINDOWS_RUNTIME_TAG="cef-windows-x86_64-160.0.8195.20-r1"
# The Linux runtime is built against Chromium's Debian sysroot (glibc 2.31 floor); the archive's sha256 is
# checked by verify-runtime-archive.sh when a build downloads it.
CEF_LINUX_RUNTIME_TAG="cef-linux-x86_64-160.0.8195.20-codecs-r1"
CEF_LINUX_RUNTIME_SHA256="c179fa813368f3c37f01e3cb559312b0be2bf542fba4da14945df1d7960127d2"
CEF_MACOS_RUNTIME_TAG="cef-macos-arm64-160.0.8195.20-codecs-r1"

# The SDK kits (CMakeLists.txt, cmake/, include/, libcef_dll/) cef-dll-sys builds the CEF wrapper from when the public
# CEF download has no build of the fork's CEF line. One release in agentmuxai/cef, one asset per platform, made from the
# same fork commit as the runtimes above; scripts/cef-build/prepare-cef-sdk.sh turns a kit plus a runtime into CEF_PATH.
CEF_SDK_TAG="cef-sdk-160.0.8195.20-r1"
CEF_SDK_LINUX_ASSET="cef-sdk-linux-x86_64-160.0.8195.20-r1.tar.gz"
CEF_SDK_LINUX_SHA256="cbda37523dd6fa33ed27bf149576d8947bb360c85eaf01fa91c377d7ceaf8c8c"
CEF_SDK_WINDOWS_ASSET="cef-sdk-windows-x86_64-160.0.8195.20-r1.tar.gz"
CEF_SDK_WINDOWS_SHA256="cc9ace591d83aef14cf5f3bb3c0d9fecd92df903396096d6fa815dfbb1eb66a6"
CEF_SDK_MACOS_ASSET="cef-sdk-macos-arm64-160.0.8195.20-r1.tar.gz"
CEF_SDK_MACOS_SHA256="ea9523c3b61a462a4939e574ba2476769445d9eb1ccea812488f6d6e4783f398"
