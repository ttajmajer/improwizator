//! Pure timing of the MIDI clock sent to external gear. No I/O, no clock.
//!
//! 24 pulses per quarter note make 96 pulses per 4/4 bar, one every [`TICKS_PER_PULSE`] ticks of
//! the grid in [`crate::grid`]. Pulse `k` of a bar is `tick_time(bar_start, bar_len, 20 * k)`:
//! integer nanoseconds, floored, so there is no drift and neighbouring gaps differ by at most 1 ns.

use crate::grid::{tick_time, TICKS_PER_BAR, TICKS_PER_BEAT};
use crate::outputs::PortId;

/// MIDI clock resolution: pulses per quarter note.
pub const PPQN: u32 = 24;
/// Grid ticks between two clock pulses.
pub const TICKS_PER_PULSE: u32 = TICKS_PER_BEAT / PPQN;
pub const PULSES_PER_BAR: u32 = TICKS_PER_BAR / TICKS_PER_PULSE;

/// Timing Clock (real-time message).
pub const MIDI_CLOCK: u8 = 0xF8;
pub const MIDI_START: u8 = 0xFA;
pub const MIDI_STOP: u8 = 0xFC;

/// Default output port of the clock: the fourth port, after Pad, Bass and Arp.
pub const SYNC_PORT: PortId = 3;

/// Time of pulse `pulse` (0..[`PULSES_PER_BAR`]) in a bar that starts at `bar_start_ns` and lasts
/// `bar_len_ns`.
pub fn pulse_time(bar_start_ns: u64, bar_len_ns: u64, pulse: u32) -> u64 {
    tick_time(bar_start_ns, bar_len_ns, pulse * TICKS_PER_PULSE)
}

/// Small copyable set of output ports (indices below [`PortSet::CAPACITY`]), iterated in
/// ascending order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PortSet(u32);

impl PortSet {
    pub const CAPACITY: usize = u32::BITS as usize;

    pub const fn new() -> Self {
        Self(0)
    }

    pub fn single(port: PortId) -> Self {
        let mut set = Self::new();
        set.insert(port);
        set
    }

    /// Adds `port`; returns whether it was newly added (`false` when present or out of range).
    pub fn insert(&mut self, port: PortId) -> bool {
        if port >= Self::CAPACITY || self.contains(port) {
            return false;
        }
        self.0 |= 1 << port;
        true
    }

    /// Removes `port`; returns whether it was present.
    pub fn remove(&mut self, port: PortId) -> bool {
        if !self.contains(port) {
            return false;
        }
        self.0 &= !(1 << port);
        true
    }

    pub fn contains(&self, port: PortId) -> bool {
        port < Self::CAPACITY && self.0 & (1 << port) != 0
    }

    pub fn len(&self) -> usize {
        self.0.count_ones() as usize
    }

    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = PortId> + '_ {
        (0..Self::CAPACITY).filter(|&p| self.contains(p))
    }

    /// Ports in `self` or `other`.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Ports in `self` that are not in `other`.
    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    /// Ports in both sets.
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

/// Clock settings: off by default, sent to `targets` when enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncConfig {
    pub enabled: bool,
    pub targets: PortSet,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            targets: PortSet::single(SYNC_PORT),
        }
    }
}

/// What the clock is doing, for the UI (published next to the other states, see
/// `Scheduler::sync_states`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncState {
    /// The requested setting: `enabled` and the ports the clock goes to.
    pub config: SyncConfig,
    /// Ports that have been sent Start and now get Clock: empty while stopped, and after
    /// enabling in the middle of a bar until the bar ends.
    pub running: PortSet,
}

impl SyncState {
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Rate;

    const BAR_LENS: [u64; 3] = [2_000_000_000, 1_999_999_999, 2_400_000_001];

    #[test]
    fn constants_match_the_grid() {
        assert_eq!(PPQN, 24);
        assert_eq!(TICKS_PER_PULSE, 20);
        assert_eq!(PULSES_PER_BAR, 96);
        assert_eq!((MIDI_CLOCK, MIDI_START, MIDI_STOP), (0xF8, 0xFA, 0xFC));
    }

    #[test]
    fn pulse_time_is_tick_time_of_20k() {
        for bar_len in BAR_LENS {
            for k in 0..PULSES_PER_BAR {
                assert_eq!(
                    pulse_time(123, bar_len, k),
                    tick_time(123, bar_len, 20 * k),
                    "k {k}"
                );
            }
        }
    }

    #[test]
    fn gaps_differ_by_at_most_one_ns_inside_and_across_bars() {
        for bar_len in BAR_LENS {
            let mut times = Vec::new();
            for bar in 0..3u64 {
                for k in 0..PULSES_PER_BAR {
                    times.push(pulse_time(bar * bar_len, bar_len, k));
                }
            }
            let gaps: Vec<u64> = times.windows(2).map(|w| w[1] - w[0]).collect();
            let (min, max) = (gaps.iter().min().unwrap(), gaps.iter().max().unwrap());
            assert!(max - min <= 1, "bar_len {bar_len}: {min}..{max}");
            assert_eq!(gaps.len(), 3 * 96 - 1);
        }
    }

    #[test]
    fn gaps_sum_to_the_bar_length() {
        for bar_len in BAR_LENS {
            let sum: u64 = (0..PULSES_PER_BAR)
                .map(|k| {
                    let next = if k + 1 == PULSES_PER_BAR {
                        pulse_time(bar_len, bar_len, 0)
                    } else {
                        pulse_time(0, bar_len, k + 1)
                    };
                    next - pulse_time(0, bar_len, k)
                })
                .sum();
            assert_eq!(sum, bar_len);
        }
    }

    #[test]
    fn no_drift_after_10000_bars() {
        for bar_len in BAR_LENS {
            let mut anchor = 0u64;
            for n in 1..=10_000u64 {
                anchor += bar_len;
                for k in [0u32, 1, 47, 95] {
                    let expected = n * bar_len + bar_len * u64::from(k) / 96;
                    assert_eq!(pulse_time(anchor, bar_len, k), expected, "n {n} k {k}");
                }
            }
        }
    }

    #[test]
    fn quarter_pulses_are_exact_quarter_note_times() {
        for bar_len in BAR_LENS {
            for beat in 0..4u32 {
                assert_eq!(
                    pulse_time(77, bar_len, 24 * beat),
                    tick_time(77, bar_len, beat * TICKS_PER_BEAT)
                );
            }
        }
    }

    #[test]
    fn every_rate_step_starts_on_a_pulse() {
        for rate in Rate::ALL {
            assert_eq!(rate.ticks() % TICKS_PER_PULSE, 0, "{rate:?}");
            for i in 0..rate.steps_per_bar() {
                let pulse = i * rate.ticks() / TICKS_PER_PULSE;
                for bar_len in BAR_LENS {
                    assert_eq!(
                        pulse_time(0, bar_len, pulse),
                        tick_time(0, bar_len, i * rate.ticks()),
                        "{rate:?} step {i}"
                    );
                }
            }
        }
    }

    #[test]
    fn port_set_insert_remove_iterate() {
        let mut set = PortSet::new();
        assert!(set.is_empty());
        assert!(set.insert(3));
        assert!(set.insert(0));
        assert!(!set.insert(3));
        assert!(!set.insert(PortSet::CAPACITY));
        assert_eq!(set.len(), 2);
        assert_eq!(set.iter().collect::<Vec<_>>(), vec![0, 3]);
        assert!(set.contains(3) && !set.contains(1));
        assert!(set.remove(3));
        assert!(!set.remove(3));
        assert_eq!(set.iter().collect::<Vec<_>>(), vec![0]);
        assert!(set.remove(0));
        assert!(set.is_empty());
        assert_eq!(PortSet::single(2).iter().collect::<Vec<_>>(), vec![2]);
    }

    #[test]
    fn port_set_algebra() {
        let (mut a, mut b) = (PortSet::new(), PortSet::new());
        a.insert(0);
        a.insert(3);
        b.insert(3);
        b.insert(5);
        assert_eq!(a.union(b).iter().collect::<Vec<_>>(), vec![0, 3, 5]);
        assert_eq!(a.difference(b).iter().collect::<Vec<_>>(), vec![0]);
        assert_eq!(a.intersection(b).iter().collect::<Vec<_>>(), vec![3]);
        assert!(a.difference(a).is_empty());
    }

    #[test]
    fn default_state_is_disabled_and_not_running() {
        let state = SyncState::default();
        assert!(!state.enabled() && state.running.is_empty());
    }

    #[test]
    fn default_config_is_disabled_on_the_sync_port() {
        let cfg = SyncConfig::default();
        assert!(!cfg.enabled);
        assert_eq!(cfg.targets.iter().collect::<Vec<_>>(), vec![SYNC_PORT]);
    }
}
