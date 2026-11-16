use nx2_station::{
    config::Config,
    history::{Category, Counters, Entry, History, MAX_DEVICES, MAX_ENTRIES, Row, Source},
    server::Server,
};
use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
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
    let mut p = vec![0, 42, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        p.push(label.len() as u8);
        p.extend(label.as_bytes());
    }
    p.extend([0, 0, 1, 0, 1]);
    p
}
#[test]
fn actual_udp_tcp_http_and_restart() {
    let h = History::default();
    let mut server = Server::start(config(), h.clone()).unwrap();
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
    let mut again = Server::start(cfg, h).unwrap();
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
        let error = match Server::start(c, History::default()) {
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
    let mut server = Server::start(config(), h.clone()).unwrap();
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
    let mut server = Server::start(config(), h.clone()).unwrap();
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
