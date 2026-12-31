#!/usr/bin/env bash
# The pinned CEF runtimes agree with each other. A release runs this before any platform builds
# (release-core.yml), and every pull request runs it on the committed pins (ci-pr.yml), so a pin
# change that would stop a release shows up while it can still be fixed.
#
#   check-runtime-pins.sh [pins-file [windows-pin-file]]
#
# What must hold:
#   - the Windows tag is the one windows-runtime-pin.sh has (local and package builds read that one);
#   - the Linux runtime is on the Chromium milestone of the CEF line its build is compiled against
#     (CEF_LINUX_LINE);
#   - Windows and macOS are on the same milestone. A release passes MACOS_AVAILABLE, and a macOS pin
#     that this release will not build is not compared.
# Linux may be on another milestone than Windows and macOS. The milestone, not the full version, is
# compared: it is the one part the platforms' tag formats agree on the meaning of.
# Exit 0 = they agree, 1 = they do not.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=/dev/null
source "${1:-$here/cef-runtime-pins.sh}"
# shellcheck source=/dev/null
source "${2:-$here/windows-runtime-pin.sh}"

win="$CEF_WINDOWS_RUNTIME_TAG"
linux="$CEF_LINUX_RUNTIME_TAG"
macos="$CEF_MACOS_RUNTIME_TAG"

if [ "$win" != "$CEF_WINDOWS_RELEASE_TAG" ]; then
  echo "ERROR: cef-runtime-pins.sh has windows=$win but windows-runtime-pin.sh has $CEF_WINDOWS_RELEASE_TAG: bump both in the same PR."
  exit 1
fi

# The leading number after the cef-<platform>-<arch>- prefix.
milestone() {
  echo "$1" | sed -E 's/^cef-[a-z0-9_]+-[a-z0-9_]+-//' | cut -d. -f1
}
win_ms="$(milestone "$win")"
linux_ms="$(milestone "$linux")"
macos_ms="$(milestone "$macos")"
linux_line="${CEF_LINUX_LINE:-}"
line_ms="${linux_line%%.*}"
echo "Pinned CEF runtime tags: windows=$win (m$win_ms) linux=$linux (m$linux_ms, built against ${linux_line:-nothing}) macos=$macos (m$macos_ms)"

if [ "$linux_ms" != "$line_ms" ]; then
  echo "ERROR: the Linux runtime $linux is m$linux_ms but CEF_LINUX_LINE is ${linux_line:-missing}: move both in the same PR."
  exit 1
fi
if [ "${MACOS_AVAILABLE-true}" = "true" ] && [ "$win_ms" != "$macos_ms" ]; then
  echo "ERROR: Windows ($win, m$win_ms) and macOS ($macos, m$macos_ms) are on different milestones: move both in the same PR."
  exit 1
fi
