// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Sites where one click can change an account or pay for something, and where no button's label can be
//! trusted to say so: cloud consoles, the admin pages of a Google or Microsoft account, and the places a
//! domain is registered or pointed. On these an agent's click on anything but a link asks the person first,
//! whatever the button is called (the CEF host's `check_click` reads this).
//!
//! The list names a host and everything under it (`console.aws.amazon.com` holds `eu-west-1.console.aws.amazon.com`).
//! It is not a promise about every site: a bank, or a registrar that is not named here, is covered by the
//! words a click's name holds (`scripts/click_label.js`) and by the payment rule, and is added here when one is found.

/// The hosts, each with its subdomains.
const HOSTS: [&str; 17] = [
    // AWS, in its partitions.
    "console.aws.amazon.com",
    "console.amazonaws-us-gov.com",
    "console.amazonaws.cn",
    // Google Cloud, Firebase and the Workspace admin.
    "console.cloud.google.com",
    "console.firebase.google.com",
    "admin.google.com",
    // Azure and the Microsoft admin centres.
    "portal.azure.com",
    "entra.microsoft.com",
    "admin.microsoft.com",
    "security.microsoft.com",
    // DNS and domains.
    "dash.cloudflare.com",
    "domains.google.com",
    "domains.squarespace.com",
    "dcc.godaddy.com",
    "account.godaddy.com",
    "ap.www.namecheap.com",
    "porkbun.com",
];

/// Is `url` a page of one of the sites above? A host is matched whole (`xconsole.aws.amazon.com` is not
/// `console.aws.amazon.com`), in any case, over `https` or `http`.
pub fn is_high_stakes(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url.trim()) else { return false };
    if u.scheme() != "https" && u.scheme() != "http" {
        return false;
    }
    let Some(host) = u.host_str() else { return false };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    HOSTS.iter().any(|h| host == *h || host.strip_suffix(h).is_some_and(|rest| rest.ends_with('.')))
}

#[cfg(test)]
mod tests {
    use super::is_high_stakes;

    #[test]
    fn a_console_and_its_regional_hosts_are_high_stakes() {
        for url in [
            "https://console.aws.amazon.com/cloudformation/home?region=us-east-1#/stacks",
            "https://us-east-1.console.aws.amazon.com/cloudformation/home?region=us-east-1#/stacks/changesets",
            "https://eu-west-1.console.aws.amazon.com/",
            "https://CONSOLE.AWS.AMAZON.COM./",
            "https://console.cloud.google.com/compute",
            "https://portal.azure.com/#home",
            "https://dash.cloudflare.com/",
            "https://admin.google.com/ac/home",
        ] {
            assert!(is_high_stakes(url), "{url}");
        }
    }

    #[test]
    fn a_lookalike_a_docs_site_and_a_page_with_no_host_are_not() {
        for url in [
            "https://xconsole.aws.amazon.com/",
            "https://console.aws.amazon.com.evil.example/",
            "https://evil.example/console.aws.amazon.com",
            "https://docs.aws.amazon.com/cloudformation/",
            "https://aws.amazon.com/",
            "https://example.com/",
            "about:blank",
            "data:text/html,console.aws.amazon.com",
            "file:///console.aws.amazon.com",
            "not a url",
            "",
        ] {
            assert!(!is_high_stakes(url), "{url}");
        }
    }
}
