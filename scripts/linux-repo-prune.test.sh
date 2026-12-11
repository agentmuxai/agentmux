#!/usr/bin/env bash
# Test scripts/linux-repo-prune.sh: which versions of the packages it keeps. No Docker, no network.
#
#   scripts/linux-repo-prune.test.sh
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
PRUNE="$HERE/linux-repo-prune.sh"
fails=0

deb() { echo "apt/pool/main/a/agentmux/AgentMux_${1}_amd64.deb"; }
rpm() { echo "rpm/x86_64/AgentMux-${1}-1.x86_64.rpm"; }
# An Arch package and its signature stay or go together.
arch() { echo "arch/x86_64/agentmux-${1}-1-x86_64.pkg.tar.zst"; echo "arch/x86_64/agentmux-${1}-1-x86_64.pkg.tar.zst.sig"; }

check() { # name expected actual
    if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1"; echo "  expected: $2"; echo "  actual:   $3"; fails=$((fails + 1)); fi
}

# Seven versions of each kind, in a scrambled order, with 0.60.10 above 0.60.9.
versions="0.60.9 0.60.2 0.60.10 0.60.4 0.60.1 0.60.11 0.60.3"
keys="$(for v in $versions; do deb "$v"; rpm "$v"; arch "$v"; done; echo "apt/dists/stable/InRelease"; echo "rpm/x86_64/repodata/repomd.xml"; echo "arch/x86_64/agentmux.db.tar.zst"; echo "arch/x86_64/agentmux.db.tar.zst.sig"; echo "arch/x86_64/agentmux.files")"

plan="$(printf '%s\n' "$keys" | "$PRUNE" --count 5)"
kept="$(printf '%s\n' "$plan" | grep '^keep ' | sed 's/^keep //' | sort)"
gone="$(printf '%s\n' "$plan" | grep '^delete ' | sed 's/^delete //' | sort)"
other="$(printf '%s\n' "$plan" | grep '^other ' | sed 's/^other //' | sort)"

check "keeps the newest five of each kind, by version number" \
    "$(for v in 0.60.10 0.60.11 0.60.3 0.60.4 0.60.9; do deb "$v"; rpm "$v"; arch "$v"; done | sort)" "$kept"
check "deletes the two oldest of each kind" \
    "$(for v in 0.60.1 0.60.2; do deb "$v"; rpm "$v"; arch "$v"; done | sort)" "$gone"
check "never touches what is not a package" \
    "$(printf 'apt/dists/stable/InRelease\nrpm/x86_64/repodata/repomd.xml\narch/x86_64/agentmux.db.tar.zst\narch/x86_64/agentmux.db.tar.zst.sig\narch/x86_64/agentmux.files' | sort)" "$other"
check "every key is named exactly once" "$(printf '%s\n' "$keys" | wc -l)" "$(printf '%s\n' "$plan" | wc -l)"

# A release being published takes one of the five places even before its files are in the list.
plan_add="$(printf '%s\n' "$keys" | "$PRUNE" --count 5 --add 0.60.12)"
check "--add leaves room: four older versions stay" \
    "$(for v in 0.60.10 0.60.11 0.60.4 0.60.9; do deb "$v"; rpm "$v"; arch "$v"; done | sort)" \
    "$(printf '%s\n' "$plan_add" | grep '^keep ' | sed 's/^keep //' | sort)"
# A version already in the list and added again counts once.
plan_dup="$(printf '%s\n' "$keys" | "$PRUNE" --count 5 --add 0.60.11)"
check "--add of a version already there changes nothing" "$plan" "$plan_dup"

# Republishing an old release keeps it (and the newest five), so the files it puts back are not removed.
plan_old="$(printf '%s\n' "$keys" | "$PRUNE" --count 5 --add 0.60.1)"
check "--add of an old version keeps it as well as the newest five" \
    "$(for v in 0.60.1 0.60.10 0.60.11 0.60.3 0.60.4 0.60.9; do deb "$v"; rpm "$v"; arch "$v"; done | sort)" \
    "$(printf '%s\n' "$plan_old" | grep '^keep ' | sed 's/^keep //' | sort)"
check "--add of an old version deletes only the other older one" \
    "$({ deb 0.60.2; rpm 0.60.2; arch 0.60.2; } | sort)" \
    "$(printf '%s\n' "$plan_old" | grep '^delete ' | sed 's/^delete //' | sort)"

# Fewer versions than the count: nothing goes.
few="$({ deb 0.60.1; deb 0.60.2; rpm 0.60.2; arch 0.60.2; } | "$PRUNE" --count 5)"
check "fewer than the count: nothing is deleted" "0" "$(printf '%s\n' "$few" | grep -c '^delete ' || true)"
# An empty repository prints nothing and does not fail.
check "no keys, no output" "" "$(printf '' | "$PRUNE" --count 5)"

# Bad input is refused.
for bad in "--count 0" "--count x" "" "--count 5 --add ../x" "--count 5 --bogus"; do
    # shellcheck disable=SC2086
    if printf '' | "$PRUNE" $bad >/dev/null 2>&1; then echo "FAIL accepted: $bad"; fails=$((fails + 1)); else echo "ok   refuses: ${bad:-no arguments}"; fi
done

[ "$fails" -eq 0 ] || { echo "$fails check(s) failed"; exit 1; }
echo "all checks passed"
