//! The banned-domains list, from 90DNS's Nintendo blocklist: the
//! Unbound conf is fetched at startup, a ban file on disk keeps the
//! working copy, and an embedded fallback covers the first run. These
//! helpers only turn text into rules; the app reads and writes files.

// The startup update cycle that calls into this module lands with the
// app wiring; until then the tests are the only callers.
#![allow(dead_code)]

use nx2_station::dns::{DnsRule, is_plain_domain};

/// 90DNS's Unbound configuration: the upstream source of the list.
pub const BANNED_URL: &str = "https://gitlab.com/a/90dns/-/raw/master/Unbound/90dns.conf";

/// Header written above every ban file, naming the list's source, its
/// extraction date and 90DNS's license. Comment lines, so the loader
/// ignores them like any other `#` line.
const HEADER: [&str; 3] = [
    "# Source: https://gitlab.com/a/90dns (Unbound/90dns.conf)",
    "# Extracted: 2026-11-20",
    "# 90DNS LICENSE: https://gitlab.com/a/90dns/-/blob/master/LICENSE",
];

/// Parse a ban file into rules: one entry per line, comments (`#`) and
/// blank lines ignored, entries trimmed and lowercased. Anything that
/// is not a plain domain (no `*`) is dropped, never fatal, and a
/// duplicate collapses onto its first occurrence. Every entry covers
/// the subdomains.
pub fn load_ban_file(text: &str) -> Vec<DnsRule> {
    let mut rules: Vec<DnsRule> = Vec::new();
    for line in text.lines() {
        let entry = line.trim().to_ascii_lowercase();
        if entry.starts_with('#') || !is_plain_domain(&entry) {
            continue;
        }
        if rules.iter().any(|rule| rule.pattern == entry) {
            continue;
        }
        rules.push(DnsRule {
            pattern: entry,
            subdomains: true,
        });
    }
    rules
}

/// Extract the domains of 90DNS's Unbound conf: every
/// `local-zone: "<domain>"` line, in file order. `local-data:` and any
/// other line is ignored; the conf's own probe entries (`0.0.0.0`,
/// `90dns.test`), wildcards and names that are not plain domains are
/// dropped; duplicates collapse.
pub fn parse_unbound_zones(text: &str) -> Vec<String> {
    let mut zones = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.trim_start().strip_prefix("local-zone:") else {
            continue;
        };
        // The conf quotes every name: the domain runs from the first
        // quote to the next one.
        let Some(domain) = rest
            .trim()
            .strip_prefix('"')
            .and_then(|quoted| quoted.split('"').next())
        else {
            continue;
        };
        let domain = domain.trim().to_ascii_lowercase();
        // The conf probes its own block with these two entries; they
        // are 90DNS's test names, not Nintendo domains.
        if domain == "0.0.0.0" || domain == "90dns.test" || !is_plain_domain(&domain) {
            continue;
        }
        if !zones.contains(&domain) {
            zones.push(domain);
        }
    }
    zones
}

/// The ban list embedded in the binary, used before the file on disk
/// has ever been updated.
pub fn fallback() -> Vec<DnsRule> {
    load_ban_file(include_str!("../assets/banned-fallback.txt"))
}

/// Render `rules` as a ban file: the shared header, then one domain
/// per line in order. The ban list holds plain lowercased domains and
/// the loader deduplicates, so the result reads back as the same rules.
pub fn ban_file_text(rules: &[DnsRule]) -> String {
    let mut text = String::new();
    for line in HEADER {
        text.push_str(line);
        text.push('\n');
    }
    for rule in rules {
        text.push_str(&rule.pattern);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One ban rule, as the loader builds them.
    fn ban(pattern: &str) -> DnsRule {
        DnsRule {
            pattern: pattern.into(),
            subdomains: true,
        }
    }

    #[test]
    fn the_upstream_source_is_the_90dns_unbound_conf() {
        assert_eq!(
            BANNED_URL,
            "https://gitlab.com/a/90dns/-/raw/master/Unbound/90dns.conf"
        );
    }

    #[test]
    fn ban_file_entries_are_trimmed_lowercased_and_deduplicated() {
        let text = "# 90DNS ban file\n\
                    \n\
                    \t  Nintendo.COM  \n\
                    nintendo.com\n\
                    # a comment between entries\n\
                    NINTENDO.NET\n\
                    nintendo.net\n";
        assert_eq!(
            load_ban_file(text),
            vec![ban("nintendo.com"), ban("nintendo.net")]
        );
    }

    #[test]
    fn ban_file_entries_that_are_not_plain_domains_are_dropped() {
        let text = "*.nintendo.net\n\
                    not a domain\n\
                    -nintendo.com\n\
                    nintendo..com\n\
                    # only comments below\n\
                    \n\
                    nintendo.com\n";
        assert_eq!(load_ban_file(text), vec![ban("nintendo.com")]);
    }

    #[test]
    fn a_comment_only_ban_file_yields_no_rules() {
        assert!(load_ban_file("").is_empty());
        assert!(load_ban_file("# one\n# two\n\n   \n").is_empty());
    }

    #[test]
    fn unbound_zones_keep_file_order_and_drop_noise_and_probes() {
        let text = "server:\n\
                    \tlocal-zone: \"0.0.0.0\" redirect\n\
                    \tlocal-data: \"0.0.0.0 A 0.0.0.0\"\n\
                    \tlocal-zone: \"conntest.nintendowifi.net\" redirect\n\
                    \tlocal-data: \"conntest.nintendowifi.net A 95.216.149.205\"\n\
                    \tlocal-zone: \"nintendo.com\" redirect\n\
                    \tlocal-data: \"nintendo.com A 0.0.0.0\"\n\
                    \tlocal-zone: \"nintendo.net\" redirect\n\
                    \tlocal-data: \"nintendo.net A 0.0.0.0\"\n\
                    \tlocal-zone: \"90dns.test\" redirect\n\
                    \tlocal-data: \"90dns.test A 95.216.149.205\"\n\
                    \tlocal-zone: \"nintendo.com\" redirect\n\
                    \tlocal-zone: \"*.telemetry.example\" redirect\n\
                    \tlocal-zone: \"not a domain\" redirect\n\
                    \tlocal-zone: nintendo.jp\n";
        assert_eq!(
            parse_unbound_zones(text),
            vec![
                "conntest.nintendowifi.net".to_owned(),
                "nintendo.com".to_owned(),
                "nintendo.net".to_owned(),
            ]
        );
    }

    #[test]
    fn the_fallback_holds_the_43_90dns_domains() {
        let rules = fallback();
        let patterns: Vec<&str> = rules.iter().map(|rule| rule.pattern.as_str()).collect();
        assert_eq!(patterns.len(), 43);
        assert!(
            rules
                .iter()
                .all(|rule| rule.subdomains && is_plain_domain(&rule.pattern))
        );
        assert!(
            patterns
                .iter()
                .all(|pattern| !pattern.bytes().any(|byte| byte.is_ascii_uppercase()))
        );
        assert!(patterns.contains(&"conntest.nintendowifi.net"));
        assert!(!patterns.iter().any(|pattern| pattern.contains('*')));
        assert!(!patterns.contains(&"0.0.0.0"));
        assert!(!patterns.contains(&"90dns.test"));
    }

    #[test]
    fn a_written_ban_file_reads_back_as_the_same_rules() {
        let rules = vec![ban("nintendo.com"), ban("conntest.nintendowifi.net")];
        assert_eq!(load_ban_file(&ban_file_text(&rules)), rules);
        // An empty list writes only the header, which loads back empty.
        assert_eq!(load_ban_file(&ban_file_text(&[])), Vec::<DnsRule>::new());
    }

    #[test]
    fn the_committed_fallback_is_exactly_what_the_writer_produces() {
        assert_eq!(
            ban_file_text(&fallback()),
            include_str!("../assets/banned-fallback.txt")
        );
    }
}
