//! The banned-domains list, from 90DNS's Nintendo blocklist: the
//! Unbound conf is fetched at startup, a ban file on disk keeps the
//! working copy, and an embedded fallback covers the first run.
//! `update` performs the conditional fetch and swaps the live list;
//! the app resolves the file path and hands over the live Arc.

use crate::runner::fetch::{Fetch, Fetched};
use nx2_station::dns::{DnsRule, is_plain_domain};
use std::path::Path;
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::atomic::AtomicBool;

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

/// Refresh the ban list from 90DNS: a conditional GET of the Unbound
/// conf, its domains written to `file` and swapped into `live`.
/// Returns the ETag to store, or `None` when nothing changed: a 304,
/// a fetch or write error, a body that is not UTF-8 or one that holds
/// no valid domain leaves the file and the live list untouched, so a
/// failed update is never worse than no update.
pub fn update(
    fetch: &dyn Fetch,
    etag: &str,
    file: &Path,
    live: &Arc<RwLock<Vec<DnsRule>>>,
) -> Option<String> {
    // An empty stored ETag means none: the GET goes unconditional.
    let stored = (!etag.is_empty()).then_some(etag);
    // The startup update is never cancelled; the flag only exists so
    // the shared Fetch signature is honoured.
    let stop = Arc::new(AtomicBool::new(false));
    let fetched = fetch.get(BANNED_URL, stored, &stop).ok()?;
    let Fetched::Body { bytes, etag } = fetched else {
        // A 304: the stored copy is still current.
        return None;
    };
    let text = String::from_utf8(bytes).ok()?;
    let zones = parse_unbound_zones(&text);
    if zones.is_empty() {
        return None;
    }
    let rules: Vec<DnsRule> = zones
        .into_iter()
        .map(|pattern| DnsRule {
            pattern,
            subdomains: true,
        })
        .collect();
    // The config dir may not exist yet on a first run; a failure here
    // fails the update before anything is touched in memory.
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    std::fs::write(file, ban_file_text(&rules)).ok()?;
    // Scoped: the guard is released before the caller sees the result.
    {
        *live.write().unwrap_or_else(|p| p.into_inner()) = rules;
    }
    // A body without an ETag still updates: the empty string means
    // none stored, so the next startup fetches unconditionally again.
    Some(etag.unwrap_or_default())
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
        // Git may check out the asset with CRLF on Windows.
        let committed = include_str!("../assets/banned-fallback.txt").replace("\r\n", "\n");
        assert_eq!(ban_file_text(&fallback()), committed);
    }

    use crate::runner::fetch::{Fetch, Fetched, HttpClient};
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::sync::{Arc, RwLock, atomic::AtomicBool};

    /// A realistic excerpt of the 90DNS Unbound conf: the probes, some
    /// plain domains with their local-data lines and a wildcard.
    const CONF: &str = "local-zone: \"0.0.0.0\" redirect\n\
                         local-data: \"0.0.0.0 A 0.0.0.0\"\n\
                         local-zone: \"conntest.nintendowifi.net\" redirect\n\
                         local-data: \"conntest.nintendowifi.net A 95.216.149.205\"\n\
                         local-zone: \"nintendo.com\" redirect\n\
                         local-data: \"nintendo.com A 0.0.0.0\"\n\
                         local-zone: \"90dns.test\" redirect\n\
                         local-data: \"90dns.test A 95.216.149.205\"\n\
                         local-zone: \"*.telemetry.example\" redirect\n\
                         local-zone: \"nintendo.net\" redirect\n\
                         local-data: \"nintendo.net A 0.0.0.0\"\n";

    /// The rules the excerpt above parses to, in file order.
    fn conf_rules() -> Vec<DnsRule> {
        vec![
            ban("conntest.nintendowifi.net"),
            ban("nintendo.com"),
            ban("nintendo.net"),
        ]
    }

    /// Scripted fetcher: one canned answer, recording the ETag it was
    /// asked to send. `update` performs a single GET.
    struct FakeFetch {
        result: Result<Fetched, String>,
        seen_etags: RefCell<Vec<Option<String>>>,
    }

    impl FakeFetch {
        fn new(result: Result<Fetched, String>) -> Self {
            FakeFetch {
                result,
                seen_etags: RefCell::new(Vec::new()),
            }
        }
    }

    impl Fetch for FakeFetch {
        fn get(
            &self,
            _url: &str,
            etag: Option<&str>,
            _stop: &Arc<AtomicBool>,
        ) -> Result<Fetched, String> {
            self.seen_etags.borrow_mut().push(etag.map(str::to_string));
            self.result.clone()
        }
    }

    /// A scratch file standing in for the config dir's ban file,
    /// already holding `text` before the update runs.
    fn scratch_ban_file(tag: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "nx2station-ban-{tag}-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn a_fetched_conf_becomes_the_ban_file_and_the_live_list() {
        let fetch = FakeFetch::new(Ok(Fetched::Body {
            bytes: CONF.as_bytes().to_vec(),
            etag: Some("\"conf-2\"".into()),
        }));
        let file = scratch_ban_file("applied", "# a stale ban file\nold.example\n");
        let live = Arc::new(RwLock::new(fallback()));
        let etag = update(&fetch, "\"conf-1\"", &file, &live);
        // The conditional GET carried the stored ETag.
        assert_eq!(fetch.seen_etags.borrow()[0].as_deref(), Some("\"conf-1\""));
        // The new ETag is returned for the next conditional fetch.
        assert_eq!(etag.as_deref(), Some("\"conf-2\""));
        // The file carries the shared header above the parsed domains,
        // probes and wildcards dropped, in file order.
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            ban_file_text(&conf_rules())
        );
        // The live list was swapped under the lock.
        assert_eq!(*live.read().unwrap(), conf_rules());
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_not_modified_conf_leaves_the_file_and_the_live_list_alone() {
        let fetch = FakeFetch::new(Ok(Fetched::NotModified));
        let file = scratch_ban_file("current", "# the current ban file\nnintendo.com\n");
        let before = std::fs::read_to_string(&file).unwrap();
        let live = Arc::new(RwLock::new(fallback()));
        let before_rules = live.read().unwrap().clone();
        assert_eq!(update(&fetch, "\"conf-1\"", &file, &live), None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        assert_eq!(*live.read().unwrap(), before_rules);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_failed_fetch_leaves_everything_as_it_was() {
        let fetch = FakeFetch::new(Err("GET https://gitlab.com/: unreachable".into()));
        let file = scratch_ban_file("error", "# the current ban file\n");
        let before = std::fs::read_to_string(&file).unwrap();
        let live = Arc::new(RwLock::new(fallback()));
        let before_rules = live.read().unwrap().clone();
        // An empty stored ETag means none: the GET went unconditional.
        assert_eq!(update(&fetch, "", &file, &live), None);
        assert_eq!(fetch.seen_etags.borrow()[0], None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        assert_eq!(*live.read().unwrap(), before_rules);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_conf_without_any_valid_domain_is_ignored() {
        let fetch = FakeFetch::new(Ok(Fetched::Body {
            bytes: b"local-zone: \"0.0.0.0\" redirect\n\
                    local-zone: \"90dns.test\" redirect\n"
                .to_vec(),
            etag: Some("\"probes-only\"".into()),
        }));
        let file = scratch_ban_file("empty", "# the current ban file\n");
        let before = std::fs::read_to_string(&file).unwrap();
        let live = Arc::new(RwLock::new(fallback()));
        let before_rules = live.read().unwrap().clone();
        assert_eq!(update(&fetch, "\"conf-1\"", &file, &live), None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        assert_eq!(*live.read().unwrap(), before_rules);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_body_that_is_not_utf8_is_ignored() {
        let fetch = FakeFetch::new(Ok(Fetched::Body {
            bytes: vec![0xff, 0xfe, 0x00],
            etag: Some("\"binary\"".into()),
        }));
        let file = scratch_ban_file("binary", "# the current ban file\n");
        let before = std::fs::read_to_string(&file).unwrap();
        let live = Arc::new(RwLock::new(fallback()));
        let before_rules = live.read().unwrap().clone();
        assert_eq!(update(&fetch, "", &file, &live), None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        assert_eq!(*live.read().unwrap(), before_rules);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn an_applied_conf_without_an_etag_returns_an_empty_one() {
        let fetch = FakeFetch::new(Ok(Fetched::Body {
            bytes: CONF.as_bytes().to_vec(),
            etag: None,
        }));
        let file = scratch_ban_file("no-etag", "# the current ban file\n");
        let live = Arc::new(RwLock::new(Vec::new()));
        // The list is applied; the empty ETag means the next startup
        // fetches unconditionally again.
        assert_eq!(update(&fetch, "", &file, &live).as_deref(), Some(""));
        assert_eq!(*live.read().unwrap(), conf_rules());
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_ban_file_that_cannot_be_written_leaves_the_live_list_alone() {
        let fetch = FakeFetch::new(Ok(Fetched::Body {
            bytes: CONF.as_bytes().to_vec(),
            etag: Some("\"conf-2\"".into()),
        }));
        // A scratch file stands in the way of the target directory, so
        // the step between the fetch and the swap fails.
        let blocker = scratch_ban_file("blocker", "");
        let file = blocker.join("banned-domains.txt");
        let live = Arc::new(RwLock::new(fallback()));
        let before_rules = live.read().unwrap().clone();
        assert_eq!(update(&fetch, "", &file, &live), None);
        // The write failed before the swap: the live list stays as it
        // was, and no half-updated file appears.
        assert_eq!(*live.read().unwrap(), before_rules);
        assert!(!file.exists());
        std::fs::remove_file(&blocker).unwrap();
    }

    /// Real network: run with
    /// `cargo test --locked -- --ignored ban_update_real_network`.
    /// The scratch directory stands in for the config dir, so the
    /// user's real ban file is never touched.
    #[test]
    #[ignore]
    fn ban_update_real_network() {
        let fetch = HttpClient::new();
        let dir = std::env::temp_dir().join(format!("nx2station-ban-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("banned-domains.txt");
        let live = Arc::new(RwLock::new(Vec::new()));
        let etag = update(&fetch, "", &file, &live).expect("the conf fetched and applied");
        let rules = live.read().unwrap().clone();
        eprintln!("real ban-list etag: {etag}, {} domains", rules.len());
        assert!(rules.len() >= 43, "the pinned fallback holds 43 domains");
        assert!(rules.iter().all(|rule| rule.subdomains));
        assert_eq!(
            load_ban_file(&std::fs::read_to_string(&file).unwrap()),
            rules
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
