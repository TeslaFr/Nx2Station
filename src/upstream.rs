//! The host's real resolver: system nameservers discovered on demand,
//! queried over UDP or DNS-over-TCP, replies relayed verbatim.

use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, UdpSocket},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use nx2_station::server::Upstream;

/// Default DNS port of a resolv.conf nameserver or a bare override.
const DEFAULT_PORT: u16 = 53;
/// How long a discovered resolver list stays valid.
const DISCOVERY_CACHE: Duration = Duration::from_secs(60);
/// Read timeout of one UDP attempt.
const UDP_TIMEOUT: Duration = Duration::from_secs(2);
/// Total budget of one TCP exchange (connect, write and read share it):
/// must stay under the server's per-connection deadline of 3 s.
const TCP_TIMEOUT: Duration = Duration::from_secs(2);
/// Cap on the reply the UDP path returns.
const MAX_REPLY: usize = 4096;
/// Cap on the reply DNS-over-TCP reads: the two-byte length prefix
/// bounds a framed reply to the protocol maximum anyway, and an
/// oversized reply is exactly what the TCP fallback exists for.
const MAX_TCP_REPLY: usize = u16::MAX as usize;
/// At most this many resolvers are tried per query.
const MAX_RESOLVERS: usize = 2;
/// UDP rounds per resolver: one retry when the first read fails.
const UDP_ATTEMPTS: usize = 2;

/// Parse the `nameserver` lines of a resolv.conf: IPv4 only, comments
/// and IPv6 entries skipped, file order kept.
#[cfg(any(unix, test))]
fn parse_resolv_conf(text: &str) -> Vec<SocketAddr> {
    let mut servers = Vec::new();
    for line in text.lines() {
        // Comments run to the end of the line, from # or ;.
        let line = line.split(['#', ';']).next().unwrap_or("");
        let mut columns = line.split_whitespace();
        if columns.next() != Some("nameserver") {
            continue;
        }
        // A nameserver line carries a bare address: only IPv4 parses,
        // so IPv6 and junk are skipped naturally.
        if let Some(ip) = columns
            .next()
            .and_then(|token| token.parse::<Ipv4Addr>().ok())
        {
            servers.push(SocketAddr::new(IpAddr::V4(ip), DEFAULT_PORT));
        }
    }
    servers
}

/// True when `candidate` is this station's own DNS listener: the port
/// must be ours, and either we listen on an unspecified address and
/// the candidate is loopback, or the candidate is our concrete address.
/// Relaying to ourselves would loop, so discovery drops such entries.
pub fn is_self(own: Option<SocketAddr>, candidate: SocketAddr) -> bool {
    match own {
        Some(own) if own.port() == candidate.port() => {
            (own.ip().is_unspecified() && candidate.ip().is_loopback())
                || own.ip() == candidate.ip()
        }
        _ => false,
    }
}

/// The manual override as an address: `host[:port]` with the default
/// DNS port when bare. Empty or malformed text means auto. Public so the
/// settings UI can validate its field with the very parser the relay
/// client uses.
pub fn parse_override(text: &str) -> Option<SocketAddr> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    text.parse()
        .ok()
        .or_else(|| format!("{text}:{DEFAULT_PORT}").parse().ok())
}

/// One IPv4 `sockaddr_in` from its memory representation: the family
/// `AF_INET` (2) in native order, then port and address in network
/// order. Anything else (short buffer, other family) is skipped.
#[cfg(any(test, target_os = "windows"))]
fn parse_sockaddr_in(bytes: &[u8]) -> Option<SocketAddr> {
    match bytes {
        [f0, f1, p0, p1, a0, a1, a2, a3, ..] => {
            let family = u16::from_ne_bytes([*f0, *f1]);
            let port = u16::from_be_bytes([*p0, *p1]);
            let address = Ipv4Addr::new(*a0, *a1, *a2, *a3);
            (family == 2).then(|| SocketAddr::new(IpAddr::V4(address), port))
        }
        _ => None,
    }
}

/// The discovered resolver list with its age.
#[derive(Default)]
struct Discovered {
    addresses: Vec<SocketAddr>,
    read_at: Option<Instant>,
}

/// The host's resolver: the manual override when set, else the system's
/// nameservers, queried on demand. Every call is bounded and returns.
pub struct HostUpstream {
    own: Option<SocketAddr>,
    override_: Arc<Mutex<String>>,
    discovered: Mutex<Discovered>,
}
impl HostUpstream {
    pub fn new(own: Option<SocketAddr>, override_: Arc<Mutex<String>>) -> Self {
        Self {
            own,
            override_,
            discovered: Mutex::new(Discovered::default()),
        }
    }
    fn cache(&self) -> MutexGuard<'_, Discovered> {
        self.discovered.lock().unwrap_or_else(|p| p.into_inner())
    }
    /// The override as an address, re-read on every resolution: empty
    /// or malformed means auto.
    fn override_address(&self) -> Option<SocketAddr> {
        let text = self
            .override_
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        parse_override(&text)
    }
    /// Resolvers usable right now: the override when set, else the
    /// cached system list, refreshed when older than the cache window.
    fn discover(&self) -> Vec<SocketAddr> {
        if let Some(address) = self.override_address() {
            return self.loop_free([address]);
        }
        let mut discovered = self.cache();
        if discovered
            .read_at
            .is_none_or(|at| at.elapsed() >= DISCOVERY_CACHE)
        {
            discovered.addresses = self.loop_free(read_system());
            discovered.read_at = Some(Instant::now());
        }
        discovered.addresses.clone()
    }
    /// Drop resolvers that are this station itself, then duplicates.
    fn loop_free(&self, candidates: impl IntoIterator<Item = SocketAddr>) -> Vec<SocketAddr> {
        let mut result = Vec::new();
        for candidate in candidates {
            if !is_self(self.own, candidate) && !result.contains(&candidate) {
                result.push(candidate);
            }
        }
        result
    }
}
impl Upstream for HostUpstream {
    /// Exchange `query` over UDP: a fresh socket per call, two rounds
    /// against the first resolver, then at most one more resolver.
    fn udp(&self, query: &[u8]) -> io::Result<Vec<u8>> {
        let resolvers = self.discover();
        let mut failure = None;
        for resolver in resolvers.iter().take(MAX_RESOLVERS) {
            match udp_exchange(*resolver, query) {
                Ok(reply) => return Ok(reply),
                Err(e) => failure = Some((*resolver, e)),
            }
        }
        Err(match failure {
            Some((resolver, e)) => io::Error::new(e.kind(), format!("UDP {resolver} : {e}")),
            None => no_resolver(),
        })
    }
    /// Exchange `query` over DNS-over-TCP: one attempt under a single
    /// budget, so the call never outlives the server's deadline.
    fn tcp(&self, query: &[u8]) -> io::Result<Vec<u8>> {
        let resolver = self.discover().into_iter().next();
        let resolver = resolver.ok_or_else(no_resolver)?;
        tcp_exchange(resolver, query)
            .map_err(|e| io::Error::new(e.kind(), format!("TCP {resolver} : {e}")))
    }
}

/// The error returned when no resolver is usable at all.
fn no_resolver() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "Aucun serveur DNS amont")
}

/// One UDP exchange with `resolver`: a fresh socket bound to the
/// resolver's family, `UDP_ATTEMPTS` send+read rounds under
/// `UDP_TIMEOUT`, the reply truncated to `MAX_REPLY`.
fn udp_exchange(resolver: SocketAddr, query: &[u8]) -> io::Result<Vec<u8>> {
    // Bind the family of the target so an IPv6 override works too; the
    // discovered list is IPv4.
    let local = if resolver.is_ipv4() {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)
    } else {
        SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0)
    };
    let socket = UdpSocket::bind(local)?;
    // Connect so only the resolver's reply is ever read.
    socket.connect(resolver)?;
    socket.set_read_timeout(Some(UDP_TIMEOUT))?;
    let mut buf = [0; MAX_REPLY];
    let mut failure = None;
    for _ in 0..UDP_ATTEMPTS {
        if let Err(e) = socket.send(query) {
            failure = Some(e);
            continue;
        }
        // A datagram longer than the buffer is truncated by the OS,
        // which is the cap the caller wants.
        match socket.recv(&mut buf) {
            Ok(n) => return Ok(buf[..n].to_vec()),
            Err(e) => failure = Some(e),
        }
    }
    Err(failure.unwrap_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Aucune réponse DNS")))
}

/// One DNS-over-TCP exchange with `resolver`: a single attempt whose
/// connect, write and read share the `TCP_TIMEOUT` budget.
fn tcp_exchange(resolver: SocketAddr, query: &[u8]) -> io::Result<Vec<u8>> {
    if query.len() > u16::MAX as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Requête DNS trop longue pour TCP",
        ));
    }
    let deadline = Instant::now() + TCP_TIMEOUT;
    let mut stream = TcpStream::connect_timeout(&resolver, remaining(deadline)?)?;
    let mut framed = Vec::with_capacity(2 + query.len());
    framed.extend((query.len() as u16).to_be_bytes());
    framed.extend_from_slice(query);
    write_all_until(&mut stream, &framed, deadline)?;
    let mut size = [0; 2];
    read_all_until(&mut stream, &mut size, deadline)?;
    let len = u16::from_be_bytes(size) as usize;
    if len == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Réponse DNS vide",
        ));
    }
    // The whole framed reply is read, up to the DNS-over-TCP maximum:
    // the cap is the protocol's own, not the UDP limit, because an
    // oversized reply is exactly what the TCP fallback exists for.
    let mut reply = vec![0; len.min(MAX_TCP_REPLY)];
    read_all_until(&mut stream, &mut reply, deadline)?;
    Ok(reply)
}

/// Budget left before `deadline`, or the timeout error when spent.
fn remaining(deadline: Instant) -> io::Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(io::Error::new(io::ErrorKind::TimedOut, "Délai dépassé"))
    } else {
        Ok(left)
    }
}

/// Fill `buf` from `stream` before `deadline`, refreshing the socket
/// timeout to the budget left. Interrupted reads resume; a closed or
/// silent peer ends the wait with an error.
fn read_all_until(stream: &mut TcpStream, buf: &mut [u8], deadline: Instant) -> io::Result<()> {
    let mut filled = 0;
    while filled < buf.len() {
        stream.set_read_timeout(Some(remaining(deadline)?))?;
        match stream.read(&mut buf[filled..]) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Drain `buf` into `stream` before `deadline`, as above.
fn write_all_until(stream: &mut TcpStream, buf: &[u8], deadline: Instant) -> io::Result<()> {
    let mut written = 0;
    while written < buf.len() {
        stream.set_write_timeout(Some(remaining(deadline)?))?;
        match stream.write(&buf[written..]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => written += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The system's IPv4 nameservers: resolv.conf on Unix, the adapters'
/// DNS entries on Windows, nothing on other platforms.
#[cfg(unix)]
fn read_system() -> Vec<SocketAddr> {
    std::fs::read_to_string("/etc/resolv.conf")
        .map(|text| parse_resolv_conf(&text))
        .unwrap_or_default()
}

#[cfg(windows)]
fn read_system() -> Vec<SocketAddr> {
    windows_resolvers().unwrap_or_default()
}

#[cfg(not(any(unix, windows)))]
fn read_system() -> Vec<SocketAddr> {
    Vec::new()
}

/// Windows: the IPv4 DNS entries of every adapter, via
/// GetAdaptersAddresses. Kept in one cfg(windows) function; every
/// sockaddr goes through the pure `parse_sockaddr_in` above.
#[cfg(windows)]
fn windows_resolvers() -> Option<Vec<SocketAddr>> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST,
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::Networking::WinSock::AF_INET;

    /// Walk the adapter list and collect every IPv4 DNS entry.
    fn walk(adapters: *mut IP_ADAPTER_ADDRESSES_LH) -> Vec<SocketAddr> {
        let mut found = Vec::new();
        let mut adapter = adapters;
        while !adapter.is_null() {
            // SAFETY: the OS filled the buffer with a linked list that
            // stays valid until it is dropped, one row past this point;
            // it is only read here.
            let current = unsafe { &*adapter };
            let mut entry = current.FirstDnsServerAddress;
            while !entry.is_null() {
                // SAFETY: same list, same lifetime.
                let dns = unsafe { &*entry };
                let sockaddr = dns.Address;
                if !sockaddr.lpSockaddr.is_null() && sockaddr.iSockaddrLength >= 8 {
                    // SAFETY: iSockaddrLength proves 8 readable bytes;
                    // u8 needs no alignment.
                    let bytes =
                        unsafe { std::slice::from_raw_parts(sockaddr.lpSockaddr.cast::<u8>(), 8) };
                    if let Some(address) = parse_sockaddr_in(bytes) {
                        found.push(address);
                    }
                }
                entry = dns.Next;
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
                GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST,
                std::ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result == ERROR_SUCCESS {
            return Some(walk(buffer.as_mut_ptr().cast()));
        }
        if result != ERROR_BUFFER_OVERFLOW {
            return None;
        }
        // ERROR_BUFFER_OVERFLOW: `size` now holds the required length.
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolv_conf_yields_the_ipv4_nameservers_in_order() {
        let text = "# resolv.conf(5) generated by an imaginary manager\n\
                    ; legacy comment\n\
                    search example.com local\n\
                    nameserver 192.168.1.1\n\
                    nameserver 10.0.0.138 # the box\n\
                    options timeout:2 attempts:3\n\
                    nameserver 2001:db8::1\n\
                    nameserver 999.1.2.3\n\
                    nameserver\n\
                    nameserver 1.1.1.1\n";
        assert_eq!(
            parse_resolv_conf(text),
            vec![
                "192.168.1.1:53".parse().unwrap(),
                "10.0.0.138:53".parse().unwrap(),
                "1.1.1.1:53".parse().unwrap(),
            ]
        );
    }

    #[test]
    fn the_loop_filter_matches_own_listener_shapes() {
        let unspec: SocketAddr = "0.0.0.0:53".parse().unwrap();
        let loopback: SocketAddr = "127.0.0.1:53".parse().unwrap();
        // Unspecified listen: every loopback candidate on our port is us.
        assert!(is_self(Some(unspec), loopback));
        assert!(is_self(Some(unspec), "127.0.0.53:53".parse().unwrap()));
        // A LAN resolver on our port is not us.
        assert!(!is_self(Some(unspec), "192.168.1.1:53".parse().unwrap()));
        // A loopback resolver on another port is not us.
        assert!(!is_self(Some(unspec), "127.0.0.1:5353".parse().unwrap()));
        // Concrete listen: only our own address is us.
        let own: SocketAddr = "192.168.1.10:53".parse().unwrap();
        assert!(is_self(Some(own), own));
        assert!(!is_self(Some(own), loopback));
        // Without a listener of ours, nothing is us.
        assert!(!is_self(None, loopback));
    }

    #[test]
    fn the_tcp_budget_stays_under_the_server_connection_deadline() {
        assert!(TCP_TIMEOUT <= Duration::from_secs(3));
    }

    #[test]
    fn a_tcp_reply_longer_than_the_udp_cap_is_returned_whole() {
        use std::{net::TcpListener, thread};
        // A loopback fake resolver: accept, read the framed query, answer
        // with a framed reply past the UDP cap, as a real upstream does
        // when the reply does not fit a datagram.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let resolver = listener.local_addr().unwrap();
        let answered = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut size = [0; 2];
            stream.read_exact(&mut size).unwrap();
            let mut query = vec![0; u16::from_be_bytes(size) as usize];
            stream.read_exact(&mut query).unwrap();
            let mut reply = query;
            reply.resize(MAX_REPLY + 1000, 0);
            stream
                .write_all(&(reply.len() as u16).to_be_bytes())
                .unwrap();
            stream.write_all(&reply).unwrap();
        });
        let reply = tcp_exchange(resolver, &a_query("example.com")).unwrap();
        answered.join().unwrap();
        // The whole framed reply is delivered, not truncated to the cap.
        assert_eq!(reply.len(), MAX_REPLY + 1000);
    }

    #[test]
    fn the_override_accepts_host_port_and_defaults_to_53() {
        assert_eq!(parse_override(""), None);
        assert_eq!(parse_override("  "), None);
        assert_eq!(parse_override("pas une adresse"), None);
        assert_eq!(
            parse_override("192.168.1.1"),
            Some("192.168.1.1:53".parse().unwrap())
        );
        assert_eq!(
            parse_override("192.168.1.1:5353"),
            Some("192.168.1.1:5353".parse().unwrap())
        );
    }

    #[test]
    fn windows_sockaddr_bytes_parse_into_the_dns_address() {
        // sockaddr_in in memory: family AF_INET in native order, then
        // port and address in network order, then 8 bytes of padding.
        let mut sockaddr = [0u8; 16];
        sockaddr[0..2].copy_from_slice(&2u16.to_ne_bytes());
        sockaddr[2..4].copy_from_slice(&53u16.to_be_bytes());
        sockaddr[4..8].copy_from_slice(&[192, 168, 1, 1]);
        assert_eq!(
            parse_sockaddr_in(&sockaddr),
            Some("192.168.1.1:53".parse().unwrap())
        );
        // Another family (AF_INET6) or a short buffer is skipped.
        assert_eq!(parse_sockaddr_in(&[0, 23, 0, 53, 1, 2, 3, 4]), None);
        assert_eq!(parse_sockaddr_in(&[0, 2, 0, 53]), None);
    }

    /// A minimal A query for `name`, wire format, id 0x1234, RD set.
    fn a_query(name: &str) -> Vec<u8> {
        let mut query = vec![
            0x12, 0x34, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        for label in name.split('.') {
            query.push(label.len() as u8);
            query.extend(label.bytes());
        }
        query.push(0);
        query.extend([0, 1]); // type A
        query.extend([0, 1]); // class IN
        query
    }

    #[test]
    #[ignore = "network: resolves a real name through the host resolvers"]
    fn the_host_resolvers_answer_a_real_query() {
        // The loop filter has its own unit tests; no listener of ours
        // here, so the smoke exercises discovery and the network only.
        let upstream = HostUpstream::new(None, Arc::new(Mutex::new(String::new())));
        let query = a_query("example.com");
        let reply = upstream
            .udp(&query)
            .expect("the system resolver answered over UDP");
        assert!(
            reply.len() > query.len(),
            "reply too short to hold an answer"
        );
        assert_eq!(reply[..2], query[..2], "the reply must keep the query id");
        assert_eq!(reply[3] & 0x0f, 0, "the reply must not report an error");
        let reply = upstream
            .tcp(&query)
            .expect("the system resolver answered over TCP");
        assert!(
            reply.len() > query.len(),
            "reply too short to hold an answer"
        );
        assert_eq!(reply[..2], query[..2], "the reply must keep the query id");
        assert_eq!(reply[3] & 0x0f, 0, "the reply must not report an error");
    }
}
