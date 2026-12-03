// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The container route for the agent CLIs that are not on npm: grok and muse (a pinned release file). The same
//! registry as the host's own copy (`backend::cli_download::SPECS`) gives the URL, the SHA-256 and the size, so one pin
//! covers both. No vendor script is run, and nothing a caller sends decides what is fetched: the script gets its
//! values from the registry as positional parameters, never spliced into the script text.
//!
//! The install lands in the per-agent volume (`/home/agent/.agentmux/cli`) beside the npm installs and ends with the
//! same completion marker: `bin/<command>` for a release file.
//! SPEC_ISOLATED_INSTALL_FOR_NON_NPM_CLIS_2026_11_05.md, PR 5d.


use crate::backend::cli_download::{self, Archive, Asset, DownloadSpec};
use crate::backend::container::cli::InstallLimits;

/// How a CLI gets into the container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `npm install` of the provider's package (the usual route).
    Npm,
    /// One pinned file from the vendor, checked against a SHA-256 in the registry.
    Download,
}

/// A file the install script reads, written into the container's `/tmp` before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upload {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl Source {
    /// The time limits of one install. A download is one file.
    pub fn limits(self) -> InstallLimits {
        match self {
            Source::Npm | Source::Download => InstallLimits::default(),
        }
    }
}

/// The registry entry for a provider's non-npm route, if it has one that can run in a Linux container.
pub fn source_for(provider_id: &str) -> Option<(Source, &'static str)> {
    let spec = cli_download::download_spec(provider_id)?;
    has_linux(spec.assets).then_some((Source::Download, spec.version))
}

fn has_linux(assets: &[Asset]) -> bool {
    ["x86_64", "aarch64"].iter().all(|arch| assets.iter().any(|a| a.os == "linux" && a.arch == *arch))
}

fn kind_word(a: Archive) -> &'static str {
    match a {
        Archive::TarGz => "tar.gz",
        Archive::Raw => "raw",
        // No Linux asset is a zip; the script refuses the word, so one added later fails loudly.
        Archive::Zip => "zip",
    }
}

/// Six positional parameters per Linux asset: machine, URL, SHA-256, size, archive kind, executable path.
fn asset_params(assets: &[Asset]) -> Vec<String> {
    let mut out = Vec::new();
    for a in assets.iter().filter(|a| a.os == "linux") {
        out.extend([
            a.arch.to_string(),
            a.url.to_string(),
            a.sha256.to_string(),
            a.size.to_string(),
            kind_word(a.archive).to_string(),
            a.exe_in_archive.to_string(),
        ]);
    }
    out
}

fn head(script: &str, dir: &str, marker: &str, command: &str, limits: InstallLimits) -> Vec<String> {
    vec![
        "sh".into(),
        "-c".into(),
        script.into(),
        "agentmux-cli-install".into(),
        dir.into(),
        marker.into(),
        command.into(),
        limits.script.as_secs().max(1).to_string(),
    ]
}

/// argv that installs a pinned release file. `None` when the provider has no entry in the download registry.
pub fn download_argv(dir: &str, marker: &str, command: &str, provider_id: &str, limits: InstallLimits) -> Option<Vec<String>> {
    let spec: &DownloadSpec = cli_download::download_spec(provider_id)?;
    let mut argv = head(DOWNLOAD_SCRIPT.as_str(), dir, marker, command, limits);
    argv.extend(asset_params(spec.assets));
    Some(argv)
}

/// The steps of the script. `$1` install dir, `$2` marker, `$3` command, `$4` seconds one network step may
/// run; the rest is the script's own.
const COMMON: &str = r#"set -eu
DIR="$1"; MARKER="$2"; BIN="$3"; LIMIT="$4"; shift 4
case "$(uname -m)" in
    x86_64|amd64) ARCH=x86_64 ;;
    aarch64|arm64) ARCH=aarch64 ;;
    *) echo "there is no build of $BIN for $(uname -m)" >&2; exit 3 ;;
esac
# pick MACHINE URL SHA SIZE KIND EXE ...: this machine's group of six, as URL SHA SIZE KIND EXE
pick() {
    URL=""
    while [ "$#" -ge 6 ]; do
        if [ "$1" = "$ARCH" ]; then URL="$2"; SHA="$3"; SIZE="$4"; KIND="$5"; EXE="$6"; fi
        shift 6
    done
    [ -n "$URL" ] || { echo "there is no build of $BIN for $ARCH Linux" >&2; exit 3; }
}
# fetch URL SHA SIZE OUT: https only, no more than the pinned size, and exactly the pinned hash
fetch() {
    MAX=$(( $3 + 1048576 ))
    timeout -k 15 "$LIMIT" curl -fsSL --proto '=https' --tlsv1.2 --connect-timeout 15 --max-filesize "$MAX" -o "$4" "$1"
    [ "$(wc -c < "$4")" -le "$MAX" ] || { echo "the download is larger than the pinned file" >&2; exit 4; }
    GOT=$(sha256sum "$4" | cut -d' ' -f1)
    [ "$GOT" = "$2" ] || { echo "the download does not match the pinned hash (expected $2, got $GOT)" >&2; exit 4; }
}
# unpack KIND FILE EXE OUT: the one executable, made 0755. An archive is unpacked into a throwaway folder; tar
# refuses a member that names a parent folder, and only a plain file is taken from it.
unpack() {
    case "$1" in
        raw) cp "$2" "$4" ;;
        tar.gz)
            X="$STAGE/unpacked"; mkdir -p "$X"
            tar -xzf "$2" -C "$X" --no-same-owner
            [ -f "$X/$3" ] && [ ! -L "$X/$3" ] || { echo "the archive has no file $3" >&2; exit 4; }
            cp "$X/$3" "$4" ;;
        *) echo "unknown archive kind $1" >&2; exit 4 ;;
    esac
    chmod 0755 "$4"
}
STAGE="$DIR/.staging"
mkdir -p "$DIR"
"#;

/// `$1...` six parameters per Linux asset of the CLI. The staging folder is inside the volume, so an attempt that
/// dies half-way never leaves a half-written `bin/`; the marker is written last.
const DOWNLOAD_BODY: &str = r#"pick "$@"
rm -rf "$STAGE"
mkdir -p "$STAGE/bin"
trap 'rm -rf "$STAGE"' EXIT
fetch "$URL" "$SHA" "$SIZE" "$STAGE/download"
unpack "$KIND" "$STAGE/download" "$EXE" "$STAGE/bin/$BIN"
rm -f "$DIR"/.installed-*
rm -rf "$DIR/bin"
mv "$STAGE/bin" "$DIR/bin"
: > "$DIR/$MARKER""#;

/// The script, assembled once.
pub static DOWNLOAD_SCRIPT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| format!("{COMMON}{DOWNLOAD_BODY}"));

#[cfg(test)]
#[path = "cli_release_tests.rs"]
mod tests;
