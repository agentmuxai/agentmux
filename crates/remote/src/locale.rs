// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The character set a kept session's shell is given on the machine it runs on. A login over SSH can set no locale at
//! all, and a shell then takes its terminal for plain ASCII: macOS's bash drops what is typed outside it.

/// POSIX sh. When none of `LC_ALL`, `LC_CTYPE` and `LANG` is set (or all are empty), exports `LC_CTYPE` for a UTF-8
/// locale the machine has: only the character set, never the language or the formats. It never replaces a choice, and
/// sets nothing on a machine that lists no such locale. One line with no single quote, so it can travel as one word.
pub const UTF8_CTYPE_SH: &str = concat!(
    r#"if [ -z "$LC_ALL$LC_CTYPE$LANG" ]; then "#,
    r#"if [ "$(uname -s)" = Darwin ]; then LC_CTYPE=en_US.UTF-8; "#,
    r#"else for l in $(locale -a 2>/dev/null); do case $l in "#,
    r#"C.UTF-8|C.utf8) LC_CTYPE=C.UTF-8;; "#,
    r#"en_US.UTF-8|en_US.utf8) LC_CTYPE=${LC_CTYPE:-en_US.UTF-8};; "#,
    r#"esac; done; fi; "#,
    r#"[ -z "$LC_CTYPE" ] || export LC_CTYPE; fi"#,
);

/// The `LC_CTYPE` [`UTF8_CTYPE_SH`] gives a program started from this process, or `None` when it leaves things alone.
#[cfg(unix)]
pub fn utf8_ctype() -> Option<String> {
    let chosen = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|value| !value.is_empty()));
    if chosen {
        return None;
    }
    let script = format!("{UTF8_CTYPE_SH}; printf %s \"$LC_CTYPE\"");
    let out = std::process::Command::new("/bin/sh")
        .args(["-c", &script])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    let name = String::from_utf8(out.stdout).ok()?;
    (!name.is_empty()).then_some(name)
}

#[cfg(all(test, unix))]
mod tests {
    use super::UTF8_CTYPE_SH;

    /// What `LC_CTYPE` ends up as on a machine called `system` that lists `locales`, started with `env`.
    fn ctype(system: &str, locales: &str, env: &[(&str, &str)]) -> String {
        // Shell functions stand in for the two programs the script asks.
        let script = format!(
            "uname() {{ echo {system}; }}; locale() {{ printf '%s\\n' {locales}; }}; {UTF8_CTYPE_SH}; \
             printf %s \"$LC_CTYPE\""
        );
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .envs(env.iter().copied())
            .output()
            .expect("sh runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("a locale name")
    }

    #[test]
    fn a_machine_with_no_locale_gets_a_utf8_character_set_it_has() {
        assert_eq!(ctype("Darwin", "C", &[]), "en_US.UTF-8");
        assert_eq!(ctype("Linux", "C C.utf8 en_US.utf8 POSIX", &[]), "C.UTF-8");
        assert_eq!(ctype("Linux", "C en_US.utf8 POSIX", &[]), "en_US.UTF-8");
        assert_eq!(ctype("Linux", "C POSIX", &[]), "", "nothing it could name");
        assert_eq!(
            ctype("Linux", "C.utf8", &[("LANG", "")]),
            "C.UTF-8",
            "an empty value chooses nothing"
        );
    }

    #[test]
    fn a_locale_that_was_chosen_is_left_alone() {
        for var in ["LC_ALL", "LANG"] {
            assert_eq!(ctype("Linux", "C.utf8", &[(var, "C")]), "", "{var} chose");
        }
        assert_eq!(
            ctype("Darwin", "C", &[("LC_CTYPE", "ja_JP.eucJP")]),
            "ja_JP.eucJP"
        );
    }
}
