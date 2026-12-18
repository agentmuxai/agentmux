// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a caller may have the key (spec section 3, "Who is asking"). The service reads these facts about the process
//! on the pipe from Windows and asks [`decide`]; the decision is a pure function of them, so each rule is tested alone and
//! the same on every platform. A refusal names the rule that failed, first in the order below, and nothing more.

use super::version::Version;

/// What the process is protected with at its start. The server asks for all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Protections {
    pub data_execution_prevention: bool,
    pub address_randomization: bool,
    pub no_dynamic_code: bool,
    pub extension_points_off: bool,
    pub safe_image_loading: bool,
}

impl Protections {
    pub const ALL: Protections = Protections { data_execution_prevention: true, address_randomization: true, no_dynamic_code: true, extension_points_off: true, safe_image_loading: true };

    fn complete(self) -> bool {
        self == Protections::ALL
    }
}

/// The facts about the process that connected.
#[derive(Debug, Clone)]
pub struct Caller {
    /// The file name of its image, as the kernel reports it (no folder).
    pub image_name: String,
    /// Whether the image's Authenticode signature verifies.
    pub signature_valid: bool,
    /// The signer's subject name, and the product name in the file's version resource.
    pub signer: String,
    pub product: String,
    /// Whether this is the process the service started for this user's session (and still holds).
    pub started_by_service: bool,
    /// Whether it runs in the interactive session of the user the pipe says is asking, with no remote process in between.
    pub same_session: bool,
    pub debugger_attached: bool,
    pub protections: Protections,
    pub version: Version,
}

/// What the service holds to compare with.
#[derive(Debug, Clone)]
pub struct Rules {
    /// The company's publisher identity, compiled into the service.
    pub publisher: String,
    pub product: String,
    pub floor: Version,
}

/// The rules, in the order they are looked at. `name` is what a refusal says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Image,
    Signature,
    Publisher,
    Product,
    StartedByService,
    Session,
    Debugger,
    Protections,
    VersionFloor,
}

impl Rule {
    pub fn name(self) -> &'static str {
        match self {
            Rule::Image => "image",
            Rule::Signature => "signature",
            Rule::Publisher => "publisher",
            Rule::Product => "product",
            Rule::StartedByService => "started-by-service",
            Rule::Session => "session",
            Rule::Debugger => "debugger",
            Rule::Protections => "protections",
            Rule::VersionFloor => "version-floor",
        }
    }

    /// What `agentmux doctor` and the panel tell the person, from the rule's name alone.
    pub fn words(name: &str) -> &'static str {
        match name {
            "image" => "the program asking is not AgentMux's server",
            "signature" => "the program asking is not signed, or its signature does not check",
            "publisher" | "product" => "the program asking is not signed by AgentMux Corp",
            "started-by-service" => "the server was not started by the key service",
            "session" => "the server is not in this user's own session",
            "debugger" => "a debugger is attached to the server",
            "protections" => "the server is not running with the protections it asks for",
            "version-floor" => "this AgentMux is older than the key service allows: update it",
            _ => "the key service refused this program",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Refuse(Rule),
}

/// Whether an image's file name is a server of ours: `agentmux-srv-<anything>.exe`, with no folder.
fn is_server_image(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("agentmux-srv-") && lower.ends_with(".exe") && !name.contains(['\\', '/', ':'])
}

pub fn decide(rules: &Rules, caller: &Caller) -> Verdict {
    let refuse = |r: Rule| Verdict::Refuse(r);
    if !is_server_image(&caller.image_name) {
        return refuse(Rule::Image);
    }
    if !caller.signature_valid {
        return refuse(Rule::Signature);
    }
    if !caller.signer.eq_ignore_ascii_case(&rules.publisher) || rules.publisher.is_empty() {
        return refuse(Rule::Publisher);
    }
    if !caller.product.eq_ignore_ascii_case(&rules.product) || rules.product.is_empty() {
        return refuse(Rule::Product);
    }
    if !caller.started_by_service {
        return refuse(Rule::StartedByService);
    }
    if !caller.same_session {
        return refuse(Rule::Session);
    }
    if caller.debugger_attached {
        return refuse(Rule::Debugger);
    }
    if !caller.protections.complete() {
        return refuse(Rule::Protections);
    }
    if caller.version < rules.floor {
        return refuse(Rule::VersionFloor);
    }
    Verdict::Allow
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        Rules { publisher: "AgentMux Corp".into(), product: "AgentMux".into(), floor: Version([0, 60, 80, 0]) }
    }

    fn caller() -> Caller {
        Caller {
            image_name: "agentmux-srv-0.60.83-windows.x64.exe".into(),
            signature_valid: true,
            signer: "AgentMux Corp".into(),
            product: "AgentMux".into(),
            started_by_service: true,
            same_session: true,
            debugger_attached: false,
            protections: Protections::ALL,
            version: Version([0, 60, 83, 0]),
        }
    }

    #[test]
    fn the_signed_server_the_service_started_is_allowed() {
        assert_eq!(decide(&rules(), &caller()), Verdict::Allow);
    }

    #[test]
    fn each_rule_refuses_alone_and_names_itself() {
        let cases: Vec<(Rule, Box<dyn Fn(&mut Caller)>)> = vec![
            (Rule::Image, Box::new(|c| c.image_name = "agentmux.exe".into())),
            (Rule::Signature, Box::new(|c| c.signature_valid = false)),
            (Rule::Publisher, Box::new(|c| c.signer = "Someone Else".into())),
            (Rule::Product, Box::new(|c| c.product = "Other".into())),
            (Rule::StartedByService, Box::new(|c| c.started_by_service = false)),
            (Rule::Session, Box::new(|c| c.same_session = false)),
            (Rule::Debugger, Box::new(|c| c.debugger_attached = true)),
            (Rule::Protections, Box::new(|c| c.protections.no_dynamic_code = false)),
            (Rule::VersionFloor, Box::new(|c| c.version = Version([0, 60, 79, 99]))),
        ];
        for (rule, change) in cases {
            let mut c = caller();
            change(&mut c);
            assert_eq!(decide(&rules(), &c), Verdict::Refuse(rule), "{}", rule.name());
        }
    }

    #[test]
    fn each_protection_is_needed() {
        for i in 0..5 {
            let mut c = caller();
            let p = &mut c.protections;
            match i {
                0 => p.data_execution_prevention = false,
                1 => p.address_randomization = false,
                2 => p.no_dynamic_code = false,
                3 => p.extension_points_off = false,
                _ => p.safe_image_loading = false,
            }
            assert_eq!(decide(&rules(), &c), Verdict::Refuse(Rule::Protections), "protection {i}");
        }
    }

    #[test]
    fn an_image_that_looks_like_the_server_but_is_not_a_bare_file_name_is_refused() {
        for name in ["agentmux-srv-1.exe.txt", "C:\\x\\agentmux-srv-1.exe", "x/agentmux-srv-1.exe", "my-agentmux-srv-1.exe", "agentmux-srv.exe"] {
            let mut c = caller();
            c.image_name = name.into();
            assert_eq!(decide(&rules(), &c), Verdict::Refuse(Rule::Image), "{name}");
        }
        let mut upper = caller();
        upper.image_name = "AGENTMUX-SRV-0.60.83.EXE".into();
        assert_eq!(decide(&rules(), &upper), Verdict::Allow);
    }

    #[test]
    fn a_rule_set_with_no_publisher_or_product_allows_nobody() {
        let mut r = rules();
        r.publisher = String::new();
        let mut c = caller();
        c.signer = String::new();
        assert_eq!(decide(&r, &c), Verdict::Refuse(Rule::Publisher));
        let mut r = rules();
        r.product = String::new();
        let mut c = caller();
        c.product = String::new();
        assert_eq!(decide(&r, &c), Verdict::Refuse(Rule::Product));
    }

    #[test]
    fn the_floor_itself_is_allowed_and_every_rule_has_words_for_the_person() {
        let mut c = caller();
        c.version = rules().floor;
        assert_eq!(decide(&rules(), &c), Verdict::Allow);
        for r in [Rule::Image, Rule::Signature, Rule::Publisher, Rule::Product, Rule::StartedByService, Rule::Session, Rule::Debugger, Rule::Protections, Rule::VersionFloor] {
            assert!(!Rule::words(r.name()).contains("refused this program"), "{}", r.name());
        }
    }
}
