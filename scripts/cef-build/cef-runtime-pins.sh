# shellcheck shell=bash
# The one pin for the CEF runtime each platform's CI build fetches. Sourced
# (not run) by release-core.yml's cef-runtime-pins job and by the blank-tag path of
# build-windows.yml, build-linux.yml and build-macos.yml, so a nightly or a
# direct dispatch without an explicit cef-runtime-tag builds exactly what a
# release would, never "whatever agentmuxai/cef published last". Publishing a
# new runtime therefore changes nothing until a PR moves these pins.
#
# Bumping the runtime: change all three tags here, and the Linux and macOS hashes, in ONE PR, built from ONE
# agentmuxai/cef commit (docs/cef-build/CEF_FORK_MAINTENANCE.md §8), together
# with windows-runtime-pin.sh (the Windows tag must match its
# CEF_WINDOWS_RELEASE_TAG; release-core.yml fails the release otherwise).
CEF_WINDOWS_RUNTIME_TAG="cef-windows-x86_64-156.0.8078.159-r1"
# The Linux runtime is built against Chromium's Debian sysroot (glibc 2.31 floor). Its archive's sha256, and the
# macOS archive's below, are checked by verify-runtime-archive.sh when a build downloads them.
CEF_LINUX_RUNTIME_TAG="cef-linux-x86_64-156.0.8078.159-codecs-r1"
CEF_LINUX_RUNTIME_SHA256="06ac1c247ac8306d6f46b62d8818ee586e3879bb7f18ade483e7e2e96c9fc57b"
CEF_MACOS_RUNTIME_TAG="cef-macos-arm64-156.0.8078.159-codecs-r1"
CEF_MACOS_RUNTIME_SHA256="8faa762a328906d449cddcb9b50fb00dcee00d58d4e66a5c8b89d77d9ace4b1e"
