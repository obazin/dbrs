//! The version of a CLI, which [`super::cli`] asks for before it gives the CLI
//! a file: an engine names the oldest it can rely on.

use std::fmt;

/// Its major, minor and patch numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// The one that starts what a CLI prints: `3.54.0 2026-04-09 …`,
    /// `v1.5.5 (Variegata) …`. What follows the digits of a number, as in
    /// `v1.6.0-dev12`, is left out, and a missing patch number is 0.
    pub fn read(printed: &str) -> Option<Version> {
        let word = printed.split_whitespace().next()?;
        let mut numbers = word
            .strip_prefix('v')
            .unwrap_or(word)
            .split('.')
            .map(|part| {
                let end = part.find(|character: char| !character.is_ascii_digit());
                part[..end.unwrap_or(part.len())].parse().ok()
            });
        let (major, minor) = (numbers.next()??, numbers.next()??);
        Some(Version(major, minor, numbers.next().unwrap_or(Some(0))?))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let Version(major, minor, patch) = self;
        write!(formatter, "{major}.{minor}.{patch}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_read_from_what_either_cli_prints() {
        let read = |printed| Version::read(printed).map(|version| version.to_string());
        assert_eq!(read("3.54.0 2026-04-09 11:41").as_deref(), Some("3.54.0"));
        assert_eq!(
            read("v1.5.5 (Variegata) d8cdaa33fd").as_deref(),
            Some("1.5.5")
        );
        assert_eq!(read("v1.6.0-dev12 (Development)").as_deref(), Some("1.6.0"));
        assert_eq!(read("3.53").as_deref(), Some("3.53.0"));
        for printed in [
            "",
            "3",
            "v1",
            "v1.x.3",
            "1.2.x",
            "a shell",
            "99999999999.1.1",
        ] {
            assert_eq!(read(printed), None, "{printed}");
        }
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(Version(1, 5, 10) > Version(1, 5, 3));
        assert!(Version(3, 8, 2) < Version(3, 53, 0));
    }
}
