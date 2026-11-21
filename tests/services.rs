use nx2_station::{
    config::Config,
    dns::DnsRule,
    history::{Category, Counters, Entry, History, MAX_DEVICES, MAX_ENTRIES, Row, Source},
    server::{DnsForwarding, Server, Upstream},
};
use std::{
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
fn config() -> Config {
    Config {
        listen: Ipv4Addr::LOCALHOST,
        answer: Ipv4Addr::new(192, 168, 50, 2),
        dns_port: 0,
        http_port: 0,
    }
}
fn query() -> Vec<u8> {
    query_for("ctest.cdn.nintendo.net")
}
fn query_for(name: &str) -> Vec<u8> {
    query_with(42, name)
}
/// Same query builder with a controllable id: a client retry comes with
/// a fresh id, a resolver loop repeats the same one.
fn query_with(id: u16, name: &str) -> Vec<u8> {
    query_typed(id, name, 1)
}
/// Same query builder with a controllable record type: a stub resolver
/// sends the A and AAAA queries of one name with the same id.
fn query_typed(id: u16, name: &str, qtype: u16) -> Vec<u8> {
    let mut p = id.to_be_bytes().to_vec();
    p.extend([1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        p.push(label.len() as u8);
        p.extend(label.as_bytes());
    }
    // The root label ends the name, then the record type and class IN.
    p.push(0);
    p.extend(qtype.to_be_bytes());
    p.extend([0, 1]);
    p
}
#[test]
fn actual_udp_tcp_http_and_restart() {
    let h = History::default();
    let mut server = Server::start(config(), h.clone(), None).unwrap();
    let dns = server.dns_addr();
    let http = server.http_addr();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    udp.send_to(&query(), dns).unwrap();
    let mut b = [0; 1024];
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(&b[n - 4..n], &[192, 168, 50, 2]);
    udp.send_to(&query_for("example.com"), dns).unwrap();
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(b[3] & 15, 5, "{:?}", &b[..n]);
    let mut tcp = TcpStream::connect(dns).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let q = query();
    tcp.write_all(&(q.len() as u16).to_be_bytes()).unwrap();
    tcp.write_all(&q).unwrap();
    let mut size = [0; 2];
    tcp.read_exact(&mut size).unwrap();
    let mut reply = vec![0; u16::from_be_bytes(size) as usize];
    tcp.read_exact(&mut reply).unwrap();
    assert_eq!(&reply[reply.len() - 4..], &[192, 168, 50, 2]);
    for method in ["GET", "HEAD"] {
        let mut c = TcpStream::connect(http).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        write!(
            c,
            "{method} / HTTP/1.1\r\nHost: ctest.cdn.nintendo.net\r\n\r\n"
        )
        .unwrap();
        let mut response = String::new();
        c.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response.ends_with(if method == "GET" {
            "\r\n\r\nok"
        } else {
            "\r\n\r\n"
        }));
    }
    let idle_until = Instant::now() + Duration::from_secs(1);
    while server.active_connections() != 1 && Instant::now() < idle_until {
        std::thread::yield_now();
    }
    assert_eq!(server.active_connections(), 1);
    let mut slow = TcpStream::connect(http).unwrap();
    slow.write_all(b"GET / HTTP/1.1\r\nHost: ctest.cdn.nintendo.net\r\n")
        .unwrap();
    // The answered DNS stream remains active; wait until HTTP is also accepted.
    let accepted_until = Instant::now() + Duration::from_secs(1);
    while server.active_connections() < 2 && Instant::now() < accepted_until {
        std::thread::yield_now();
    }
    assert_eq!(server.active_connections(), 2);

    let start = Instant::now();
    server.stop();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(!server.is_running());
    assert!(h.snapshot().len() >= 4);
    let rows = h.devices();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].source,
        Source::Device(IpAddr::from(Ipv4Addr::LOCALHOST))
    );
    assert_eq!(rows[0].counters.dns_refused, 1);
    assert_eq!(rows[0].counters.dns_success, 2); // UDP + TCP
    assert_eq!(rows[0].counters.http, 2); // GET + HEAD
    assert_eq!(rows[0].counters.other, 1); // only the unfinished HTTP request
    let mut cfg = config();
    cfg.dns_port = dns.port();
    cfg.http_port = http.port();
    let mut again = Server::start(cfg, h, None).unwrap();
    again.stop();
}
#[test]
fn failed_start_releases_dns() {
    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    for _ in 0..10 {
        let probe = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        let Ok(udp_probe) = UdpSocket::bind((Ipv4Addr::LOCALHOST, port)) else {
            continue;
        };
        drop(udp_probe);
        drop(probe);
        let mut c = config();
        c.dns_port = port;
        c.http_port = occupied.local_addr().unwrap().port();
        let error = match Server::start(c, History::default(), None) {
            Ok(_) => panic!("HTTP conflict was ignored"),
            Err(e) => e,
        };
        if error.starts_with("DNS") {
            continue;
        } // Another process won the reservation race.
        assert!(error.starts_with("HTTP :"), "{error}");
        assert!(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok());
        assert!(UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).is_ok());
        return;
    }
    panic!("Could not reserve a DNS port for the HTTP conflict test");
}
#[test]
fn bounded_history_and_config() {
    let h = History::default();
    for i in 0..5002 {
        h.push(Entry::device(
            peer(1, 53),
            Category::Other,
            "DNS",
            &i.to_string(),
            "A",
            "OK",
        ));
    }
    let s = h.snapshot();
    assert_eq!(s.len(), 5000);
    assert_eq!(s[0].target, "2");
    h.clear();
    assert!(h.snapshot().is_empty());
    let mut c = config();
    c.answer = Ipv4Addr::UNSPECIFIED;
    assert!(c.validate().is_err());
}
fn peer(last: u8, port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::new(192, 168, 1, last), port))
}
fn device(last: u8) -> Source {
    Source::Device(IpAddr::from([192, 168, 1, last]))
}
#[test]
fn counters_group_by_ip_and_outlive_the_history_limit() {
    let h = History::default();
    for i in 0..5002u16 {
        h.push(Entry::device(
            peer(42, 1024 + i),
            Category::DnsRefused,
            "DNS UDP",
            &i.to_string(),
            "A",
            "REFUSED",
        ));
    }
    h.push(Entry::device(
        peer(42, 80),
        Category::DnsSuccess,
        "DNS TCP",
        "ctest.cdn.nintendo.net",
        "A",
        "A local",
    ));
    h.push(Entry::device(
        peer(7, 5000),
        Category::Http,
        "HTTP",
        "ctest.cdn.nintendo.net/",
        "GET",
        "HTTP/1.1 200 OK",
    ));
    h.push(Entry::server("DNS UDP", "socket closed"));
    assert_eq!(h.snapshot().len(), MAX_ENTRIES);
    let rows = h.devices();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0],
        Row {
            source: device(7),
            counters: Counters {
                http: 1,
                ..Counters::default()
            },
            added: false,
        }
    );
    assert_eq!(
        rows[1],
        Row {
            source: device(42),
            counters: Counters {
                dns_refused: 5002,
                dns_success: 1,
                ..Counters::default()
            },
            added: false,
        }
    );
    assert_eq!(
        rows[2],
        Row {
            source: Source::Server,
            counters: Counters {
                other: 1,
                ..Counters::default()
            },
            added: false,
        }
    );
    assert_eq!(h.entries_of(device(7)).len(), 1);
    assert_eq!(h.entries_of(Source::Server)[0].client, "serveur");
    h.clear();
    assert!(h.devices().is_empty());
    assert!(h.snapshot().is_empty());
}
#[test]
fn devices_beyond_the_cap_share_one_row() {
    let h = History::default();
    let ip = |i: u32| SocketAddr::from((Ipv4Addr::from(0x0a00_0000 + i), 53));
    for i in 0..MAX_DEVICES as u32 + 3 {
        h.push(Entry::device(
            ip(i),
            Category::Other,
            "DNS UDP",
            "",
            "?",
            "x",
        ));
    }
    let rows = h.devices();
    assert_eq!(rows.len(), MAX_DEVICES + 1);
    assert_eq!(
        rows[MAX_DEVICES],
        Row {
            source: Source::Overflow,
            counters: Counters {
                other: 3,
                ..Counters::default()
            },
            added: false,
        }
    );
    assert_eq!(h.entries_of(Source::Overflow).len(), 3);
    // A device already listed keeps its own row once the cap is reached.
    h.push(Entry::device(
        ip(0),
        Category::Http,
        "HTTP",
        "/",
        "GET",
        "200",
    ));
    assert_eq!(h.devices()[0].counters.http, 1);
}
fn wait_for_entries(h: &History, count: usize) {
    let until = Instant::now() + Duration::from_secs(2);
    while h.snapshot().len() < count && Instant::now() < until {
        std::thread::yield_now();
    }
}
#[test]
fn answered_dns_tcp_connection_closing_is_not_an_error() {
    let h = History::default();
    let mut server = Server::start(config(), h.clone(), None).unwrap();
    let mut tcp = TcpStream::connect(server.dns_addr()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let q = query();
    tcp.write_all(&(q.len() as u16).to_be_bytes()).unwrap();
    tcp.write_all(&q).unwrap();
    let mut size = [0; 2];
    tcp.read_exact(&mut size).unwrap();
    let mut reply = vec![0; u16::from_be_bytes(size) as usize];
    tcp.read_exact(&mut reply).unwrap();
    drop(tcp);
    wait_for_entries(&h, 1);
    server.stop();
    assert_eq!(h.snapshot().len(), 1);
    assert_eq!(
        h.devices()[0].counters,
        Counters {
            dns_success: 1,
            ..Counters::default()
        }
    );
}
#[test]
fn dns_tcp_connection_without_a_query_is_still_an_error() {
    let h = History::default();
    let mut server = Server::start(config(), h.clone(), None).unwrap();
    drop(TcpStream::connect(server.dns_addr()).unwrap());
    wait_for_entries(&h, 1);
    server.stop();
    assert_eq!(
        h.devices()[0].counters,
        Counters {
            other: 1,
            ..Counters::default()
        }
    );
}
#[test]
fn added_devices_are_listed_survive_clear_and_bypass_the_cap() {
    let h = History::default();
    let manual = IpAddr::from([192, 168, 1, 200]);
    let from = |ip: IpAddr| {
        Entry::device(
            SocketAddr::new(ip, 53),
            Category::Http,
            "HTTP",
            "/",
            "GET",
            "200",
        )
    };
    assert!(h.add_device(manual));
    assert!(!h.add_device(manual));
    assert_eq!(
        h.devices(),
        [Row {
            source: Source::Device(manual),
            counters: Counters::default(),
            added: true
        }]
    );
    for i in 0..MAX_DEVICES as u32 {
        h.push(from(IpAddr::from(Ipv4Addr::from(0x0a00_0000 + i))));
    }
    h.push(from(manual));
    let rows = h.devices();
    assert_eq!(rows.len(), MAX_DEVICES + 1);
    assert!(rows.iter().all(|row| row.source != Source::Overflow));
    assert_eq!(rows.iter().filter(|row| row.added).count(), 1);
    // The cap still applies to detected devices.
    h.push(from(IpAddr::from([10, 9, 9, 9])));
    assert_eq!(h.devices().len(), MAX_DEVICES + 2);
    assert_eq!(h.entries_of(Source::Overflow).len(), 1);
    h.clear();
    assert_eq!(h.devices().len(), 1);
    h.push(from(manual));
    h.remove_device(manual);
    let rows = h.devices();
    assert_eq!(
        (rows.len(), rows[0].added, rows[0].counters.http),
        (1, false, 1)
    );
    h.clear();
    assert!(h.devices().is_empty());
}

/// Marker bytes echoed by the fake upstreams: the relay is a verbatim
/// copy, so any byte pattern proves the delivery.
const ECHO: &[u8] = b"upstream-reply-marker";

/// One forwarding rule for `pattern`, with or without its subdomains.
fn rule(pattern: &str, subdomains: bool) -> DnsRule {
    DnsRule {
        pattern: pattern.into(),
        subdomains,
    }
}
/// Forwarding state over one upstream: the rule list is shared with the
/// server exactly as the app will share it. The banned list stays
/// empty; the tests written for it use `forwarding_banned`.
fn forwarding(rules: Vec<DnsRule>, upstream: Arc<dyn Upstream>) -> DnsForwarding {
    forwarding_banned(rules, Vec::new(), upstream)
}
/// The same forwarding state with a banned list, shared with the
/// server the same way as the rules.
fn forwarding_banned(
    rules: Vec<DnsRule>,
    banned: Vec<DnsRule>,
    upstream: Arc<dyn Upstream>,
) -> DnsForwarding {
    DnsForwarding {
        rules: Arc::new(RwLock::new(rules)),
        banned: Arc::new(RwLock::new(banned)),
        upstream,
    }
}
/// One banned entry for `pattern`: an ordinary rule that also covers
/// every subdomain, as a shipped ban blocks a whole zone.
fn ban(pattern: &str) -> DnsRule {
    rule(pattern, true)
}
/// Scripted replies for one transport: each call pops one scripted
/// reply, echoes the default once the script runs out, or fails when a
/// failure kind is set. Calls are counted so tests can tell which
/// queries were forwarded, and over which transport.
#[derive(Default)]
struct FakeArm {
    default: Vec<u8>,
    scripted: Mutex<Vec<Vec<u8>>>,
    failure: Option<io::ErrorKind>,
    calls: AtomicUsize,
}
impl FakeArm {
    fn echoing(default: &[u8]) -> Self {
        Self {
            default: default.to_vec(),
            ..Self::default()
        }
    }
    fn failing() -> Self {
        Self {
            failure: Some(io::ErrorKind::ConnectionRefused),
            ..Self::default()
        }
    }
    fn answer(&self) -> io::Result<Vec<u8>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if let Some(kind) = self.failure {
            return Err(kind.into());
        }
        let mut scripted = self.scripted.lock().unwrap();
        Ok(if scripted.is_empty() {
            self.default.clone()
        } else {
            scripted.remove(0)
        })
    }
}
/// Scripted upstream: udp and tcp answer from separate arms, so a test
/// can script one transport and pin the other was never touched.
struct FakeUpstream {
    udp: FakeArm,
    tcp: FakeArm,
}
impl FakeUpstream {
    fn echoing(reply: &[u8]) -> Arc<Self> {
        Arc::new(Self {
            udp: FakeArm::echoing(reply),
            tcp: FakeArm::echoing(reply),
        })
    }
    fn failing() -> Arc<Self> {
        Arc::new(Self {
            udp: FakeArm::failing(),
            tcp: FakeArm::failing(),
        })
    }
    fn udp_calls(&self) -> usize {
        self.udp.calls.load(Ordering::Relaxed)
    }
    fn tcp_calls(&self) -> usize {
        self.tcp.calls.load(Ordering::Relaxed)
    }
    /// Total calls over both transports.
    fn calls(&self) -> usize {
        self.udp_calls() + self.tcp_calls()
    }
}
impl Upstream for FakeUpstream {
    fn udp(&self, _query: &[u8]) -> io::Result<Vec<u8>> {
        self.udp.answer()
    }
    fn tcp(&self, _query: &[u8]) -> io::Result<Vec<u8>> {
        self.tcp.answer()
    }
}
/// Upstream that answers after ~1 s: a relay must never block the
/// listener on it.
struct FakeSleepyUpstream {
    reply: Vec<u8>,
}
impl Upstream for FakeSleepyUpstream {
    fn udp(&self, _query: &[u8]) -> io::Result<Vec<u8>> {
        thread::sleep(Duration::from_secs(1));
        Ok(self.reply.clone())
    }
    fn tcp(&self, query: &[u8]) -> io::Result<Vec<u8>> {
        self.udp(query)
    }
}
/// Upstream playing a resolver whose own upstream is us: every query is
/// also sent back to the server from this socket (a different peer), then
/// echoed. The server address is installed before the first query.
struct LoopUpstream {
    echo: Vec<u8>,
    server: Mutex<Option<SocketAddr>>,
    socket: UdpSocket,
    calls: AtomicUsize,
}
impl LoopUpstream {
    fn new() -> Self {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        Self {
            echo: ECHO.to_vec(),
            server: Mutex::new(None),
            socket,
            calls: AtomicUsize::new(0),
        }
    }
    fn point_at(&self, server: SocketAddr) {
        *self.server.lock().unwrap() = Some(server);
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}
impl Upstream for LoopUpstream {
    fn udp(&self, query: &[u8]) -> io::Result<Vec<u8>> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let server = self
            .server
            .lock()
            .unwrap()
            .expect("the server address must be installed first");
        self.socket.send_to(query, server)?;
        Ok(self.echo.clone())
    }
    fn tcp(&self, _query: &[u8]) -> io::Result<Vec<u8>> {
        Ok(self.echo.clone())
    }
}
#[test]
fn allowed_names_are_relayed_and_others_still_refused() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    // The nintendo.net rule also matches the hosted name: the local
    // answer must win over forwarding.
    let rules = vec![rule("api.github.com", false), rule("nintendo.net", true)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    // Hosted name: today's local answer, never forwarded.
    udp.send_to(&query(), server.dns_addr()).unwrap();
    let mut b = [0; 1024];
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(&b[n - 4..n], &[192, 168, 50, 2]);
    // No rule, no forwarding: today's REFUSED.
    udp.send_to(&query_for("example.com"), server.dns_addr())
        .unwrap();
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(b[3] & 15, 5, "{:?}", &b[..n]);
    // Allowed name: the upstream echo, verbatim.
    udp.send_to(&query_for("api.github.com"), server.dns_addr())
        .unwrap();
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(&b[..n], ECHO);
    server.stop();
    // Only the allowed name ever reached the upstream.
    assert_eq!(upstream.calls(), 1);
    let entries = h.snapshot();
    let row = |target: &str| {
        entries
            .iter()
            .find(|e| e.target == target)
            .unwrap_or_else(|| panic!("no history row for {target}"))
    };
    assert_eq!(row("ctest.cdn.nintendo.net").result, "A local");
    assert_eq!(row("ctest.cdn.nintendo.net").category, Category::DnsSuccess);
    assert_eq!(row("example.com").result, "REFUSED");
    assert_eq!(row("example.com").category, Category::DnsRefused);
    assert_eq!(row("api.github.com").result, "Transmis");
    assert_eq!(row("api.github.com").category, Category::DnsSuccess);
    assert_eq!(entries.len(), 3);
}
#[test]
fn a_wildcard_rule_relays_and_a_dead_upstream_servfails() {
    let h = History::default();
    let upstream = FakeUpstream::failing();
    let rules = vec![rule("*.github.com", false)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let query = query_for("a.github.com");
    udp.send_to(&query, server.dns_addr()).unwrap();
    let mut b = [0; 1024];
    let n = udp.recv(&mut b).unwrap();
    // The wildcard matched (the upstream was called) but it is dead:
    // SERVFAIL, not REFUSED, echoing the query header.
    assert_eq!(b[3] & 15, 2, "{:?}", &b[..n]);
    assert_eq!(b[2] & 0x80, 0x80);
    assert_eq!(&b[..2], &query[..2]);
    assert_eq!(upstream.calls(), 1);
    server.stop();
    assert_eq!(h.snapshot().len(), 1);
    let entry = &h.snapshot()[0];
    assert_eq!(entry.result, "Amont indisponible");
    assert_eq!(entry.category, Category::Other);
    assert_eq!(entry.target, "a.github.com");
}
#[test]
fn a_slow_relay_does_not_block_the_listener() {
    let h = History::default();
    let upstream = Arc::new(FakeSleepyUpstream {
        reply: ECHO.to_vec(),
    });
    let rules = vec![rule("api.github.com", false)];
    let mut server = Server::start(config(), h.clone(), Some(forwarding(rules, upstream))).unwrap();
    let allowed = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    allowed
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    allowed
        .send_to(&query_for("api.github.com"), server.dns_addr())
        .unwrap();
    // A hosted-name query on a second socket while the relay is still
    // in flight: the listener must answer it immediately.
    let local = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    local
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let started = Instant::now();
    local.send_to(&query(), server.dns_addr()).unwrap();
    let mut b = [0; 1024];
    let n = local.recv(&mut b).unwrap();
    assert_eq!(&b[n - 4..n], &[192, 168, 50, 2]);
    assert!(
        started.elapsed() < Duration::from_millis(300),
        "the local answer waited for the relay: {:?}",
        started.elapsed()
    );
    // The relay finishes on its own schedule, after the local answer.
    let n = allowed.recv(&mut b).unwrap();
    assert_eq!(&b[..n], ECHO);
    let stop = Instant::now();
    server.stop();
    assert!(stop.elapsed() < Duration::from_secs(1));
    let rows = h.snapshot();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().filter(|e| e.result == "Transmis").count(), 1);
}
#[test]
fn a_relay_loop_is_cut_at_the_second_arrival_and_retries_are_not() {
    // A resolver whose upstream is us sends every relayed query back.
    let h = History::default();
    let upstream = Arc::new(LoopUpstream::new());
    let rules = vec![rule("api.github.com", false)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    upstream.point_at(server.dns_addr());
    let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    client
        .send_to(&query_for("api.github.com"), server.dns_addr())
        .unwrap();
    // The outer client still gets its echo.
    let mut b = [0; 1024];
    let n = client.recv(&mut b).unwrap();
    assert_eq!(&b[..n], ECHO);
    // The looped copies come from the fake's own socket. On the shared
    // loopback address the fake has the same peer IP as the client, so
    // the loop is cut right at its first arrival (a resolver on a
    // distinct IP would re-forward once and be cut at the second, as
    // the RelayGuard unit tests pin).
    let mut looped = [0; 1024];
    loop {
        upstream.socket.recv(&mut looped).unwrap();
        if looped[3] & 15 == 2 {
            assert_eq!(&looped[..2], &[0, 42]);
            assert_eq!(&looped[4..6], &[0, 1]);
            break;
        }
    }
    server.stop();
    // Only the client's relay: the looped copy never reached the fake.
    assert_eq!(upstream.calls(), 1);
    let rows = h.snapshot();
    assert_eq!(
        rows.iter()
            .filter(|e| e.result == "Boucle de relais")
            .count(),
        1
    );
    assert_eq!(rows.iter().filter(|e| e.result == "Transmis").count(), 1);
    // A genuine retry, same client socket and name but a fresh id like
    // any resolver, is relayed again rather than taken for a loop.
    let h2 = History::default();
    let plain = FakeUpstream::echoing(ECHO);
    let rules = vec![rule("api.github.com", false)];
    let mut again =
        Server::start(config(), h2.clone(), Some(forwarding(rules, plain.clone()))).unwrap();
    let retry = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    retry
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    for id in [7, 8] {
        retry
            .send_to(&query_with(id, "api.github.com"), again.dns_addr())
            .unwrap();
    }
    for _ in 0..2 {
        let n = retry.recv(&mut b).unwrap();
        assert_eq!(&b[..n], ECHO);
    }
    again.stop();
    assert_eq!(plain.calls(), 2);
    assert_eq!(
        h2.snapshot()
            .iter()
            .filter(|e| e.result == "Boucle de relais")
            .count(),
        0
    );
    assert_eq!(
        h2.snapshot()
            .iter()
            .filter(|e| e.result == "Transmis")
            .count(),
        2
    );
}

#[test]
fn the_same_id_for_the_a_and_aaaa_of_one_name_is_not_a_loop() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    let rules = vec![rule("api.github.com", false)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    // A stub resolver sends the A and AAAA queries of one name with the
    // same id from the same socket: two distinct queries, both relayed.
    for qtype in [1u16, 28] {
        udp.send_to(&query_typed(42, "api.github.com", qtype), server.dns_addr())
            .unwrap();
    }
    let mut b = [0; 1024];
    for _ in 0..2 {
        let n = udp.recv(&mut b).unwrap();
        assert_eq!(&b[..n], ECHO);
    }
    server.stop();
    assert_eq!(upstream.calls(), 2);
    let rows = h.snapshot();
    assert_eq!(rows.iter().filter(|e| e.result == "Transmis").count(), 2);
    assert_eq!(
        rows.iter()
            .filter(|e| e.result == "Boucle de relais")
            .count(),
        0
    );
}
#[test]
fn a_tcp_retry_of_a_truncated_udp_reply_is_not_a_loop() {
    let h = History::default();
    let query = query_with(7, "api.github.com");
    // The UDP arm answers with TC set, as a real upstream does when the
    // reply does not fit a datagram; the client then retries the same
    // query over DNS-over-TCP.
    let mut truncated = query[..12].to_vec();
    truncated[2] = 0x83; // QR + TC + RD
    let upstream = Arc::new(FakeUpstream {
        udp: FakeArm {
            scripted: Mutex::new(vec![truncated]),
            ..FakeArm::echoing(ECHO)
        },
        tcp: FakeArm::echoing(ECHO),
    });
    let rules = vec![rule("api.github.com", false)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    udp.send_to(&query, server.dns_addr()).unwrap();
    let mut b = [0; 1024];
    let n = udp.recv(&mut b).unwrap();
    // The scripted truncated reply: a 12-byte header with QR and TC.
    assert_eq!(n, 12);
    assert_eq!(b[2] & 0x02, 0x02, "the scripted reply must have TC set");
    // The same id, name and record type over TCP: a client fallback,
    // not a loop, so it relays and the echo comes back framed.
    let mut tcp = TcpStream::connect(server.dns_addr()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let reply = framed_exchange(&mut tcp, &query);
    drop(tcp);
    server.stop();
    assert_eq!(reply, ECHO);
    assert_eq!(upstream.udp_calls(), 1);
    assert_eq!(upstream.tcp_calls(), 1);
    let rows = h.snapshot();
    assert_eq!(rows.iter().filter(|e| e.result == "Transmis").count(), 2);
    assert_eq!(
        rows.iter()
            .filter(|e| e.result == "Boucle de relais")
            .count(),
        0
    );
}

/// One framed DNS-over-TCP exchange: send `query` with its length
/// prefix, return the framed reply payload.
fn framed_exchange(tcp: &mut TcpStream, query: &[u8]) -> Vec<u8> {
    tcp.write_all(&(query.len() as u16).to_be_bytes()).unwrap();
    tcp.write_all(query).unwrap();
    let mut size = [0; 2];
    tcp.read_exact(&mut size).unwrap();
    let mut reply = vec![0; u16::from_be_bytes(size) as usize];
    tcp.read_exact(&mut reply).unwrap();
    reply
}
#[test]
fn dns_tcp_allowed_names_are_relayed_verbatim() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    let rules = vec![rule("api.github.com", false)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    let mut tcp = TcpStream::connect(server.dns_addr()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let reply = framed_exchange(&mut tcp, &query_for("api.github.com"));
    drop(tcp);
    server.stop();
    // The upstream echo, framed and verbatim.
    assert_eq!(reply, ECHO);
    // Relayed over TCP only: the UDP arm was never touched.
    assert_eq!(upstream.tcp_calls(), 1);
    assert_eq!(upstream.udp_calls(), 0);
    let entries = h.snapshot();
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.target, "api.github.com");
    assert_eq!(entry.result, "Transmis");
    assert_eq!(entry.category, Category::DnsSuccess);
    assert_eq!(entry.protocol, "DNS TCP");
}
#[test]
fn dns_tcp_names_without_a_rule_keep_todays_refused() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    let rules = vec![rule("api.github.com", false)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    let mut tcp = TcpStream::connect(server.dns_addr()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let reply = framed_exchange(&mut tcp, &query_for("example.com"));
    drop(tcp);
    server.stop();
    // No rule, no forwarding: today's REFUSED, framed as before.
    assert_eq!(reply[3] & 15, 5, "{:?}", reply);
    assert_eq!(upstream.calls(), 0);
    let entries = h.snapshot();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].result, "REFUSED");
    assert_eq!(entries[0].category, Category::DnsRefused);
}
#[test]
fn dns_tcp_hosted_names_stay_local_even_when_a_rule_matches() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    // The rule also matches the hosted name: the local answer must win
    // over forwarding.
    let rules = vec![rule("nintendo.net", true)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    let mut tcp = TcpStream::connect(server.dns_addr()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let reply = framed_exchange(&mut tcp, &query());
    drop(tcp);
    server.stop();
    // Today's local answer for the hosted name.
    assert_eq!(&reply[reply.len() - 4..], &[192, 168, 50, 2]);
    // The rule matched but is_local won: never forwarded.
    assert_eq!(upstream.calls(), 0);
    let entries = h.snapshot();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].result, "A local");
    assert_eq!(entries[0].category, Category::DnsSuccess);
}
#[test]
fn dns_tcp_dead_upstream_servfails_the_relayed_query() {
    let h = History::default();
    let upstream = FakeUpstream::failing();
    let rules = vec![rule("*.github.com", false)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    let mut tcp = TcpStream::connect(server.dns_addr()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let query = query_for("a.github.com");
    let reply = framed_exchange(&mut tcp, &query);
    drop(tcp);
    server.stop();
    // The wildcard matched and the upstream was called over TCP, but it
    // is dead: SERVFAIL, not REFUSED, echoing the query header.
    assert_eq!(reply[3] & 15, 2, "{:?}", reply);
    assert_eq!(reply[2] & 0x80, 0x80);
    assert_eq!(&reply[..2], &query[..2]);
    assert_eq!(upstream.tcp_calls(), 1);
    let entries = h.snapshot();
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.result, "Amont indisponible");
    assert_eq!(entry.category, Category::Other);
    assert_eq!(entry.target, "a.github.com");
}
#[test]
fn dns_tcp_repeated_relay_of_the_same_key_is_cut_as_a_loop() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    let rules = vec![rule("api.github.com", false)];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding(rules, upstream.clone())),
    )
    .unwrap();
    let mut tcp = TcpStream::connect(server.dns_addr()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let query = query_with(9, "api.github.com");
    // The first copy relays...
    let first = framed_exchange(&mut tcp, &query);
    assert_eq!(first, ECHO);
    // ...and the same (peer, id, name) again inside the window is cut
    // as a loop: SERVFAIL echoing the header, never sent upstream.
    let second = framed_exchange(&mut tcp, &query);
    assert_eq!(second[3] & 15, 2, "{:?}", second);
    assert_eq!(&second[..2], &query[..2]);
    drop(tcp);
    server.stop();
    // Only the first copy reached the upstream.
    assert_eq!(upstream.tcp_calls(), 1);
    let entries = h.snapshot();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries.iter().filter(|e| e.result == "Transmis").count(), 1);
    let cut = entries
        .iter()
        .find(|e| e.result == "Boucle de relais")
        .unwrap();
    assert_eq!(cut.protocol, "DNS TCP");
}
#[test]
fn banned_names_answer_the_sinkhole_ahead_of_user_rules() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    // A user rule matches the same name: the ban is decided first, so
    // the query never relays.
    let rules = vec![rule("*.nintendo.net", false)];
    let banned = vec![ban("nintendo.net")];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding_banned(rules, banned, upstream.clone())),
    )
    .unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut b = [0; 1024];
    // The A query of a banned name: the sinkhole, rcode 0, one record.
    udp.send_to(&query_for("telemetry.nintendo.net"), server.dns_addr())
        .unwrap();
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(b[3] & 15, 0, "{:?}", &b[..n]);
    assert_eq!(b[7], 1, "{:?}", &b[..n]);
    assert_eq!(&b[n - 4..n], &[0, 0, 0, 0]);
    // The AAAA query of the same name: the unspecified address.
    udp.send_to(
        &query_typed(42, "telemetry.nintendo.net", 28),
        server.dns_addr(),
    )
    .unwrap();
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(b[3] & 15, 0, "{:?}", &b[..n]);
    assert_eq!(b[7], 1, "{:?}", &b[..n]);
    assert_eq!(&b[n - 16..n], &[0; 16]);
    // Any other record type: a clean empty answer, rcode 0, no records.
    udp.send_to(
        &query_typed(42, "telemetry.nintendo.net", 16),
        server.dns_addr(),
    )
    .unwrap();
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(b[3] & 15, 0, "{:?}", &b[..n]);
    assert_eq!(b[7], 0, "{:?}", &b[..n]);
    // The exact same A query again: nothing was relayed, so the relay
    // guard holds no key and the sinkhole answers a second time.
    udp.send_to(&query_for("telemetry.nintendo.net"), server.dns_addr())
        .unwrap();
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(b[3] & 15, 0, "{:?}", &b[..n]);
    assert_eq!(&b[n - 4..n], &[0, 0, 0, 0]);
    server.stop();
    // The rule matched too, but the ban won: the upstream was never
    // called.
    assert_eq!(upstream.calls(), 0);
    let rows = h.snapshot();
    assert_eq!(rows.len(), 4);
    for row in &rows {
        assert_eq!(row.target, "telemetry.nintendo.net");
        assert_eq!(row.result, "Banni");
        assert_eq!(row.category, Category::Banned);
    }
}
#[test]
fn hosted_names_stay_local_even_though_banned() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    // 90DNS's own list contains the ctest hosts: a hosted name keeps
    // its local answer even when it is banned.
    let banned = vec![ban("ctest.cdn.nintendo.net")];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding_banned(Vec::new(), banned, upstream.clone())),
    )
    .unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    udp.send_to(&query(), server.dns_addr()).unwrap();
    let mut b = [0; 1024];
    let n = udp.recv(&mut b).unwrap();
    // Today's local web-server answer, not the sinkhole.
    assert_eq!(&b[n - 4..n], &[192, 168, 50, 2]);
    server.stop();
    assert_eq!(upstream.calls(), 0);
    let rows = h.snapshot();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].result, "A local");
    assert_eq!(rows[0].category, Category::DnsSuccess);
}
#[test]
fn banned_answers_over_dns_tcp_mirror_udp() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    let banned = vec![ban("nintendo.net")];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding_banned(Vec::new(), banned, upstream.clone())),
    )
    .unwrap();
    let mut tcp = TcpStream::connect(server.dns_addr()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let reply = framed_exchange(&mut tcp, &query_for("telemetry.nintendo.net"));
    drop(tcp);
    wait_for_entries(&h, 1);
    server.stop();
    // The framed sinkhole answer: rcode 0, one A record, 0.0.0.0.
    assert_eq!(reply[3] & 15, 0, "{:?}", reply);
    assert_eq!(reply[7], 1, "{:?}", reply);
    assert_eq!(&reply[reply.len() - 4..], &[0, 0, 0, 0]);
    // Never relayed over either transport.
    assert_eq!(upstream.calls(), 0);
    let entries = h.snapshot();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].target, "telemetry.nintendo.net");
    assert_eq!(entries[0].result, "Banni");
    assert_eq!(entries[0].category, Category::Banned);
    assert_eq!(entries[0].protocol, "DNS TCP");
}
#[test]
fn unbanned_names_keep_their_behavior() {
    let h = History::default();
    let upstream = FakeUpstream::echoing(ECHO);
    // A banned list is present but matches nothing here: the rules and
    // today's REFUSED keep their meaning.
    let rules = vec![rule("api.github.com", false)];
    let banned = vec![ban("nintendo.net")];
    let mut server = Server::start(
        config(),
        h.clone(),
        Some(forwarding_banned(rules, banned, upstream.clone())),
    )
    .unwrap();
    let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    // A rule-matching name still relays, verbatim.
    udp.send_to(&query_for("api.github.com"), server.dns_addr())
        .unwrap();
    let mut b = [0; 1024];
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(&b[..n], ECHO);
    // An unknown name still keeps today's REFUSED.
    udp.send_to(&query_for("example.com"), server.dns_addr())
        .unwrap();
    let n = udp.recv(&mut b).unwrap();
    assert_eq!(b[3] & 15, 5, "{:?}", &b[..n]);
    server.stop();
    assert_eq!(upstream.calls(), 1);
    let rows = h.snapshot();
    assert_eq!(rows.len(), 2);
    let row = |target: &str| {
        rows.iter()
            .find(|e| e.target == target)
            .unwrap_or_else(|| panic!("no history row for {target}"))
    };
    assert_eq!(row("api.github.com").result, "Transmis");
    assert_eq!(row("api.github.com").category, Category::DnsSuccess);
    assert_eq!(row("example.com").result, "REFUSED");
    assert_eq!(row("example.com").category, Category::DnsRefused);
}
