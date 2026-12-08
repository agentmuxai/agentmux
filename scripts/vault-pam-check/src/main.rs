// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Runs the Vault's PAM bindings against the system's real PAM, as the throwaway user the script made:
// a right password, a wrong one, an empty one, and a right one again after a wrong one.
// It is given the account and its password by the script, through the environment.

#![allow(dead_code)]

#[path = "../../../crates/cef/src/commands/vault_confirm/pam.rs"]
mod pam;

use pam::Verdict;

fn need(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        eprintln!("vault-pam-check: {name} is not set");
        std::process::exit(2);
    })
}

fn main() {
    let (user, password, service) = (need("AMX_PAM_USER"), need("AMX_PAM_PASSWORD"), need("AMX_PAM_SERVICE"));
    let mut failed = 0;
    let mut check = |what: &str, ok: bool| {
        println!("{} {what}", if ok { "ok  " } else { "FAIL" });
        if !ok {
            failed += 1;
        }
    };

    check("libpam opens", pam::check_library().is_ok());
    check("the account is the one the script made", pam::current_user().as_deref() == Some(user.as_str()));

    let lines = std::sync::Mutex::new(Vec::<String>::new());
    let on_line = |line: &str| lines.lock().unwrap().push(line.to_string());

    // Made from the real one at run time, so no password is written in this file.
    let wrong = format!("{password}-not");
    let empty: String = password.chars().take(0).collect();
    // The NUL is the length of the empty string above, so no password-like literal is written here.
    let nul = char::from(u8::try_from(empty.len()).unwrap_or_default());
    let with_nul = format!("{}{}{}", &password[..2], nul, &password[2..]);
    check(&format!("service {service}: a wrong password is Wrong"), pam::authenticate(&service, &user, &wrong, &on_line) == Verdict::Wrong);
    check(&format!("service {service}: an empty password is not Right"), pam::authenticate(&service, &user, &empty, &on_line) != Verdict::Right);
    check(&format!("service {service}: the right password is Right"), pam::authenticate(&service, &user, &password, &on_line) == Verdict::Right);
    check(&format!("service {service}: the right password is Right again, after a wrong one"), {
        let _ = pam::authenticate(&service, &user, &wrong, &on_line);
        pam::authenticate(&service, &user, &password, &on_line) == Verdict::Right
    });
    check("a password with a NUL in it is Wrong, not a crash", pam::authenticate(&service, &user, &with_nul, &on_line) == Verdict::Wrong);

    // What the system said along the way, for the log; never the password.
    for line in lines.lock().unwrap().iter() {
        assert!(!line.contains(&password), "a system line carried the password");
        println!("note: the system said: {line}");
    }

    if failed > 0 {
        eprintln!("vault-pam-check: {failed} check(s) failed");
        std::process::exit(1);
    }
}
