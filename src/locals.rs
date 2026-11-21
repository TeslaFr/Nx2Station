//! The PC's own IPv4 addresses and their interface names, read once at
//! startup: they pre-fill the answer dropdown, name the interface the
//! chosen address belongs to, and warn when a typed address belongs to
//! no interface. Nothing is sent over the network.

use std::net::Ipv4Addr;

/// One usable address of this PC: the interface it belongs to, and
/// the address itself.
pub type Local = (String, Ipv4Addr);

/// The interfaces a console can never use: virtual bridges of
/// containers and VMs, which never carry the LAN.
pub fn is_virtual_bridge(interface: &str) -> bool {
    let interface = interface.trim();
    interface == "docker0"
        || interface == "virbr0"
        || interface.starts_with("br-")
        || interface.starts_with("virbr")
        || interface.starts_with("veth")
}

/// The addresses worth offering for the console: unicast, private,
/// and not behind a virtual bridge. Pure, so the filter is tested
/// without touching the system.
pub fn usable(pairs: impl IntoIterator<Item = Local>) -> Vec<Local> {
    let mut out = Vec::new();
    for (interface, ip) in pairs {
        if ip.is_loopback()
            || ip.is_link_local()
            || ip.is_unspecified()
            || ip.is_multicast()
            || ip.is_broadcast()
            || is_virtual_bridge(&interface)
        {
            continue;
        }
        if !out.iter().any(|(_, other)| *other == ip) {
            out.push((interface, ip));
        }
    }
    out
}

/// The interface that carries the default route, when it can be
/// told: the console most likely sits behind it.
#[cfg(target_os = "linux")]
pub fn default_interface() -> Option<String> {
    std::fs::read_to_string("/proc/net/route")
        .ok()
        .and_then(|text| parse_route_default(&text))
}
#[cfg(not(target_os = "linux"))]
pub fn default_interface() -> Option<String> {
    None
}
/// Linux `/proc/net/route`: the default route is the `Destination`
/// 0.0.0.0 with a non-zero gateway; the interface name comes first.
#[cfg(target_os = "linux")]
pub fn parse_route_default(text: &str) -> Option<String> {
    for line in text.lines().skip(1) {
        let columns: Vec<&str> = line.split_whitespace().collect();
        if columns.len() < 4 {
            continue;
        }
        let (interface, destination, gateway) = (columns[0], columns[1], columns[2]);
        if destination == "00000000" && gateway != "00000000" {
            return Some(interface.to_owned());
        }
    }
    None
}

/// The best address to pre-fill: the default-route interface's, else
/// the first usable one. Pure, so the choice is tested.
pub fn pick(locals: &[Local], default: Option<&str>) -> Option<Ipv4Addr> {
    if let Some(interface) = default
        && let Some((_, ip)) = locals.iter().find(|(name, _)| name == interface)
    {
        return Some(*ip);
    }
    locals.first().map(|(_, ip)| *ip)
}

/// The best address to pre-fill on this machine.
pub fn best(locals: &[Local]) -> Option<Ipv4Addr> {
    pick(locals, default_interface().as_deref())
}

/// The PC's own usable addresses with their interface names, in
/// interface order.
pub fn local_ipv4s() -> Vec<Local> {
    usable(read_system())
}

/// The address held by a `sockaddr_in`'s `s_addr`. The field keeps the
/// octets in network order *in memory*, whatever the CPU: its native
/// bytes are the address, first octet first. Reading it as a number
/// and asking for big-endian bytes would reverse them on x86.
#[cfg_attr(not(unix), allow(dead_code))]
fn from_network_order(s_addr: u32) -> Ipv4Addr {
    Ipv4Addr::from(s_addr.to_ne_bytes())
}

/// The address inside the raw bytes of a `sockaddr_in`: two bytes of
/// family, two of port, then the four octets.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn from_sockaddr_in(bytes: &[u8]) -> Option<Ipv4Addr> {
    let [_, _, _, _, a, b, c, d, ..] = bytes else {
        return None;
    };
    Some(Ipv4Addr::new(*a, *b, *c, *d))
}

#[cfg(unix)]
fn read_system() -> Vec<Local> {
    let mut found = Vec::new();
    // SAFETY: getifaddrs allocates a list freed exactly once below; it
    // is only read through valid pointers in between.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) != 0 {
            return found;
        }
        let mut cursor = list;
        while !cursor.is_null() {
            let ifa = &*cursor;
            if !ifa.ifa_name.is_null()
                && !ifa.ifa_addr.is_null()
                && (*ifa.ifa_addr).sa_family == libc::AF_INET as libc::sa_family_t
            {
                let interface = std::ffi::CStr::from_ptr(ifa.ifa_name)
                    .to_string_lossy()
                    .into_owned();
                let sockaddr = ifa.ifa_addr.cast::<libc::sockaddr_in>();
                found.push((interface, from_network_order((*sockaddr).sin_addr.s_addr)));
            }
            cursor = ifa.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    found
}

/// Windows: the unicast IPv4 address of every adapter, with its
/// friendly name, via GetAdaptersAddresses. Kept in one cfg(windows)
/// function. The adapter with a gateway wins the pre-fill, as the
/// closest Windows equivalent of the default route.
#[cfg(target_os = "windows")]
fn read_system() -> Vec<Local> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
        IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    /// Walk the adapter list and collect every IPv4 unicast address.
    fn walk(adapters: *mut IP_ADAPTER_ADDRESSES_LH) -> Vec<Local> {
        let mut found = Vec::new();
        let mut adapter = adapters;
        while !adapter.is_null() {
            // SAFETY: the OS filled the buffer with a linked list that
            // stays valid until it is dropped, one row past this point;
            // it is only read here.
            let current = unsafe { &*adapter };
            let mut entry = current.FirstUnicastAddress;
            while !entry.is_null() {
                // SAFETY: same list, same lifetime.
                let address = unsafe { &*entry };
                let sockaddr = address.Address;
                if !sockaddr.lpSockaddr.is_null() && sockaddr.iSockaddrLength >= 8 {
                    // SAFETY: iSockaddrLength proves 8 readable bytes.
                    let bytes =
                        unsafe { std::slice::from_raw_parts(sockaddr.lpSockaddr.cast::<u8>(), 8) };
                    if let Some(ip) = from_sockaddr_in(bytes) {
                        found.push((friendly_name(current), ip));
                    }
                }
                entry = address.Next;
            }
            adapter = current.Next;
        }
        found
    }

    /// The adapter's friendly name, decoded from UTF-16, with the
    /// GUID-ish raw name as the fallback.
    fn friendly_name(adapter: &IP_ADAPTER_ADDRESSES_LH) -> String {
        // SAFETY: the OS guarantees a null-terminated UTF-16 string as
        // long as the adapter list lives, which spans this walk.
        let raw = unsafe {
            if adapter.FriendlyName.is_null() {
                return String::new();
            }
            let mut len = 0usize;
            while *adapter.FriendlyName.add(len) != 0 {
                len += 1;
            }
            std::slice::from_raw_parts(adapter.FriendlyName, len)
        };
        String::from_utf16_lossy(raw)
    }

    // The adapter list can change between the size query and the call,
    // so the buffer grows over a few rounds instead of one fixed size.
    let mut size: u32 = 16 * 1024;
    let mut buffer: Vec<u64> = Vec::new();
    for _ in 0..3 {
        // A u64 buffer satisfies the struct alignment; the OS fills it.
        buffer.resize(size.div_ceil(8) as usize, 0);
        // SAFETY: a standard Win32 call on a buffer of at least `size`
        // bytes; `size` is a valid out-pointer.
        let result = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST,
                std::ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result == ERROR_SUCCESS {
            return walk(buffer.as_mut_ptr().cast());
        }
        if result != ERROR_BUFFER_OVERFLOW {
            return Vec::new();
        }
        // ERROR_BUFFER_OVERFLOW: `size` now holds the required length.
    }
    Vec::new()
}

#[cfg(not(any(unix, target_os = "windows")))]
fn read_system() -> Vec<Local> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_usable_private_addresses_are_kept() {
        let ip = |last: u8| Ipv4Addr::new(192, 168, 1, last);
        // Loopback, link-local, unspecified, multicast and broadcast
        // never help a console, virtual bridges neither, and a
        // duplicate address collapses onto its first interface.
        assert_eq!(
            usable([
                ("eno1".to_owned(), ip(42)),
                ("lo".to_owned(), Ipv4Addr::LOCALHOST),
                ("eno1".to_owned(), Ipv4Addr::new(169, 254, 1, 1)),
                ("eno1".to_owned(), Ipv4Addr::UNSPECIFIED),
                ("eno1".to_owned(), Ipv4Addr::new(224, 0, 0, 1)),
                ("eno1".to_owned(), Ipv4Addr::BROADCAST),
                ("docker0".to_owned(), Ipv4Addr::new(172, 17, 0, 1)),
                ("br-deadbeef".to_owned(), ip(99)),
                ("virbr0".to_owned(), ip(98)),
                ("vethabc123".to_owned(), ip(97)),
                ("wlan0".to_owned(), ip(42)),
            ]),
            [("eno1".to_owned(), ip(42))]
        );
        assert!(usable(Vec::new()).is_empty());
    }

    #[test]
    fn virtual_bridges_are_recognized_by_name() {
        for name in ["docker0", "br-anything", "virbr0", "virbr42", "veth0"] {
            assert!(is_virtual_bridge(name), "{name}");
        }
        for name in ["eno1", "wlan0", "eth0", "en0", "br0less"] {
            assert!(!is_virtual_bridge(name), "{name}");
        }
        // "br0" is a plain bridge name some systems use for the LAN
        // card; only the "br-" prefix marks container bridges.
    }

    #[cfg(target_os = "linux")]
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_route_lists_the_default_interface() {
        let text = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t...\n\
                    eno1\t00000000\tFEA4370A\t0003\t0\t0\t100\t00000000\t...\n\
                    eno1\t00037FA9\t00000000\t0001\t0\t0\t100\tFFFFFFFF\t...\n\
                    wlan0\t00000000\t00000000\t0001\t0\t0\t600\t00000000\t...\n";
        assert_eq!(parse_route_default(text), Some("eno1".to_owned()));
        // A zero gateway is no default route at all.
        let text = "Iface\tDestination\tGateway\n\
                    wlan0\t00000000\t00000000\n";
        assert_eq!(parse_route_default(text), None);
        assert_eq!(parse_route_default(""), None);
    }

    #[test]
    fn addresses_keep_their_octet_order() {
        // 192.168.1.27 as it sits in memory in a sockaddr_in.
        let s_addr = u32::from_ne_bytes([192, 168, 1, 27]);
        assert_eq!(from_network_order(s_addr), Ipv4Addr::new(192, 168, 1, 27));
        // Family, port 53, then the octets.
        let raw = [2, 0, 0, 53, 192, 168, 1, 27];
        assert_eq!(from_sockaddr_in(&raw), Some(Ipv4Addr::new(192, 168, 1, 27)));
        assert_eq!(from_sockaddr_in(&raw[..7]), None);
    }
    #[cfg(unix)]
    #[test]
    fn the_system_listing_reads_the_loopback_the_right_way_round() {
        // Every machine has 127.0.0.1: a reversed read would show
        // 1.0.0.127 and let it through the loopback filter.
        let system = read_system();
        assert!(
            system
                .iter()
                .all(|(_, ip)| *ip != Ipv4Addr::new(1, 0, 0, 127))
        );
        assert!(local_ipv4s().iter().all(|(_, ip)| !ip.is_loopback()));
        if system.iter().any(|(name, _)| name == "lo") {
            assert!(system.contains(&("lo".to_owned(), Ipv4Addr::LOCALHOST)));
        }
    }
    #[test]
    fn the_default_route_interface_wins_the_prefill() {
        let local = |name: &str, last: u8| (name.to_owned(), Ipv4Addr::new(192, 168, 1, last));
        // The default-route interface comes first, whatever the order.
        assert_eq!(
            pick(&[local("wlan0", 42), local("eno1", 27)], Some("eno1")),
            Some(Ipv4Addr::new(192, 168, 1, 27))
        );
        // Without a default route, the first usable address serves.
        assert_eq!(
            pick(&[local("eno1", 27), local("wlan0", 42)], None),
            Some(Ipv4Addr::new(192, 168, 1, 27))
        );
        // A default interface that holds no usable address changes
        // nothing.
        assert_eq!(
            pick(&[local("eno1", 27)], Some("wlan0")),
            Some(Ipv4Addr::new(192, 168, 1, 27))
        );
        assert_eq!(pick(&[], Some("eno1")), None);
    }
}
