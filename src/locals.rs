//! The PC's own IPv4 addresses, read once at startup: they pre-fill
//! the address dropdown and warn when a typed address belongs to no
//! interface. Nothing is sent over the network.

use std::net::Ipv4Addr;

/// The unicast IPv4 addresses worth offering for the console: no
/// loopback, no link-local, and pure so the filter is tested without
/// touching the system.
pub fn usable(ips: impl IntoIterator<Item = Ipv4Addr>) -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    for ip in ips {
        if ip.is_loopback()
            || ip.is_link_local()
            || ip.is_unspecified()
            || ip.is_multicast()
            || ip.is_broadcast()
        {
            continue;
        }
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

/// The PC's own usable IPv4 addresses, in interface order.
pub fn local_ipv4s() -> Vec<Ipv4Addr> {
    usable(read_system())
}

#[cfg(target_os = "linux")]
fn read_system() -> Vec<Ipv4Addr> {
    std::fs::read_to_string("/proc/net/fib_trie")
        .ok()
        .and_then(|text| Some(parse_fib_trie(&text)))
        .unwrap_or_default()
}
/// Linux `/proc/net/fib_trie`: the machine's own addresses are the
/// ones whose next line reads `host LOCAL`.
#[cfg(target_os = "linux")]
pub fn parse_fib_trie(text: &str) -> Vec<Ipv4Addr> {
    let mut found = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(address) = line.trim().strip_prefix("|--") else {
            continue;
        };
        let is_local = lines
            .peek()
            .is_some_and(|next| next.contains("host LOCAL"));
        if is_local && let Ok(ip) = address.trim().parse::<Ipv4Addr>() {
            found.push(ip);
        }
    }
    found
}

#[cfg(all(unix, not(target_os = "linux")))]
fn read_system() -> Vec<Ipv4Addr> {
    getifaddrs_ipv4()
}

/// macOS and the other Unixes: getifaddrs through libc.
#[cfg(all(unix, not(target_os = "linux")))]
fn getifaddrs_ipv4() -> Vec<Ipv4Addr> {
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
            if !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family == libc::AF_INET as u8 {
                let sockaddr = ifa.ifa_addr.cast::<libc::sockaddr_in>();
                // sin_addr.s_addr arrives in network byte order: the
                // big-endian bytes are the address octets in order.
                let [a, b, c, d] = (*sockaddr).sin_addr.s_addr.to_be_bytes();
                found.push(Ipv4Addr::new(a, b, c, d));
            }
            cursor = ifa.ifa_next;
        }
        libc::freeifaddrs(list);
    }
    found
}

/// Windows: the unicast IPv4 address of every adapter, via
/// GetAdaptersAddresses. Kept in one cfg(windows) function.
#[cfg(target_os = "windows")]
fn read_system() -> Vec<Ipv4Addr> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
        IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    /// Walk the adapter list and collect every IPv4 unicast address.
    fn walk(adapters: *mut IP_ADAPTER_ADDRESSES_LH) -> Vec<Ipv4Addr> {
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
                    // SAFETY: iSockaddrLength proves 8 readable bytes;
                    // the IPv4 octets sit right after the 2-byte family.
                    let bytes =
                        unsafe { std::slice::from_raw_parts(sockaddr.lpSockaddr.cast::<u8>(), 8) };
                    let [_, _, a, b, c, d, _, _] = bytes else {
                        continue;
                    };
                    found.push(Ipv4Addr::new(*a, *b, *c, *d));
                }
                entry = address.Next;
            }
            adapter = current.Next;
        }
        found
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
fn read_system() -> Vec<Ipv4Addr> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_usable_unicast_addresses_are_kept() {
        let ip = |last: u8| Ipv4Addr::new(192, 168, 1, last);
        // Loopback, link-local, unspecified, multicast and broadcast
        // never help a console; duplicates collapse.
        assert_eq!(
            usable([
                ip(42),
                Ipv4Addr::LOCALHOST,
                Ipv4Addr::new(169, 254, 1, 1),
                Ipv4Addr::UNSPECIFIED,
                Ipv4Addr::new(224, 0, 0, 1),
                Ipv4Addr::BROADCAST,
                ip(42),
            ]),
            [ip(42)]
        );
        assert!(usable(Vec::new()).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_fib_trie_lists_local_addresses_only() {
        let text = "\
Main:\n\
  +-- 0.0.0.0/0 3 0 4\n\
     |-- 0.0.0.0\n\
        /0 universe UNICAST\n\
  +-- 192.168.1.0/24 2 0 1\n\
     |-- 192.168.1.27\n\
        /32 host LOCAL\n\
     |-- 192.168.50.2\n\
        /32 host LOCAL\n\
     |-- 192.168.1.255\n\
        /24 link BROADCAST\n\
";
        assert_eq!(
            parse_fib_trie(text),
            [
                Ipv4Addr::new(192, 168, 1, 27),
                Ipv4Addr::new(192, 168, 50, 2)
            ]
        );
        // Garbage never panics and yields nothing.
        assert!(parse_fib_trie("").is_empty());
        assert!(parse_fib_trie("no addresses here\n|--junk\n").is_empty());
    }
}
