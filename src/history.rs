use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard},
    time::SystemTime,
};
/// Lines kept in memory, shared by every source.
pub const MAX_ENTRIES: usize = 5000;
/// Devices listed individually; later ones are counted as `Source::Overflow`.
pub const MAX_DEVICES: usize = 256;

/// Counter column an entry belongs to, decided by the server when it records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    DnsRefused,
    DnsSuccess,
    Http,
    Other,
    /// A name on the 90DNS block list, answered with the sinkhole:
    /// shown as its own result in the traffic windows, still counted
    /// in Others.
    Banned,
}
/// Who an entry is attributed to. The variant order is the display order:
/// devices by ascending address, then the overflow row, then the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    Device(IpAddr),
    Overflow,
    Server,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub dns_refused: u64,
    pub dns_success: u64,
    pub http: u64,
    pub other: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub source: Source,
    pub counters: Counters,
    /// Added by the user rather than only detected from its traffic.
    pub added: bool,
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub time: SystemTime,
    pub source: Source,
    pub category: Category,
    pub client: String,
    pub protocol: String,
    pub target: String,
    pub kind: String,
    pub result: String,
}
impl Entry {
    /// An exchange with, or a failure caused by, a network peer.
    pub fn device(
        peer: SocketAddr,
        category: Category,
        protocol: &str,
        target: &str,
        kind: &str,
        result: &str,
    ) -> Self {
        Self {
            time: SystemTime::now(),
            source: Source::Device(peer.ip()),
            category,
            client: peer.to_string(),
            protocol: protocol.into(),
            target: target.into(),
            kind: kind.into(),
            result: result.into(),
        }
    }
    /// A listener failure that no peer caused.
    pub fn server(protocol: &str, result: &str) -> Self {
        Self {
            time: SystemTime::now(),
            source: Source::Server,
            category: Category::Other,
            client: "serveur".into(),
            protocol: protocol.into(),
            target: String::new(),
            kind: "ERREUR".into(),
            result: result.into(),
        }
    }
}
#[derive(Default)]
struct State {
    entries: VecDeque<Entry>,
    // Not derived from `entries`: counters keep growing once old lines are dropped.
    counters: BTreeMap<Source, Counters>,
    // Devices the user added: always listed, even before any traffic.
    added: BTreeSet<IpAddr>,
}
impl State {
    /// Counted devices that take a slot of the `MAX_DEVICES` cap.
    fn detected(&self) -> usize {
        self.counters
            .keys()
            .filter(|source| matches!(source, Source::Device(ip) if !self.added.contains(ip)))
            .count()
    }
}
#[derive(Clone, Default)]
pub struct History(Arc<Mutex<State>>);
impl History {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn push(&self, mut entry: Entry) {
        let mut state = self.state();
        if let Source::Device(ip) = entry.source
            && !state.counters.contains_key(&entry.source)
            && !state.added.contains(&ip)
            && state.detected() >= MAX_DEVICES
        {
            entry.source = Source::Overflow;
        }
        let counters = state.counters.entry(entry.source).or_default();
        match entry.category {
            Category::DnsRefused => counters.dns_refused += 1,
            Category::DnsSuccess => counters.dns_success += 1,
            Category::Http => counters.http += 1,
            Category::Other | Category::Banned => counters.other += 1,
        }
        if state.entries.len() == MAX_ENTRIES {
            state.entries.pop_front();
        }
        state.entries.push_back(entry);
    }
    pub fn snapshot(&self) -> Vec<Entry> {
        self.state().entries.iter().cloned().collect()
    }
    /// The live counters of every known source, for a snapshot.
    pub fn counters(&self) -> BTreeMap<Source, Counters> {
        self.state().counters.clone()
    }
    /// Put back a snapshot taken before a clear. Whatever arrived since
    /// the clear is kept: its lines follow the restored ones and its
    /// counts are added to theirs.
    pub fn restore(&self, entries: Vec<Entry>, counters: BTreeMap<Source, Counters>) {
        let mut state = self.state();
        let mut merged: VecDeque<Entry> = entries.into();
        merged.extend(std::mem::take(&mut state.entries));
        while merged.len() > MAX_ENTRIES {
            merged.pop_front();
        }
        state.entries = merged;
        for (source, saved) in counters {
            let live = state.counters.entry(source).or_default();
            live.dns_refused += saved.dns_refused;
            live.dns_success += saved.dns_success;
            live.http += saved.http;
            live.other += saved.other;
        }
    }
    /// Retained lines of one source, oldest first.
    pub fn entries_of(&self, source: Source) -> Vec<Entry> {
        self.state()
            .entries
            .iter()
            .filter(|entry| entry.source == source)
            .cloned()
            .collect()
    }
    /// One row per counted source or added device, in display order.
    pub fn devices(&self) -> Vec<Row> {
        let state = self.state();
        let mut rows: BTreeMap<Source, Counters> = state
            .added
            .iter()
            .map(|&ip| (Source::Device(ip), Counters::default()))
            .collect();
        rows.extend(state.counters.iter().map(|(&source, &c)| (source, c)));
        rows.into_iter()
            .map(|(source, counters)| Row {
                source,
                counters,
                added: matches!(source, Source::Device(ip) if state.added.contains(&ip)),
            })
            .collect()
    }
    /// Lists a device even without traffic. Returns false if it already was added.
    pub fn add_device(&self, ip: IpAddr) -> bool {
        self.state().added.insert(ip)
    }
    /// Back to a merely detected device: its row stays only if it has counters.
    pub fn remove_device(&self, ip: IpAddr) {
        self.state().added.remove(&ip);
    }
    /// Resets counters and lines; added devices stay listed.
    pub fn clear(&self) {
        let mut state = self.state();
        state.entries.clear();
        state.counters.clear();
    }
}
