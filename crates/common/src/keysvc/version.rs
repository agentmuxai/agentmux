// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A program's file version (four numbers, as Windows keeps them) and the floor below which the service gives no key.

use std::fmt;

/// `major.minor.patch.build`. A version of three numbers is read with a build of 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Version(pub [u32; 4]);

impl Version {
    pub fn parse(text: &str) -> Result<Version, String> {
        let parts: Vec<&str> = text.trim().split('.').collect();
        if parts.len() < 3 || parts.len() > 4 {
            return Err(format!("{text:?} is not a version of three or four numbers"));
        }
        let mut out = [0u32; 4];
        for (i, p) in parts.iter().enumerate() {
            out[i] = p.parse::<u32>().map_err(|_| format!("{text:?} is not a version of three or four numbers"))?;
        }
        Ok(Version(out))
    }

    /// The floor after a request to move it to `asked`: it only rises, never falls.
    pub fn raised(self, asked: Version) -> Version {
        self.max(asked)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d] = self.0;
        write!(f, "{a}.{b}.{c}.{d}")
    }
}

#[cfg(test)]
mod tests {
    use super::Version;

    #[test]
    fn three_or_four_numbers_parse_and_anything_else_does_not() {
        assert_eq!(Version::parse("0.60.83").unwrap(), Version([0, 60, 83, 0]));
        assert_eq!(Version::parse(" 1.2.3.4 ").unwrap(), Version([1, 2, 3, 4]));
        for bad in ["", "1", "1.2", "1.2.3.4.5", "1.x.3", "1.2.-3", "1..3"] {
            assert!(Version::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn versions_compare_by_number_not_by_text() {
        assert!(Version::parse("0.60.100").unwrap() > Version::parse("0.60.83").unwrap());
        assert!(Version::parse("1.0.0").unwrap() > Version::parse("0.99.99.99").unwrap());
    }

    #[test]
    fn the_floor_only_rises() {
        let floor = Version::parse("0.60.83").unwrap();
        assert_eq!(floor.raised(Version::parse("0.60.90").unwrap()), Version([0, 60, 90, 0]));
        assert_eq!(floor.raised(Version::parse("0.50.1").unwrap()), floor);
        assert_eq!(floor.to_string(), "0.60.83.0");
    }
}
