// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where the release check, the signed files and the downloads are read from. In a release build these are GitHub's. A test-only
//! build (the `test-release-source` feature, which release builds refuse) reads the same paths from a local origin given to the
//! compiler (`agentmux_common::test_release_source`); everything after the address is the same code.

#[cfg(not(feature = "test-release-source"))]
mod place {
    pub const API: &str = "https://api.github.com/repos/agentmuxai/agentmux/releases/latest";
    pub const LATEST_PAGE: &str = "https://github.com/agentmuxai/agentmux/releases/latest";
    pub const TAG_PAGE: &str = "https://github.com/agentmuxai/agentmux/releases/tag/";
    pub const DOWNLOAD: &str = "https://github.com/agentmuxai/agentmux/releases/download/";
    pub const FLOOR_FILE: &str = "https://raw.githubusercontent.com/agentmuxai/agentmux/";
}

#[cfg(feature = "test-release-source")]
mod place {
    pub const API: &str = concat!(env!("AGENTMUX_TEST_RELEASE_ORIGIN"), "/agentmux-test-release-source/api/releases/latest");
    pub const LATEST_PAGE: &str = concat!(env!("AGENTMUX_TEST_RELEASE_ORIGIN"), "/agentmux-test-release-source/web/releases/latest");
    pub const TAG_PAGE: &str = concat!(env!("AGENTMUX_TEST_RELEASE_ORIGIN"), "/agentmux-test-release-source/web/releases/tag/");
    pub const DOWNLOAD: &str = concat!(env!("AGENTMUX_TEST_RELEASE_ORIGIN"), "/agentmux-test-release-source/web/releases/download/");
    pub const FLOOR_FILE: &str = concat!(env!("AGENTMUX_TEST_RELEASE_ORIGIN"), "/agentmux-test-release-source/raw/");
}

pub(crate) use place::{API, DOWNLOAD, FLOOR_FILE, LATEST_PAGE, TAG_PAGE};

#[cfg(all(test, not(feature = "test-release-source")))]
mod tests {
    use super::*;

    #[test]
    fn a_release_build_reads_only_githubs_addresses() {
        for url in [API, LATEST_PAGE, TAG_PAGE, DOWNLOAD, FLOOR_FILE] {
            assert!(url.starts_with("https://") && (url.contains("github.com/") || url.contains("githubusercontent.com/")), "{url}");
            assert!(!url.contains("test-release-source"), "{url}");
        }
    }
}
