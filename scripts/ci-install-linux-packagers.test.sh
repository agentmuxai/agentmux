#!/usr/bin/env bash
# Copyright 2026, AgentMux Corp.
# SPDX-License-Identifier: Apache-2.0
#
# ci-install-linux-packagers.test.sh — tests for ci-install-linux-packagers.sh. A fake `curl` serves fake release
# files from a folder and fake `sudo`, `gem` and `fpm` record what they are asked, so nothing is downloaded or
# installed.
#
# Usage: bash scripts/ci-install-linux-packagers.test.sh   (exit 0 = all pass)
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
INSTALL="$HERE/ci-install-linux-packagers.sh"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
BIN="$TMP/bin"; REL="$TMP/release"; STUB="$TMP/stub"
mkdir -p "$BIN" "$REL" "$STUB"
pass=0; fail=0
ok()  { pass=$((pass+1)); printf '  PASS  %s\n' "$1"; }
bad() { fail=$((fail+1)); printf '  FAIL  %s\n     -> %s\n' "$1" "${2:-}"; }
check() { # name, condition result (0 = pass), detail
    if [ "$2" -eq 0 ]; then ok "$1"; else bad "$1" "${3:-}"; fi
}
sha() { sha256sum < "$1" | cut -d' ' -f1; }

# The fake appimagetool prints the arguments it was given.
printf '#!/usr/bin/env bash\necho "$@"\n' > "$REL/appimagetool-x86_64.AppImage"
echo "runtime bytes" > "$REL/runtime-x86_64"
make_pins() { # appimagetool hash, runtime hash
    printf 'appimagetool 9.1\nruntime 20990101\nfpm 9.9.9\n%s  appimagetool-x86_64.AppImage\n%s  runtime-x86_64\n' \
        "$1" "$2" > "$TMP/pins"
}
good_pins() { make_pins "$(sha "$REL/appimagetool-x86_64.AppImage")" "$(sha "$REL/runtime-x86_64")"; }

# curl serves $REL/<name> for the URL's file name; the first FAKE_CURL_FAILS calls fail like a 504.
cat > "$BIN/curl" <<'EOF'
#!/usr/bin/env bash
out=""; url=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        --output) out="$2"; shift 2 ;;
        --connect-timeout|--max-time) shift 2 ;;
        --*) shift ;;
        *) url="$1"; shift ;;
    esac
done
n=$(cat "$STUB_DIR/curl-calls" 2>/dev/null || echo 0)
echo $((n + 1)) > "$STUB_DIR/curl-calls"
echo "$url" >> "$STUB_DIR/curl-urls"
if [ "$n" -lt "${FAKE_CURL_FAILS:-0}" ]; then echo "curl: (22) The requested URL returned error: 504" >&2; exit 22; fi
cp "$REL_DIR/$(basename "$url")" "$out"
EOF
printf '#!/usr/bin/env bash\nexec "$@"\n' > "$BIN/sudo"
printf '#!/usr/bin/env bash\necho "$@" >> "$STUB_DIR/gem-calls"\n' > "$BIN/gem"
printf '#!/usr/bin/env bash\necho "${FAKE_FPM_VERSION:-9.9.9}"\n' > "$BIN/fpm"
chmod +x "$BIN/curl" "$BIN/sudo" "$BIN/gem" "$BIN/fpm"

run_install() { # extra env words..., runs the installer into $TMP/dest; sets OUT and RC
    rm -rf "$TMP/dest" "$STUB"/curl-calls "$STUB"/curl-urls "$STUB"/gem-calls; : > "$TMP/gh-path"; : > "$TMP/gh-env"
    OUT="$(env PATH="$BIN:$PATH" STUB_DIR="$STUB" REL_DIR="$REL" CI_PACKAGERS_PINS="$TMP/pins" CI_PACKAGERS_PAUSE=0 \
        GITHUB_PATH="$TMP/gh-path" GITHUB_ENV="$TMP/gh-env" "$@" bash "$INSTALL" "$TMP/dest" 2>&1)"
    RC=$?
}
calls() { cat "$STUB/curl-calls" 2>/dev/null || echo 0; }

echo "ci-install-linux-packagers.sh"
good_pins

run_install
check "installs the pinned tools" "$([ "$RC" -eq 0 ] && [ -x "$TMP/dest/appimagetool" ] && echo 0 || echo 1)" "rc=$RC $OUT"
check "downloads each from its tagged release" \
    "$(grep -qxF 'https://github.com/AppImage/appimagetool/releases/download/9.1/appimagetool-x86_64.AppImage' "$STUB/curl-urls" \
        && grep -qxF 'https://github.com/AppImage/type2-runtime/releases/download/20990101/runtime-x86_64' "$STUB/curl-urls" \
        && echo 0 || echo 1)" "$(cat "$STUB/curl-urls")"
said="$("$TMP/dest/appimagetool" --comp zstd AppDir out.AppImage)"
check "appimagetool is given the pinned runtime, then the caller's arguments" \
    "$(case "$said" in "--runtime-file "*"/dest/runtime-x86_64 --comp zstd AppDir out.AppImage") echo 0 ;; *) echo 1 ;; esac)" "$said"
check "fpm is installed at the pinned version" \
    "$(grep -qxF 'install --no-document fpm --version 9.9.9' "$STUB/gem-calls" && echo 0 || echo 1)" "$(cat "$STUB/gem-calls")"
check "puts the tools on the later steps' PATH" "$(grep -qxF "$TMP/dest" "$TMP/gh-path" && echo 0 || echo 1)" "$(cat "$TMP/gh-path")"
check "lets appimagetool run without FUSE" "$(grep -qxF 'APPIMAGE_EXTRACT_AND_RUN=1' "$TMP/gh-env" && echo 0 || echo 1)" "$(cat "$TMP/gh-env")"

run_install FAKE_CURL_FAILS=2
check "two failed downloads are retried and the third succeeds" "$([ "$RC" -eq 0 ] && [ "$(calls)" -eq 4 ] && echo 0 || echo 1)" "rc=$RC calls=$(calls) $OUT"

run_install FAKE_CURL_FAILS=9
check "gives up after three tries and installs nothing" "$([ "$RC" -ne 0 ] && [ "$(calls)" -eq 3 ] && [ ! -e "$TMP/dest/appimagetool" ] && echo 0 || echo 1)" "rc=$RC calls=$(calls) $OUT"

run_install FAKE_FPM_VERSION=1.0.0
check "fails when fpm on PATH is another version" "$([ "$RC" -ne 0 ] && echo 0 || echo 1)" "rc=$RC $OUT"

zero="0000000000000000000000000000000000000000000000000000000000000000"
make_pins "$zero" "$(sha "$REL/runtime-x86_64")"
run_install
check "refuses an appimagetool that is not the pinned file, without retrying" \
    "$([ "$RC" -ne 0 ] && [ "$(calls)" -eq 1 ] && [ ! -e "$TMP/dest/appimagetool" ] && echo 0 || echo 1)" "rc=$RC calls=$(calls) $OUT"
make_pins "$(sha "$REL/appimagetool-x86_64.AppImage")" "$zero"
run_install
check "refuses a runtime that is not the pinned file" "$([ "$RC" -ne 0 ] && [ ! -e "$TMP/dest/appimagetool" ] && echo 0 || echo 1)" "rc=$RC $OUT"

printf 'appimagetool 9.1\nruntime 20990101\n' > "$TMP/pins"
run_install
check "refuses pins that name no fpm version" "$([ "$RC" -ne 0 ] && [ "$(calls)" -eq 0 ] && echo 0 || echo 1)" "rc=$RC $OUT"

echo ""
echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
