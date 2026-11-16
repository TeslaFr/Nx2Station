//! Hardware (MAC) addresses of local devices, read from the operating
//! system's neighbour (ARP) table. Nothing is sent on the network.

use std::{
    collections::BTreeMap,
    net::Ipv4Addr,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// Minimum delay between two reads of the system table.
const REFRESH: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Cache {
    table: BTreeMap<Ipv4Addr, String>,
    read_at: Option<Instant>,
    refreshing: bool,
    // Test tables are never replaced by the system's.
    fixed: bool,
}
/// Cached view of the neighbour table, refreshed in the background on demand.
#[derive(Clone, Default)]
pub struct Neighbors(Arc<Mutex<Cache>>);
impl Neighbors {
    #[cfg(test)]
    pub fn fixed(table: BTreeMap<Ipv4Addr, String>) -> Self {
        Self(Arc::new(Mutex::new(Cache {
            table,
            fixed: true,
            ..Cache::default()
        })))
    }
    #[cfg(test)]
    fn is_fresh(&self) -> bool {
        let cache = self.cache();
        cache.read_at.is_some() && !cache.refreshing
    }
    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
    /// Last known MAC address of `ip`. Never blocks: a stale cache is
    /// refreshed by a short-lived thread and answers on a later call.
    pub fn mac(&self, ip: Ipv4Addr) -> Option<String> {
        let mut cache = self.cache();
        let stale = cache.read_at.is_none_or(|at| at.elapsed() >= REFRESH);
        if stale && !cache.refreshing && !cache.fixed {
            cache.refreshing = true;
            let shared = self.clone();
            let spawned = std::thread::Builder::new()
                .name("nx2station-neighbors".into())
                .spawn(move || {
                    let table = read_table();
                    let mut cache = shared.cache();
                    cache.table = table;
                    cache.read_at = Some(Instant::now());
                    cache.refreshing = false;
                });
            if spawned.is_err() {
                // Keep the old table and retry after the usual delay.
                cache.read_at = Some(Instant::now());
                cache.refreshing = false;
            }
        }
        cache.table.get(&ip).cloned()
    }
}

#[cfg(target_os = "linux")]
fn read_table() -> BTreeMap<Ipv4Addr, String> {
    std::fs::read_to_string("/proc/net/arp")
        .map(|text| parse_proc_arp(&text))
        .unwrap_or_default()
}
#[cfg(target_os = "windows")]
fn read_table() -> BTreeMap<Ipv4Addr, String> {
    use std::os::windows::process::CommandExt;
    // The release build runs elevated: never resolve the tool through PATH.
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let arp = std::path::Path::new(&root).join("System32").join("arp.exe");
    std::process::Command::new(arp)
        .arg("-a")
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: no console flash
        .output()
        .map(|output| parse_arp_command(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}
#[cfg(target_os = "macos")]
fn read_table() -> BTreeMap<Ipv4Addr, String> {
    std::process::Command::new("/usr/sbin/arp")
        .arg("-an")
        .output()
        .map(|output| parse_arp_command(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn read_table() -> BTreeMap<Ipv4Addr, String> {
    BTreeMap::new()
}

/// Lower case, colon separated, two digits per group. `None` for anything
/// that is not a usable unicast address of one device.
fn normalize_mac(text: &str) -> Option<String> {
    let groups: Vec<u8> = text
        .split([':', '-'])
        .map(|group| {
            (matches!(group.len(), 1 | 2) && group.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| u8::from_str_radix(group, 16).ok())
                .flatten()
        })
        .collect::<Option<_>>()?;
    // All zeros is an unresolved entry, all ones the broadcast address.
    if groups.len() != 6 || groups == [0; 6] || groups == [0xff; 6] {
        return None;
    }
    let groups: Vec<String> = groups.iter().map(|group| format!("{group:02x}")).collect();
    Some(groups.join(":"))
}
/// Linux `/proc/net/arp`: `IP  HW type  Flags  HW address  Mask  Device`.
#[cfg(any(test, target_os = "linux"))]
pub fn parse_proc_arp(text: &str) -> BTreeMap<Ipv4Addr, String> {
    let mut table = BTreeMap::new();
    for line in text.lines() {
        let columns: Vec<&str> = line.split_whitespace().collect();
        let [ip, _, flags, mac, ..] = columns[..] else {
            continue;
        };
        // Flag 0x2 (ATF_COM) marks a resolved entry.
        let complete = flags
            .strip_prefix("0x")
            .and_then(|flags| u32::from_str_radix(flags, 16).ok())
            .is_some_and(|flags| flags & 2 != 0);
        if let (true, Ok(ip), Some(mac)) = (complete, ip.parse(), normalize_mac(mac)) {
            table.insert(ip, mac);
        }
    }
    table
}
/// Windows `arp -a` and macOS `arp -an`: any line with one IPv4 address
/// (possibly in parentheses) and one hardware address.
#[cfg(any(test, target_os = "windows", target_os = "macos"))]
pub fn parse_arp_command(text: &str) -> BTreeMap<Ipv4Addr, String> {
    let mut table = BTreeMap::new();
    for line in text.lines() {
        let ip = line
            .split_whitespace()
            .find_map(|token| token.trim_matches(['(', ')']).parse::<Ipv4Addr>().ok());
        let mac = line.split_whitespace().find_map(normalize_mac);
        if let (Some(ip), Some(mac)) = (ip, mac)
            && !ip.is_multicast()
        {
            table.insert(ip, mac);
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICE: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 42);

    #[test]
    fn linux_table_skips_incomplete_entries() {
        let text = "IP address       HW type     Flags       HW address            Mask     Device\n\
                    192.168.1.42     0x1         0x2         98:B6:E9:01:02:03     *        wlan0\n\
                    192.168.1.57     0x1         0x0         00:00:00:00:00:00     *        wlan0\n\
                    192.168.1.58     0x1         0x0         98:b6:e9:01:02:04     *        wlan0\n";
        let table = parse_proc_arp(text);
        assert_eq!(table.len(), 1);
        assert_eq!(table[&DEVICE], "98:b6:e9:01:02:03");
    }
    #[test]
    fn windows_and_macos_command_outputs_are_parsed() {
        let windows = "\r\nInterface: 192.168.1.27 --- 0x9\r\n  Internet Address      Physical Address      Type\r\n  192.168.1.42          98-b6-e9-01-02-03     dynamic\r\n  192.168.1.255         ff-ff-ff-ff-ff-ff     static\r\n  224.0.0.22            01-00-5e-00-00-16     static\r\n";
        let table = parse_arp_command(windows);
        assert_eq!(table.len(), 1);
        assert_eq!(table[&DEVICE], "98:b6:e9:01:02:03");
        let macos = "? (192.168.1.42) at 98:b6:e9:1:2:3 on en0 ifscope [ethernet]\n? (192.168.1.57) at (incomplete) on en0 ifscope [ethernet]\n? (192.168.1.255) at ff:ff:ff:ff:ff:ff on en0 ifscope [ethernet]\n";
        let table = parse_arp_command(macos);
        assert_eq!(table.len(), 1);
        assert_eq!(table[&DEVICE], "98:b6:e9:01:02:03");
    }
    #[test]
    fn garbage_never_panics_and_yields_nothing() {
        for text in [
            "",
            "\n\n",
            "192.168.1.1",
            "aa:bb:cc:dd:ee:ff",
            "999.1.1.1 aa:bb:cc:dd:ee:ff",
            "192.168.1.1 aa:bb:cc:dd:ee",
            "192.168.1.1 zz:bb:cc:dd:ee:ff",
            "192.168.1.1 aaa:bb:cc:dd:ee:ff",
            "192.168.1.1 +a:bb:cc:dd:ee:ff",
            "192.168.1.1 aa:bb:cc:dd:ee:ff:00",
            "192.168.1.1 0x1 0x2 é:é:é:é:é:é * eth0",
        ] {
            assert!(parse_arp_command(text).is_empty(), "{text:?}");
            assert!(parse_proc_arp(text).is_empty(), "{text:?}");
        }
    }
    #[test]
    fn a_fixed_table_answers_without_reading_the_system() {
        let neighbors = Neighbors::fixed(BTreeMap::from([(DEVICE, "98:b6:e9:01:02:03".into())]));
        assert_eq!(neighbors.mac(DEVICE).as_deref(), Some("98:b6:e9:01:02:03"));
        assert_eq!(neighbors.mac(Ipv4Addr::new(192, 168, 1, 57)), None);
    }
    #[test]
    fn the_first_lookup_never_waits_and_a_refresh_fills_the_cache() {
        let neighbors = Neighbors::default();
        let started = Instant::now();
        let _ = neighbors.mac(DEVICE);
        assert!(started.elapsed() < Duration::from_millis(200));
        // The background read finishes and marks the cache as fresh.
        let until = Instant::now() + Duration::from_secs(5);
        while !neighbors.is_fresh() && Instant::now() < until {
            std::thread::yield_now();
        }
        assert!(neighbors.is_fresh());
    }
}
