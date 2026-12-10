#!/usr/bin/env bash
# need-tools.test.sh — tests for scripts/need-tools.sh.
#
# Usage: bash scripts/need-tools.test.sh   (exit 0 = all pass)

set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
LIB="$HERE/need-tools.sh"
FAILS=0

check() {
    local name="$1" want_code="$2" want_text="$3" out code
    shift 3
    out=$("$@" 2>&1)
    code=$?
    if [ "$code" != "$want_code" ] || { [ -n "$want_text" ] && ! grep -qF -- "$want_text" <<< "$out"; }; then
        echo "FAIL: $name (exit $code, wanted $want_code; wanted text: '$want_text')"
        echo "$out" | sed 's/^/    /'
        FAILS=$((FAILS + 1))
    else
        echo "ok: $name"
    fi
}

run() { bash -c ". '$LIB'; $1"; }

check "a tool that is there passes" 0 "" run 'need_tools bash'
check "a missing tool fails and is named" 1 "no-such-tool-xyz" run 'need_tools bash no-such-tool-xyz'
check "every missing tool is named in one message" 1 "no-such-a no-such-b" run 'need_tools no-such-a bash no-such-b'
check "the runner image is named" 1 "runner image ImgOS 20261207.335.1" env ImageOS=ImgOS ImageVersion=20261207.335.1 bash -c ". '$LIB'; need_tools no-such-tool-xyz"
check "off a hosted runner it says so" 1 "not a hosted runner image" env -u ImageVersion bash -c ". '$LIB'; need_tools no-such-tool-xyz"
check "in Actions the failure is an error annotation" 1 "::error title=" env GITHUB_ACTIONS=true bash -c ". '$LIB'; need_tools no-such-tool-xyz"
check "one of several is enough" 0 "" run 'need_one_of no-such-a bash'
check "none of several fails and names them" 1 "none of these is on PATH: no-such-a no-such-b" run 'need_one_of no-such-a no-such-b'
check "without the preflight flag the script goes on" 0 "after" run 'preflight_done; echo after'
check "with the preflight flag the script stops, successfully" 0 "preflight ok" env PACKAGING_PREFLIGHT=1 bash -c ". '$LIB'; preflight_done; echo after-should-not-print"
out=$(PACKAGING_PREFLIGHT=1 bash -c ". '$LIB'; preflight_done; echo after-should-not-print" 2>&1)
if grep -q "after-should-not-print" <<< "$out"; then
    echo "FAIL: the preflight flag did not stop the script"
    FAILS=$((FAILS + 1))
fi

if [ "$FAILS" -gt 0 ]; then
    echo "$FAILS failed"
    exit 1
fi
echo "all passed"
