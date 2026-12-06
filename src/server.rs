use crate::{
    config::Config,
    dns::{self, DnsRule},
    history::{Category, Entry, History},
    http,
};
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
const WAIT: Duration = Duration::from_millis(50);
const DEADLINE: Duration = Duration::from_secs(3);
const MAX_CLIENTS: usize = 64;
/// Window in which relaying the same (peer, transport, id, type, name)
/// again is a loop.
const RELAY_WINDOW: Duration = Duration::from_secs(10);
/// Entries kept before the loop guard clears itself entirely.
const RELAY_CAP: usize = 256;

/// The resolver allowed queries are relayed to. The implementation owns
/// timeouts and retries, so a call always returns.
pub trait Upstream: Send + Sync {
    fn udp(&self, query: &[u8]) -> io::Result<Vec<u8>>;
    fn tcp(&self, query: &[u8]) -> io::Result<Vec<u8>>;
}
/// Live forwarding state: the rule list and the banned list shared with
/// the app, and the upstream allowed queries are relayed to. Passing
/// `None` to `Server::start` keeps the refuse-all behavior of today.
#[derive(Clone)]
pub struct DnsForwarding {
    pub rules: Arc<RwLock<Vec<DnsRule>>>,
    /// Banned names, answered with the sinkhole ahead of the rules.
    pub banned: Arc<RwLock<Vec<DnsRule>>>,
    pub upstream: Arc<dyn Upstream>,
}

pub struct Server {
    stop: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    clients: Arc<AtomicUsize>,
    task: Option<JoinHandle<()>>,
    dns: SocketAddr,
    http: SocketAddr,
}
impl Server {
    pub fn start(
        config: Config,
        history: History,
        forwarding: Option<DnsForwarding>,
    ) -> Result<Self, String> {
        config.validate()?;
        let (udp, tcp, dns) = if config.dns_port == 0 {
            bind_ephemeral_dns(|| TcpListener::bind((config.listen, 0)))?
        } else {
            let udp = UdpSocket::bind((config.listen, config.dns_port))
                .map_err(|e| format!("DNS UDP : {e}"))?;
            let dns = udp.local_addr().map_err(|e| e.to_string())?;
            let tcp = TcpListener::bind(dns).map_err(|e| format!("DNS TCP : {e}"))?;
            (udp, tcp, dns)
        };
        // Relay workers reply from the same socket the client queried.
        let udp = Arc::new(udp);
        let web = TcpListener::bind((config.listen, config.http_port))
            .map_err(|e| format!("HTTP : {e}"))?;
        let http = web.local_addr().map_err(|e| e.to_string())?;
        udp.set_nonblocking(true).map_err(|e| e.to_string())?;
        tcp.set_nonblocking(true).map_err(|e| e.to_string())?;
        web.set_nonblocking(true).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let running = Arc::new(AtomicBool::new(true));
        let clients = Arc::new(AtomicUsize::new(0));
        let client_count = clients.clone();
        let cancel = stop.clone();
        let alive = running.clone();
        // Loop memory shared by the UDP loop and the per-connection DNS
        // threads: both relay paths must see the same
        // (peer, transport, id, type, name).
        let guard = Arc::new(Mutex::new(RelayGuard::default()));
        let task = thread::Builder::new()
            .name("nx2station-listeners".into())
            .spawn(move || {
                let mut workers: Vec<JoinHandle<()>> = Vec::new();
                let mut buf = [0; 4096];
                'serve: while !cancel.load(Ordering::Relaxed) {
                    // Bound each batch so UDP traffic cannot starve TCP or shutdown.
                    for _ in 0..64 {
                        match udp.recv_from(&mut buf) {
                            Ok((n, peer)) => {
                                let packet = &buf[..n];
                                // The routing shared with the
                                // DNS-over-TCP handler, so the two
                                // paths cannot drift.
                                let routed = route(packet, forwarding.as_ref());
                                match routed {
                                    Routed::Relay(name, qtype, upstream) => {
                                        let id = u16::from_be_bytes([packet[0], packet[1]]);
                                        if workers.len() >= MAX_CLIENTS {
                                            // No worker slot: answer SERVFAIL rather
                                            // than silently drop the query.
                                            let _ = udp.send_to(&dns::servfail(packet), peer);
                                            history.push(Entry::device(
                                                peer,
                                                Category::Other,
                                                "DNS UDP",
                                                "",
                                                "REFUS",
                                                "Limite de connexions",
                                            ));
                                        } else if guard
                                            .lock()
                                            .unwrap_or_else(|p| p.into_inner())
                                            .seen(peer.ip(), Transport::Udp, id, qtype, &name)
                                        {
                                            // The same (peer, transport, id,
                                            // type, name) inside the window is
                                            // a resolver loop pointing back at
                                            // us, not a client retry: a retry
                                            // comes with a fresh id, and a
                                            // follow-up over TCP or for
                                            // another record type is a
                                            // different key.
                                            let _ = udp.send_to(&dns::servfail(packet), peer);
                                            servfail_to(
                                                &history,
                                                peer,
                                                "DNS UDP",
                                                packet,
                                                "Boucle de relais",
                                            );
                                        } else {
                                            let socket = udp.clone();
                                            let h = history.clone();
                                            let query = packet.to_vec();
                                            let count = client_count.clone();
                                            match thread::Builder::new()
                                                .name("nx2station-relay".into())
                                                .spawn(move || {
                                                    count.fetch_add(1, Ordering::Relaxed);
                                                    let _active = ActiveClient(count);
                                                    relay_query(
                                                        &socket,
                                                        peer,
                                                        &query,
                                                        upstream.as_ref(),
                                                        &h,
                                                    );
                                                }) {
                                                Ok(t) => workers.push(t),
                                                Err(e) => {
                                                    // Without a worker the query can
                                                    // only fail closed.
                                                    let _ =
                                                        udp.send_to(&dns::servfail(packet), peer);
                                                    servfail_to(
                                                        &history,
                                                        peer,
                                                        "DNS UDP",
                                                        packet,
                                                        "Amont indisponible",
                                                    );
                                                    history.push(Entry::server(
                                                        "DNS UDP",
                                                        &e.to_string(),
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                    Routed::Banned => {
                                        // A banned name: the sinkhole answer,
                                        // sent from the shared socket. Nothing is
                                        // relayed, so there is no loop key and the
                                        // guard is never consulted. An undecodable
                                        // packet cannot normally reach here (the
                                        // name was decoded to decide); it keeps the
                                        // error row of today's answer path.
                                        let response = dns::sinkhole(packet);
                                        // Only a reply that was actually sent counts as an answer.
                                        let (result, category) = match &response {
                                            Ok(r) => match udp.send_to(r, peer) {
                                                Ok(_) => ("Banni".to_owned(), Category::Banned),
                                                Err(e) => (e.to_string(), Category::Other),
                                            },
                                            Err(e) => (e.clone(), Category::Other),
                                        };
                                        log_dns(
                                            &history, peer, "DNS UDP", packet, &result, category,
                                        );
                                    }
                                    Routed::Answer => {
                                        // Today's answer path, unchanged: hosted
                                        // names answered, the rest REFUSED, invalid
                                        // packets only logged.
                                        let response = dns::respond(packet, config.answer);
                                        // Only a reply that was actually sent counts as an answer.
                                        let (result, category) = match &response {
                                            Ok(r) => match udp.send_to(r, peer) {
                                                Ok(_) => {
                                                    let (result, category) = dns_result(r);
                                                    (result.to_owned(), category)
                                                }
                                                Err(e) => (e.to_string(), Category::Other),
                                            },
                                            Err(e) => (e.clone(), Category::Other),
                                        };
                                        log_dns(
                                            &history, peer, "DNS UDP", packet, &result, category,
                                        );
                                    }
                                }
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(e) => {
                                history.push(Entry::server("DNS UDP", &e.to_string()));
                                break 'serve;
                            }
                        }
                    }
                    for (listener, is_http) in [(&tcp, false), (&web, true)] {
                        for _ in 0..16 {
                            match listener.accept() {
                                Ok((stream, peer)) => {
                                    if workers.len() >= MAX_CLIENTS {
                                        history.push(Entry::device(
                                            peer,
                                            Category::Other,
                                            "TCP",
                                            "",
                                            "REFUS",
                                            "Limite de connexions",
                                        ));
                                        continue;
                                    }
                                    let stop = cancel.clone();
                                    let h = history.clone();
                                    let address = config.answer;
                                    let client_count = client_count.clone();
                                    // Both fields are Arcs: the whole
                                    // forwarding state clones cheaply into
                                    // the client thread.
                                    let forwarding = forwarding.clone();
                                    // The same loop memory as the UDP relay.
                                    let guard = guard.clone();
                                    match thread::Builder::new()
                                        .name("nx2station-client".into())
                                        .spawn(move || {
                                            client_count.fetch_add(1, Ordering::Relaxed);
                                            let _active = ActiveClient(client_count);
                                            if let Err(e) = handle(
                                                stream,
                                                peer,
                                                is_http,
                                                address,
                                                &stop,
                                                &h,
                                                forwarding.as_ref(),
                                                &guard,
                                            ) {
                                                h.push(Entry::device(
                                                    peer,
                                                    Category::Other,
                                                    if is_http { "HTTP" } else { "DNS TCP" },
                                                    "",
                                                    "ERREUR",
                                                    &e.to_string(),
                                                ));
                                            }
                                        }) {
                                        Ok(t) => workers.push(t),
                                        Err(e) => {
                                            history.push(Entry::server("TCP", &e.to_string()))
                                        }
                                    }
                                }
                                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                                Err(e) => {
                                    history.push(Entry::server("TCP", &e.to_string()));
                                    break 'serve;
                                }
                            }
                        }
                    }
                    let mut i = 0;
                    while i < workers.len() {
                        if workers[i].is_finished() {
                            let _ = workers.swap_remove(i).join();
                        } else {
                            i += 1;
                        }
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                cancel.store(true, Ordering::Relaxed);
                for worker in workers {
                    let _ = worker.join();
                }
                alive.store(false, Ordering::Relaxed);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            stop,
            running,
            clients,
            task: Some(task),
            dns,
            http,
        })
    }
    pub fn dns_addr(&self) -> SocketAddr {
        self.dns
    }
    pub fn http_addr(&self) -> SocketAddr {
        self.http
    }
    pub fn active_connections(&self) -> usize {
        self.clients.load(Ordering::Relaxed)
    }
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.task.take() {
            let _ = t.join();
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn bind_ephemeral_dns(
    mut bind_tcp: impl FnMut() -> io::Result<TcpListener>,
) -> Result<(UdpSocket, TcpListener, SocketAddr), String> {
    // TCP and UDP can draw from different ephemeral ranges. Ask TCP
    // for a port and keep the listener open while trying the same port
    // on UDP. Retry a collision or a protocol-specific reservation.
    let mut attempts = 32;
    loop {
        attempts -= 1;
        let tcp = bind_tcp().map_err(|e| format!("DNS TCP : {e}"))?;
        let dns = tcp.local_addr().map_err(|e| e.to_string())?;
        match UdpSocket::bind(dns) {
            Ok(udp) => return Ok((udp, tcp, dns)),
            Err(e)
                if attempts > 0
                    && matches!(
                        e.kind(),
                        io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                    ) => {}
            Err(e) => return Err(format!("DNS UDP : {e}")),
        }
    }
}

fn dns_result(r: &[u8]) -> (&'static str, Category) {
    if r[3] & 15 == 5 {
        ("REFUSED", Category::DnsRefused)
    } else if r[7] == 0 {
        ("NODATA", Category::Other)
    } else {
        ("A local", Category::DnsSuccess)
    }
}
fn log_dns(
    h: &History,
    peer: SocketAddr,
    protocol: &str,
    p: &[u8],
    result: &str,
    category: Category,
) {
    let (name, kind) = dns::question(p)
        .map(|(n, k, _)| {
            (
                n,
                match k {
                    1 => "A".into(),
                    28 => "AAAA".into(),
                    _ => k.to_string(),
                },
            )
        })
        .unwrap_or(("Paquet invalide".into(), "?".into()));
    h.push(Entry::device(
        peer, category, protocol, &name, &kind, result,
    ));
}
/// Log the row of a SERVFAIL built from `packet`, once the caller has
/// delivered it back to `peer`: `reason` is the stored result, the
/// question name decoded as in `log_dns`.
fn servfail_to(h: &History, peer: SocketAddr, protocol: &str, packet: &[u8], reason: &str) {
    log_dns(h, peer, protocol, packet, reason, Category::Other);
}
/// Relay one query and answer the original peer with the upstream reply,
/// verbatim, from the shared socket.
fn relay_query(
    socket: &UdpSocket,
    peer: SocketAddr,
    query: &[u8],
    upstream: &dyn Upstream,
    h: &History,
) {
    match upstream.udp(query) {
        Ok(reply) => match socket.send_to(&reply, peer) {
            // Only a reply that was actually sent counts as an answer.
            Ok(_) => log_dns(h, peer, "DNS UDP", query, "Transmis", Category::DnsSuccess),
            Err(e) => log_dns(h, peer, "DNS UDP", query, &e.to_string(), Category::Other),
        },
        // A failing or absent upstream fails closed instead of leaving
        // the query unanswered.
        Err(_) => {
            let _ = socket.send_to(&dns::servfail(query), peer);
            servfail_to(h, peer, "DNS UDP", query, "Amont indisponible");
        }
    }
}
/// The forwarding decision for a decoded query name, shared by the UDP
/// loop and the DNS-over-TCP handler so the two paths cannot drift.
enum Decision {
    /// A hosted name: today's local answer.
    Local,
    /// A banned name: the sinkhole answer, never relayed.
    Banned,
    /// The first matching rule: relay to the upstream.
    Rule,
    /// Everything else: today's REFUSED.
    Refuse,
}
/// Decide how a decoded name is answered: a hosted name keeps today's
/// local answer (the shipped banned lists contain the ctest/conntest
/// hosts, so Local must keep winning over Banned), a banned name is
/// answered with the sinkhole ahead of the rules, the first matching
/// rule relays to the upstream, and everything else keeps today's
/// REFUSED.
fn decide(
    name: &str,
    rules: &Arc<RwLock<Vec<DnsRule>>>,
    banned: &Arc<RwLock<Vec<DnsRule>>>,
) -> Decision {
    if dns::is_local(name) {
        Decision::Local
    } else if banned
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .any(|rule| dns::rule_matches(rule, name))
    {
        Decision::Banned
    } else if rules
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .any(|rule| dns::rule_matches(rule, name))
    {
        Decision::Rule
    } else {
        Decision::Refuse
    }
}
/// What one decoded query is routed to, computed once and shared by the
/// UDP loop and the DNS-over-TCP handler so the two paths cannot
/// drift.
enum Routed {
    /// Relay to the upstream: the loop-key parts and the upstream.
    Relay(String, u16, Arc<dyn Upstream>),
    /// A banned name: the sinkhole answer, never relayed.
    Banned,
    /// Today's answer path: hosted names answered, the rest REFUSED,
    /// invalid packets only logged.
    Answer,
}
/// Decode one query and route it through the decision shared by both
/// paths: a rule-matching name relays, a banned name is answered with
/// the sinkhole, and everything else - no forwarding at all, an
/// undecodable packet, a hosted name, no matching rule - keeps today's
/// answer path.
fn route(packet: &[u8], forwarding: Option<&DnsForwarding>) -> Routed {
    let Some(f) = forwarding else {
        return Routed::Answer;
    };
    let Ok((name, qtype, _)) = dns::question(packet) else {
        return Routed::Answer;
    };
    match decide(&name, &f.rules, &f.banned) {
        Decision::Rule => Routed::Relay(name, qtype, f.upstream.clone()),
        Decision::Banned => Routed::Banned,
        Decision::Local | Decision::Refuse => Routed::Answer,
    }
}
/// Which relay path a query arrived on. Part of the loop key: a stub
/// resolver sends the A and AAAA queries of one name with the same id,
/// and a truncated answer is retried over the other transport, so only
/// the exact repetition of one query is a loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Transport {
    Udp,
    Tcp,
}
/// Memory of relayed queries, keyed by (peer, transport, query id,
/// query type, name). A client retrying comes with a fresh id, a
/// follow-up query over the other transport or for another record type
/// is a different key, and a loop arrives from the resolver's address:
/// only a real repetition can hit, meaning the same query was forwarded
/// to the same place twice.
#[derive(Default)]
struct RelayGuard {
    entries: HashMap<(IpAddr, Transport, u16, u16, String), Instant>,
}
impl RelayGuard {
    /// Mark the key and answer whether it was already seen inside the
    /// window. A full map clears entirely rather than grow unbounded.
    fn seen(
        &mut self,
        peer: IpAddr,
        transport: Transport,
        id: u16,
        qtype: u16,
        name: &str,
    ) -> bool {
        let now = Instant::now();
        self.entries
            .retain(|_, at| now.duration_since(*at) < RELAY_WINDOW);
        if self.entries.len() >= RELAY_CAP {
            self.entries.clear();
        }
        let key = (peer, transport, id, qtype, name.to_owned());
        let hit = self.entries.contains_key(&key);
        self.entries.insert(key, now);
        hit
    }
}
fn interrupted(stop: &AtomicBool, until: Instant) -> io::Result<()> {
    if stop.load(Ordering::Relaxed) || Instant::now() >= until {
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "Requête annulée ou délai dépassé",
        ))
    } else {
        Ok(())
    }
}
fn read_exact(
    stream: &mut TcpStream,
    mut buf: &mut [u8],
    stop: &AtomicBool,
    until: Instant,
) -> io::Result<()> {
    while !buf.is_empty() {
        interrupted(stop, until)?;
        match stream.read(buf) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => buf = &mut buf[n..],
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
fn write_all(
    stream: &mut TcpStream,
    mut buf: &[u8],
    stop: &AtomicBool,
    until: Instant,
) -> io::Result<()> {
    while !buf.is_empty() {
        interrupted(stop, until)?;
        match stream.write(buf) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => buf = &buf[n..],
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn handle(
    mut stream: TcpStream,
    peer: SocketAddr,
    is_http: bool,
    address: std::net::Ipv4Addr,
    stop: &AtomicBool,
    h: &History,
    forwarding: Option<&DnsForwarding>,
    guard: &Mutex<RelayGuard>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(WAIT))?;
    stream.set_write_timeout(Some(WAIT))?;
    let until = Instant::now() + DEADLINE;
    if is_http {
        let mut data = Vec::new();
        let mut byte = [0];
        while !data.ends_with(b"\r\n\r\n") {
            if data.len() >= 8192 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "En-têtes HTTP trop longs",
                ));
            }
            read_exact(&mut stream, &mut byte, stop, until)?;
            data.push(byte[0]);
        }
        let text = std::str::from_utf8(&data).map_err(|_| io::ErrorKind::InvalidData)?;
        let mut lines = text.split("\r\n");
        let parts: Vec<_> = lines.next().unwrap_or("").split_whitespace().collect();
        if parts.len() != 3 || !matches!(parts[2], "HTTP/1.1" | "HTTP/1.0") {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let hosts: Vec<_> = lines
            .filter_map(|l| l.split_once(':'))
            .filter(|(k, _)| k.eq_ignore_ascii_case("host"))
            .map(|(_, v)| v.trim())
            .collect();
        if hosts.len() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Un en-tête Host est requis",
            ));
        }
        let response = http::respond(parts[0], hosts[0], parts[1]);
        let status = std::str::from_utf8(&response)
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("");
        write_all(&mut stream, &response, stop, until)?;
        h.push(Entry::device(
            peer,
            Category::Http,
            "HTTP",
            &format!("{}{}", hosts[0], parts[1]),
            parts[0],
            status,
        ));
    } else {
        // Support multiple framed queries on one DNS TCP connection.
        let mut answered = false;
        loop {
            let mut size = [0; 2];
            match read_exact(&mut stream, &mut size, stop, until) {
                // The client is done: closing or idling after an answer is the
                // normal end of a DNS TCP exchange, not a failure to report.
                Err(e)
                    if answered
                        && matches!(
                            e.kind(),
                            io::ErrorKind::UnexpectedEof | io::ErrorKind::TimedOut
                        ) =>
                {
                    return Ok(());
                }
                result => result?,
            }
            let len = u16::from_be_bytes(size) as usize;
            if !(12..=4096).contains(&len) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut packet = vec![0; len];
            read_exact(&mut stream, &mut packet, stop, until)?;
            // The routing shared with the UDP loop, so the two paths
            // cannot drift.
            let routed = route(&packet, forwarding);
            // The reply to frame and the row to log, delivered through
            // the single write path below.
            let (response, result, category) = match routed {
                Routed::Relay(name, qtype, upstream) => {
                    // The same loop memory as the UDP relay: a repeated
                    // (peer, transport, id, type, name) inside the window
                    // is a resolver pointing back at us, not a client
                    // retry.
                    let id = u16::from_be_bytes([packet[0], packet[1]]);
                    if guard.lock().unwrap_or_else(|p| p.into_inner()).seen(
                        peer.ip(),
                        Transport::Tcp,
                        id,
                        qtype,
                        &name,
                    ) {
                        // The row servfail_to writes on the UDP side.
                        (dns::servfail(&packet), "Boucle de relais", Category::Other)
                    } else {
                        // One attempt, no retry: the per-connection
                        // deadline bounds the wait, a failure fails
                        // closed.
                        match upstream.tcp(&packet) {
                            // The upstream reply goes back verbatim.
                            Ok(reply) => (reply, "Transmis", Category::DnsSuccess),
                            Err(_) => (
                                dns::servfail(&packet),
                                "Amont indisponible",
                                Category::Other,
                            ),
                        }
                    }
                }
                // A banned name: the framed sinkhole reply. Nothing is
                // relayed, so there is no loop key and the guard is
                // never consulted. An undecodable packet cannot
                // normally reach here (the name was decoded to
                // decide); it keeps today's invalid-data error, exactly
                // like `respond` below.
                Routed::Banned => {
                    let reply = dns::sinkhole(&packet)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                    (reply, "Banni", Category::Banned)
                }
                // Today's answer path, unchanged: hosted names answered,
                // the rest REFUSED, invalid packets reported as an error.
                Routed::Answer => {
                    let response = dns::respond(&packet, address)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
                    let (result, category) = dns_result(&response);
                    (response, result, category)
                }
            };
            write_all(
                &mut stream,
                &(response.len() as u16).to_be_bytes(),
                stop,
                until,
            )?;
            write_all(&mut stream, &response, stop, until)?;
            log_dns(h, peer, "DNS TCP", &packet, result, category);
            answered = true;
        }
    }
    Ok(())
}

struct ActiveClient(Arc<AtomicUsize>);
impl Drop for ActiveClient {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ephemeral_dns_retries_when_the_first_tcp_port_is_busy_on_udp() {
        let find_pair = || {
            (0..32)
                .find_map(|_| {
                    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
                    let udp = UdpSocket::bind(tcp.local_addr().unwrap()).ok()?;
                    Some((tcp, udp))
                })
                .expect("a shared TCP and UDP port")
        };

        let (blocked_tcp, blocked_udp) = find_pair();
        let (available_tcp, available_udp) = find_pair();
        let expected = available_tcp.local_addr().unwrap();
        drop(available_udp);
        let mut candidates = [blocked_tcp, available_tcp].into_iter();
        let (udp, tcp, address) =
            bind_ephemeral_dns(|| Ok(candidates.next().expect("two candidates"))).unwrap();

        assert_eq!(address, expected);
        assert_eq!(udp.local_addr().unwrap(), expected);
        assert_eq!(tcp.local_addr().unwrap(), expected);
        drop(blocked_udp);
    }

    #[test]
    fn the_guard_hits_only_on_a_repetition_of_the_same_key() {
        let mut guard = RelayGuard::default();
        let client = IpAddr::from([192, 168, 1, 5]);
        // The first sight of a key relays...
        assert!(!guard.seen(client, Transport::Udp, 42, 1, "api.github.com"));
        // ...and its repetition inside the window is a loop.
        assert!(guard.seen(client, Transport::Udp, 42, 1, "api.github.com"));
        // A loop arrives from a different peer (the resolver's address):
        // that first copy relays once, the second is cut.
        let resolver = IpAddr::from([192, 168, 1, 9]);
        assert!(!guard.seen(resolver, Transport::Udp, 42, 1, "api.github.com"));
        assert!(guard.seen(resolver, Transport::Udp, 42, 1, "api.github.com"));
        // A genuine retry comes with a fresh id and still relays.
        assert!(!guard.seen(client, Transport::Udp, 43, 1, "api.github.com"));
        // The same id over another record type or transport is a
        // follow-up query, not a loop.
        assert!(!guard.seen(client, Transport::Udp, 42, 28, "api.github.com"));
        assert!(!guard.seen(client, Transport::Tcp, 42, 1, "api.github.com"));
    }
    #[test]
    fn a_full_guard_map_clears_entirely_instead_of_growing() {
        let mut guard = RelayGuard::default();
        let peer = IpAddr::from([10, 0, 0, 1]);
        assert!(!guard.seen(peer, Transport::Udp, 0, 1, "a.example"));
        for i in 1..=RELAY_CAP as u16 {
            let _ = guard.seen(peer, Transport::Udp, i, 1, "a.example");
        }
        // The map reached the cap and cleared, so even a key seen before
        // the fill relays again rather than the map growing unbounded.
        assert!(!guard.seen(peer, Transport::Udp, 0, 1, "a.example"));
    }
}
