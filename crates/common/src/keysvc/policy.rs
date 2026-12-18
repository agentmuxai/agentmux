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

    /// What the process's mitigation policies, as Windows reports their flag words, add up to. `native_64` is true for a
    /// 64-bit process on 64-bit Windows, where data execution prevention is always on and has no policy to read.
    /// Anything not asked for, or not readable (pass 0), counts as absent.
    ///   dep: bit 0 is enabled. aslr: bit 0 bottom-up and bit 2 high-entropy randomization. dynamic: bit 0 prohibits
    ///   dynamic code and bits 1 and 2 (a thread may opt out, another process may relax it) are clear. extension: bit 0
    ///   disables extension points. image: bit 0 no remote images and bit 1 no images from low-integrity locations (the
    ///   system-folder preference, bit 2, only orders the search and is not counted).
    pub fn from_policy_flags(native_64: bool, dep: u32, aslr: u32, dynamic: u32, extension: u32, image: u32) -> Protections {
        Protections {
            data_execution_prevention: native_64 || dep & 1 != 0,
            address_randomization: aslr & 0b101 == 0b101,
            no_dynamic_code: dynamic & 0b111 == 0b001,
            extension_points_off: extension & 1 != 0,
            safe_image_loading: image & 0b011 == 0b011,
        }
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
            "not-launcher-child" => "the server was not started by AgentMux's own launcher",
            "not-suspended" => "the server had already started running when it was registered",
            "outside-install" => "the server is not in the folder AgentMux is installed in",
            "already-registered" => "this launcher has already registered a server that is still running",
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

/// Whether an image's file name is the launcher that starts the server.
fn is_launcher_image(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "agentmux.exe" | "agentmux-launcher.exe")
}

/// Who is being judged. The server is judged on every rule when it asks for the key. The launcher is judged on who it is
/// and where it runs when it registers a server, and the child it registers on who it is before it has run anything:
/// neither has been started by the service or set its protections yet, so those two rules are not asked of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Server,
    Launcher,
    Child,
}

pub fn decide(rules: &Rules, caller: &Caller) -> Verdict {
    decide_as(Role::Server, rules, caller)
}

pub fn decide_as(role: Role, rules: &Rules, caller: &Caller) -> Verdict {
    let refuse = |r: Rule| Verdict::Refuse(r);
    let image_ok = if role == Role::Launcher { is_launcher_image(&caller.image_name) } else { is_server_image(&caller.image_name) };
    if !image_ok {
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
    if role == Role::Server && !caller.started_by_service {
        return refuse(Rule::StartedByService);
    }
    if !caller.same_session {
        return refuse(Rule::Session);
    }
    if caller.debugger_attached {
        return refuse(Rule::Debugger);
    }
    if role == Role::Server && !caller.protections.complete() {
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
    fn the_launcher_is_judged_without_the_service_and_protection_rules() {
        let mut c = caller();
        c.image_name = "agentmux.exe".into();
        c.started_by_service = false;
        c.protections.no_dynamic_code = false;
        assert_eq!(decide_as(Role::Launcher, &rules(), &c), Verdict::Allow);
        assert_eq!(decide(&rules(), &c), Verdict::Refuse(Rule::Image));
        c.signature_valid = false;
        assert_eq!(decide_as(Role::Launcher, &rules(), &c), Verdict::Refuse(Rule::Signature));
    }

    #[test]
    fn a_server_image_is_not_a_launcher_and_a_launcher_is_not_a_server() {
        let server = caller();
        assert_eq!(decide_as(Role::Launcher, &rules(), &server), Verdict::Refuse(Rule::Image));
        let mut other = caller();
        other.image_name = "agentmux-mcp.exe".into();
        assert_eq!(decide_as(Role::Launcher, &rules(), &other), Verdict::Refuse(Rule::Image));
    }

    #[test]
    fn a_child_is_judged_as_a_server_before_it_has_started_or_set_anything() {
        let mut c = caller();
        c.started_by_service = false;
        c.protections.address_randomization = false;
        assert_eq!(decide_as(Role::Child, &rules(), &c), Verdict::Allow);
        c.version = Version([0, 60, 1, 0]);
        assert_eq!(decide_as(Role::Child, &rules(), &c), Verdict::Refuse(Rule::VersionFloor));
        c.image_name = "agentmux.exe".into();
        assert_eq!(decide_as(Role::Child, &rules(), &c), Verdict::Refuse(Rule::Image));
    }

    #[test]
    fn the_policy_flag_words_add_up_to_the_protections() {
        assert_eq!(Protections::from_policy_flags(true, 0, 0b101, 1, 1, 0b011), Protections::ALL);
        assert_eq!(Protections::from_policy_flags(false, 1, 0b101, 1, 1, 0b011), Protections::ALL);
        let none = Protections::from_policy_flags(false, 0, 0, 0, 0, 0);
        assert!(!none.data_execution_prevention && !none.address_randomization && !none.no_dynamic_code);
        assert!(!none.extension_points_off && !none.safe_image_loading);
    }

    #[test]
    fn a_policy_with_only_part_of_what_is_asked_is_not_enough() {
        assert!(!Protections::from_policy_flags(true, 0, 0b001, 1, 1, 0b101).address_randomization);
        assert!(!Protections::from_policy_flags(true, 0, 0b100, 1, 1, 0b101).address_randomization);
        assert!(!Protections::from_policy_flags(true, 0, 0b101, 1, 1, 0b001).safe_image_loading);
        assert!(!Protections::from_policy_flags(true, 0, 0b101, 1, 1, 0b100).safe_image_loading);
        assert!(!Protections::from_policy_flags(true, 0, 0b101, 1, 1, 0b101).safe_image_loading, "the search-order bit is not the second bit");
        assert!(Protections::from_policy_flags(true, 0, 0b101, 1, 1, 0b111).safe_image_loading);
    }

    #[test]
    fn dynamic_code_is_prohibited_only_when_nothing_can_opt_out_or_relax_it() {
        for (flags, prohibited) in [(0b001, true), (0b011, false), (0b101, false), (0b111, false), (0b000, false), (0b010, false)] {
            assert_eq!(Protections::from_policy_flags(true, 0, 0b101, flags, 1, 0b011).no_dynamic_code, prohibited, "{flags:03b}");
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
