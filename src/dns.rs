use std::net::Ipv4Addr;

pub const HOSTS: [&str; 4] = [
    "ctest.p01.ctest.srv.nintendo.net",
    "ctest-ipv6.p01.ctest.srv.nintendo.net",
    "ctest.cdn.nintendo.net",
    "conntest.nintendowifi.net",
];

pub fn is_local(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    HOSTS
        .iter()
        .any(|host| name == *host || name.ends_with(&format!(".{host}")))
}

/// A user-defined forwarding rule. A plain pattern (no `*`) matches only the
/// literal name, or every subdomain when `subdomains` is set; a `*` label
/// matches exactly one label and the flag is then ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsRule {
    pub pattern: String,
    pub subdomains: bool,
}

pub fn rule_matches(rule: &DnsRule, name: &str) -> bool {
    let pattern = rule.pattern.to_ascii_lowercase();
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if pattern.contains('*') {
        // A wildcard label covers exactly one label: the two shapes must line
        // up label by label, so `*.github.com` never reaches two labels deep.
        let pattern_labels: Vec<&str> = pattern.split('.').collect();
        let name_labels: Vec<&str> = name.split('.').collect();
        pattern_labels.len() == name_labels.len()
            && pattern_labels
                .iter()
                .zip(&name_labels)
                .all(|(p, n)| *p == "*" || *p == *n)
    } else if rule.subdomains {
        name == pattern || name.ends_with(&format!(".{pattern}"))
    } else {
        name == pattern
    }
}

/// Validate a rule pattern. Labels follow the same alphabet as `question`,
/// with `*` allowed only as an entire label of its own.
pub fn validate_rule(pattern: &str) -> Result<(), String> {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return Err("Motif vide".into());
    }
    if pattern.len() > 253 {
        return Err("Motif trop long".into());
    }
    for label in pattern.split('.') {
        if label.is_empty() {
            return Err("Label DNS invalide".into());
        }
        if label == "*" {
            continue;
        }
        if label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err("Label non pris en charge".into());
        }
    }
    Ok(())
}

/// True when the pattern is a valid plain domain with no wildcard, which
/// drives the subdomains checkbox in the UI.
pub fn is_plain_domain(pattern: &str) -> bool {
    validate_rule(pattern).is_ok() && !pattern.trim().contains('*')
}

/// Decode a single question. Compression is bounded to prevent pointer cycles.
pub fn question(packet: &[u8]) -> Result<(String, u16, u16), String> {
    if packet.len() < 12 || packet.len() > 4096 || packet[2] & 0xf8 != 0 || packet[4..6] != [0, 1] {
        return Err("En-tête DNS invalide".into());
    }
    let mut pos = 12;
    let mut end = None;
    let mut labels = Vec::new();
    let mut length = 1;
    for _ in 0..128 {
        let n = *packet.get(pos).ok_or("Nom DNS tronqué")?;
        if n & 0xc0 == 0xc0 {
            let next = *packet.get(pos + 1).ok_or("Pointeur tronqué")?;
            end.get_or_insert(pos + 2);
            pos = ((n as usize & 63) << 8) | next as usize;
            continue;
        }
        if n & 0xc0 != 0 {
            return Err("Label DNS invalide".into());
        }
        pos += 1;
        if n == 0 {
            let e = end.unwrap_or(pos);
            let tail = packet.get(e..e + 4).ok_or("Question tronquée")?;
            return Ok((
                labels.join("."),
                u16::from_be_bytes([tail[0], tail[1]]),
                u16::from_be_bytes([tail[2], tail[3]]),
            ));
        }
        length += n as usize + 1;
        if length > 255 {
            return Err("Nom DNS trop long".into());
        }
        let label = packet.get(pos..pos + n as usize).ok_or("Label tronqué")?;
        // Arbitrary binary labels are legal DNS, but not local hostnames.
        if !label
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
        {
            return Err("Label non pris en charge".into());
        }
        labels.push(String::from_utf8(label.to_vec()).map_err(|e| e.to_string())?);
        pos += n as usize;
    }
    Err("Boucle de compression DNS".into())
}

pub fn respond(packet: &[u8], address: Ipv4Addr) -> Result<Vec<u8>, String> {
    let (name, kind, class) = question(packet)?;
    let local = is_local(&name) && class == 1;
    let answer = local && kind == 1;
    let mut out = vec![
        packet[0],
        packet[1],
        0x80 | (packet[2] & 1) | if local { 4 } else { 0 },
        if local { 0 } else { 5 },
        0,
        1,
        0,
        u8::from(answer),
        0,
        0,
        0,
        0,
    ];
    if !name.is_empty() {
        for label in name.split('.') {
            out.push(label.len() as u8);
            out.extend(label.as_bytes());
        }
    }
    out.push(0);
    out.extend(kind.to_be_bytes());
    out.extend(class.to_be_bytes());
    if answer {
        out.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        out.extend(address.octets());
    }
    Ok(out)
}

/// Build the sinkhole reply for a banned name. The question is echoed and
/// A queries answer `0.0.0.0`, AAAA queries answer `::`, with class IN and
/// TTL 60; every other type gets a clean empty answer (rcode 0, no
/// records). An undecodable packet is an error, mirroring `respond`.
pub fn sinkhole(packet: &[u8]) -> Result<Vec<u8>, String> {
    let (name, kind, class) = question(packet)?;
    let answer = kind == 1 || kind == 28;
    let mut out = vec![
        packet[0],
        packet[1],
        0x80 | (packet[2] & 1),
        0,
        0,
        1,
        0,
        u8::from(answer),
        0,
        0,
        0,
        0,
    ];
    if !name.is_empty() {
        for label in name.split('.') {
            out.push(label.len() as u8);
            out.extend(label.as_bytes());
        }
    }
    out.push(0);
    out.extend(kind.to_be_bytes());
    out.extend(class.to_be_bytes());
    if answer {
        out.extend([0xc0, 12]);
        out.extend(kind.to_be_bytes());
        out.extend(class.to_be_bytes());
        out.extend([0, 0, 0, 60]);
        if kind == 1 {
            out.extend([0, 4]);
            out.extend([0; 4]); // 0.0.0.0
        } else {
            out.extend([0, 16]);
            out.extend([0; 16]); // ::
        }
    }
    Ok(out)
}

/// Build a SERVFAIL reply echoing the header of `packet`, with QR set and
/// rcode 2. The question is copied back when it can be decoded; an
/// undecodable packet gets a header-only reply.
pub fn servfail(packet: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 12];
    let n = packet.len().min(12);
    out[..n].copy_from_slice(&packet[..n]);
    out[2] = 0x80 | (out[2] & 1);
    out[3] = 0x02;
    out[4..12].fill(0);
    if let Ok((name, kind, class)) = question(packet) {
        out[4..6].copy_from_slice(&[0, 1]);
        for label in name.split('.') {
            out.push(label.len() as u8);
            out.extend(label.as_bytes());
        }
        out.push(0);
        out.extend(kind.to_be_bytes());
        out.extend(class.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_match_literals_subdomains_and_wildcards() {
        let rule = |p: &str, s: bool| DnsRule {
            pattern: p.into(),
            subdomains: s,
        };
        assert!(rule_matches(&rule("github.com", false), "github.com"));
        assert!(rule_matches(&rule("GitHub.com", false), "github.com."));
        assert!(!rule_matches(&rule("github.com", false), "api.github.com"));
        assert!(rule_matches(&rule("github.com", true), "a.b.github.com"));
        assert!(!rule_matches(&rule("github.com", true), "evilgithub.com"));
        assert!(rule_matches(&rule("*.github.com", false), "api.github.com"));
        assert!(!rule_matches(&rule("*.github.com", false), "github.com"));
        assert!(rule_matches(&rule("*.*.x.com", false), "a.b.x.com"));
        assert!(!rule_matches(&rule("*.*.x.com", false), "a.x.com"));
        assert!(!rule_matches(
            &rule("*.github.com", false),
            "a.b.github.com"
        ));
    }

    #[test]
    fn rule_validation_and_plain_domain_detection() {
        for ok in ["github.com", "*.github.com", "a_b.example.net", "*.*.x.com"] {
            assert!(validate_rule(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "  ",
            "*github.com",
            "a*.b.com",
            "-lead.com",
            "a..b",
            &"a".repeat(64),
            &format!("{}.com", "a".repeat(250)),
        ] {
            assert!(validate_rule(bad).is_err(), "{bad}");
        }
        assert!(is_plain_domain("github.com"));
        assert!(!is_plain_domain("*.github.com"));
    }

    #[test]
    fn servfail_echoes_the_header_with_rcode_two() {
        // A minimal valid query for a.b; assert QR bit, rcode 2, id echoed,
        // and that a 4-byte packet yields a 12-byte header-only reply.
        let mut query = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        query.extend([1, b'a', 1, b'b', 0, 0, 1, 0, 1]);
        let reply = servfail(&query);
        assert_eq!(reply.len(), query.len());
        assert_eq!(&reply[..2], &query[..2]);
        assert_eq!(reply[2] & 0x80, 0x80);
        assert_eq!(reply[3] & 0x0f, 2);
        assert_eq!(&reply[12..], &query[12..]);
        assert_eq!(servfail(&query[..4]).len(), 12);
    }

    #[test]
    fn sinkhole_answers_a_queries_with_the_zero_address() {
        // Minimal valid A query for a.b: QR set, rcode 0, QD 1, AN 1, and
        // the answer record points at 0.0.0.0 with class IN and TTL 60.
        let mut query = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        query.extend([1, b'a', 1, b'b', 0, 0, 1, 0, 1]);
        let reply = sinkhole(&query).unwrap();
        assert_eq!(reply[2] & 0x80, 0x80);
        assert_eq!(reply[3] & 0x0f, 0);
        assert_eq!(&reply[4..12], &[0, 1, 0, 1, 0, 0, 0, 0]);
        assert_eq!(&reply[12..21], &query[12..21]);
        assert_eq!(
            &reply[21..],
            &[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 0, 0, 0, 0]
        );
    }

    #[test]
    fn sinkhole_answers_aaaa_queries_with_the_unspecified_address() {
        let mut query = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        query.extend([1, b'a', 1, b'b', 0, 0, 28, 0, 1]);
        let reply = sinkhole(&query).unwrap();
        assert_eq!(reply[3] & 0x0f, 0);
        assert_eq!(&reply[4..12], &[0, 1, 0, 1, 0, 0, 0, 0]);
        assert_eq!(
            &reply[21..],
            &[
                0xc0, 12, 0, 28, 0, 1, 0, 0, 0, 60, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0
            ]
        );
    }

    #[test]
    fn sinkhole_answers_other_types_with_an_empty_reply() {
        // TXT query: a clean NODATA-style answer, question echoed, no record.
        let mut query = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        query.extend([1, b'a', 1, b'b', 0, 0, 16, 0, 1]);
        let reply = sinkhole(&query).unwrap();
        assert_eq!(reply[2] & 0x80, 0x80);
        assert_eq!(reply[3] & 0x0f, 0);
        assert_eq!(&reply[4..12], &[0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(reply.len(), query.len());
        assert_eq!(&reply[12..], &query[12..]);
    }

    #[test]
    fn sinkhole_rejects_undecodable_packets() {
        assert!(sinkhole(&[0x12, 0x34, 0x01, 0x00]).is_err());
    }

    #[test]
    fn servfail_zeroes_the_record_counts() {
        // EDNS-style query with ARCOUNT=1 in the header: the reply must not
        // leak it (nor ANCOUNT/NSCOUNT), and QDCOUNT must match what follows.
        let mut query = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 1];
        query.extend([1, b'a', 1, b'b', 0, 0, 1, 0, 1]);
        query.extend([0, 0, 41, 0, 4, 0, 0, 0, 0]); // OPT record
        let reply = servfail(&query);
        assert_eq!(&reply[4..6], &[0, 1]); // QDCOUNT: question copied
        assert_eq!(&reply[6..12], &[0, 0, 0, 0, 0, 0]);
        // Header-only reply for an undecodable packet: no question at all.
        let short = servfail(&[0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 1]);
        assert_eq!(&short[4..12], &[0, 0, 0, 0, 0, 0, 0, 0]);
    }
}
