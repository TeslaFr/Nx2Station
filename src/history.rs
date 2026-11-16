use std::{
    collections::{BTreeMap, VecDeque},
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
}
#[derive(Clone, Default)]
pub struct History(Arc<Mutex<State>>);
impl History {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
    pub fn push(&self, mut entry: Entry) {
        let mut state = self.state();
        if matches!(entry.source, Source::Device(_))
            && !state.counters.contains_key(&entry.source)
            && state
                .counters
                .keys()
                .filter(|source| matches!(source, Source::Device(_)))
                .count()
                >= MAX_DEVICES
        {
            entry.source = Source::Overflow;
        }
        let counters = state.counters.entry(entry.source).or_default();
        match entry.category {
            Category::DnsRefused => counters.dns_refused += 1,
            Category::DnsSuccess => counters.dns_success += 1,
            Category::Http => counters.http += 1,
            Category::Other => counters.other += 1,
        }
        if state.entries.len() == MAX_ENTRIES {
            state.entries.pop_front();
        }
        state.entries.push_back(entry);
    }
    pub fn snapshot(&self) -> Vec<Entry> {
        self.state().entries.iter().cloned().collect()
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
    /// One row per source, in display order.
    pub fn devices(&self) -> Vec<Row> {
        self.state()
            .counters
            .iter()
            .map(|(&source, &counters)| Row { source, counters })
            .collect()
    }
    pub fn clear(&self) {
        let mut state = self.state();
        state.entries.clear();
        state.counters.clear();
    }
}
