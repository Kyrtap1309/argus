//! Events, their total order and the queue that releases them in it.

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

use argus_core::Epoch;
use argus_core::id::NoradId;
use argus_core::pass::{Pass, SensorIndex};

/// Something that happens at one instant of a run.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A window of the lockstep propagation begins. Like every event, it
    /// reaches the sink only once its window has been simulated.
    WindowStart {
        /// The window start.
        t: Epoch,
    },
    /// A sensor starts seeing an object.
    PassStart {
        /// The pass start.
        t: Epoch,
        /// The object.
        norad: NoradId,
        /// The sensor.
        sensor: SensorIndex,
    },
    /// A sensor stops seeing an object; the event is at the pass end.
    PassEnd {
        /// The whole pass.
        pass: Pass,
    },
}

impl Event {
    /// The time of the event: a pass end is at [`Pass::end`].
    #[must_use]
    pub fn time(&self) -> Epoch {
        match self {
            Self::WindowStart { t } | Self::PassStart { t, .. } => *t,
            Self::PassEnd { pass } => pass.end,
        }
    }

    /// The order of events: TAI nanoseconds since the hifitime reference
    /// epoch, then the kind (`WindowStart` 0, `PassStart` 1, `PassEnd` 2),
    /// then NORAD id, then sensor index. A `WindowStart` has NORAD id 0 and
    /// sensor index 0.
    ///
    /// A start ranks before an end so that a zero-length pass (a grazing
    /// pass found as a single instant, or one starting at the run end)
    /// starts before it ends. Two passes of the same object and sensor
    /// never touch, since contiguous visibility is one pass, so a start
    /// before an end at the same instant is always right (ADR 0017).
    #[must_use]
    pub fn key(&self) -> (i128, u8, u64, u16) {
        let ns = self.time().to_tai_duration().total_nanoseconds();
        match self {
            Self::WindowStart { .. } => (ns, 0, 0, 0),
            Self::PassStart { norad, sensor, .. } => (ns, 1, norad.0, sensor.0),
            Self::PassEnd { pass } => (ns, 2, pass.norad.0, pass.sensor.0),
        }
    }
}

/// An event in the queue with its key and its push sequence number.
#[derive(Debug)]
struct Entry {
    key: (i128, u8, u64, u16),
    seq: u64,
    event: Event,
}

impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Entry {}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.key, self.seq).cmp(&(other.key, other.seq))
    }
}

/// A priority queue of events in [`Event::key`] order. Events with equal
/// keys leave in the order they were pushed, so the order is total.
#[derive(Debug, Default)]
pub struct EventQueue {
    heap: BinaryHeap<Reverse<Entry>>,
    next_seq: u64,
}

impl EventQueue {
    /// An empty queue.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `event`.
    pub fn push(&mut self, event: Event) {
        let entry = Entry {
            key: event.key(),
            seq: self.next_seq,
            event,
        };
        self.next_seq += 1;
        self.heap.push(Reverse(entry));
    }

    /// Removes and yields, in order, every event strictly before `t`.
    /// Events at `t` stay, so a `WindowStart` at `t` pushed later still
    /// comes first among them.
    pub fn pop_until(&mut self, t: Epoch) -> impl Iterator<Item = Event> + '_ {
        let limit = t.to_tai_duration().total_nanoseconds();
        std::iter::from_fn(move || {
            if self.heap.peek()?.0.key.0 < limit {
                self.heap.pop().map(|Reverse(entry)| entry.event)
            } else {
                None
            }
        })
    }

    /// Removes and yields every event, in order.
    pub fn drain(&mut self) -> impl Iterator<Item = Event> + '_ {
        std::iter::from_fn(move || self.heap.pop().map(|Reverse(entry)| entry.event))
    }

    /// The number of events waiting.
    #[must_use]
    pub fn len(&self) -> usize {
        self.heap.len()
    }

    /// Whether no event is waiting.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }
}

/// Receives the events of a run, in order.
pub trait EventSink {
    /// Called once per event.
    fn on_event(&mut self, event: &Event);
}

impl<F: FnMut(&Event)> EventSink for F {
    fn on_event(&mut self, event: &Event) {
        self(event);
    }
}
