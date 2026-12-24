// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Command line of the `agentmux-tray` helper, as `agentmux-srv` passes it when Headless starts
//! (`SPEC_HEADLESS_TRAY_2026_12_19.md` §4.2): the loopback web port, the server's key file, the
//! channel, the data home and the version.

use std::ffi::OsString;
use std::path::PathBuf;

/// The channel Headless runs on unless `--channel` says otherwise.
pub const DEFAULT_CHANNEL: &str = "headless";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperArgs {
    pub port: u16,
    pub key_file: PathBuf,
    pub channel: String,
    pub home: PathBuf,
    pub version: String,
    /// Whether this start is at login (Linux retries a late tray host, section 4.2).
    pub login_start: bool,
}

impl HelperArgs {
    pub fn parse(args: &[OsString]) -> Result<HelperArgs, String> {
        let mut port: Option<u16> = None;
        let mut key_file: Option<PathBuf> = None;
        let mut channel: Option<String> = None;
        let mut home: Option<PathBuf> = None;
        let mut version: Option<String> = None;
        let mut login_start = false;
        let mut i = 0;
        while i < args.len() {
            let flag = args[i].to_string_lossy().into_owned();
            let mut value = || -> Result<OsString, String> {
                i += 1;
                args.get(i).cloned().ok_or_else(|| format!("{flag} needs a value"))
            };
            match flag.as_str() {
                "--port" => {
                    let v = value()?;
                    port = Some(v.to_string_lossy().parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(|| format!("--port {v:?} is not a port"))?);
                }
                "--key-file" => key_file = Some(PathBuf::from(value()?)),
                "--channel" => channel = Some(value()?.to_string_lossy().into_owned()),
                "--home" => home = Some(PathBuf::from(value()?)),
                "--version" => version = Some(value()?.to_string_lossy().into_owned()),
                "--login-start" => login_start = true,
                other => return Err(format!("unknown argument {other:?}")),
            }
            i += 1;
        }
        let port = port.ok_or_else(|| "missing --port".to_string())?;
        let key_file = key_file.ok_or_else(|| "missing --key-file".to_string())?;
        let home = home.ok_or_else(|| "missing --home".to_string())?;
        let version = version.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
        let channel = channel.unwrap_or_else(|| DEFAULT_CHANNEL.to_string());
        Ok(HelperArgs { port, key_file, channel, home, version, login_start })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_what_srv_passes() {
        let args = HelperArgs::parse(&os(&["--port", "7380", "--key-file", "/d/srv-auth-key", "--channel", "dev", "--home", "/d", "--version", "1.2.3"]))
            .unwrap();
        assert_eq!(
            args,
            HelperArgs {
                port: 7380,
                key_file: PathBuf::from("/d/srv-auth-key"),
                channel: "dev".to_string(),
                home: PathBuf::from("/d"),
                version: "1.2.3".to_string(),
                login_start: false,
            }
        );
    }

    #[test]
    fn channel_defaults_to_headless_and_login_start_is_a_flag() {
        let args = HelperArgs::parse(&os(&["--port", "7380", "--key-file", "/k", "--home", "/h", "--version", "1.0", "--login-start"])).unwrap();
        assert_eq!(args.channel, DEFAULT_CHANNEL);
        assert!(args.login_start);
    }

    #[test]
    fn refuses_unknown_arguments_and_missing_values() {
        for bad in [
            vec!["--port"],
            vec!["--port", "0", "--key-file", "/k", "--home", "/h"],
            vec!["--port", "x", "--key-file", "/k", "--home", "/h"],
            vec!["--port", "1", "--key-file", "/k", "--home", "/h", "--wat"],
            vec!["--key-file", "/k", "--home", "/h"],
        ] {
            assert!(HelperArgs::parse(&os(&bad)).is_err(), "{bad:?}");
        }
    }
}
