//! Hand-written subset of LV2 Atom: `LV2_Atom`, `LV2_Atom_Sequence`, `LV2_Atom_Event`,
//! `LV2_Atom_Object` (only what is needed to write MIDI and read `time:Position`).

use std::ffi::CStr;
use std::ptr;

/// `LV2_Atom`: header of every atom; the body follows directly.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Atom {
    pub size: u32,
    pub type_: u32,
}

pub const ATOM_HEADER: usize = 8;
/// `LV2_Atom_Sequence_Body` (unit + pad) at the start of a sequence body.
pub const SEQ_BODY_HEADER: usize = 8;
/// `LV2_Atom_Event` header: 8 bytes of time (frames) + 8 bytes `LV2_Atom`.
pub const EVENT_HEADER: usize = 16;

pub fn pad8(n: usize) -> usize {
    (n + 7) & !7
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Urids {
    pub sequence: u32,
    pub chunk: u32,
    pub object: u32,
    pub blank: u32,
    pub float: u32,
    pub long: u32,
    pub int: u32,
    pub string: u32,
    pub midi_event: u32,
    pub position: u32,
    pub speed: u32,
    pub bpm: u32,
    pub bar: u32,
    pub bar_beat: u32,
    pub beats_per_bar: u32,
    pub beat_unit: u32,
    pub frame: u32,
}

impl Urids {
    pub fn new(mut map: impl FnMut(&CStr) -> u32) -> Self {
        Urids {
            sequence: map(c"http://lv2plug.in/ns/ext/atom#Sequence"),
            chunk: map(c"http://lv2plug.in/ns/ext/atom#Chunk"),
            object: map(c"http://lv2plug.in/ns/ext/atom#Object"),
            blank: map(c"http://lv2plug.in/ns/ext/atom#Blank"),
            float: map(c"http://lv2plug.in/ns/ext/atom#Float"),
            long: map(c"http://lv2plug.in/ns/ext/atom#Long"),
            int: map(c"http://lv2plug.in/ns/ext/atom#Int"),
            string: map(c"http://lv2plug.in/ns/ext/atom#String"),
            midi_event: map(c"http://lv2plug.in/ns/ext/midi#MidiEvent"),
            position: map(c"http://lv2plug.in/ns/ext/time#Position"),
            speed: map(c"http://lv2plug.in/ns/ext/time#speed"),
            bpm: map(c"http://lv2plug.in/ns/ext/time#beatsPerMinute"),
            bar: map(c"http://lv2plug.in/ns/ext/time#bar"),
            bar_beat: map(c"http://lv2plug.in/ns/ext/time#barBeat"),
            beats_per_bar: map(c"http://lv2plug.in/ns/ext/time#beatsPerBar"),
            beat_unit: map(c"http://lv2plug.in/ns/ext/time#beatUnit"),
            frame: map(c"http://lv2plug.in/ns/ext/time#frame"),
        }
    }
}

/// Writes an `atom:Sequence` (frame time unit) of MIDI events into a host-provided buffer.
/// `capacity` is the `size` the host put in the buffer's `LV2_Atom` header before `run`.
pub struct SeqWriter {
    base: *mut u8,
    capacity: usize,
    used: usize,
    sequence: u32,
    midi_event: u32,
}

impl SeqWriter {
    /// # Safety
    /// `buf` must point to a writable atom buffer of `ATOM_HEADER + capacity` bytes.
    pub unsafe fn begin(buf: *mut Atom, capacity: u32, urids: &Urids) -> Self {
        SeqWriter {
            base: buf as *mut u8,
            capacity: capacity as usize,
            used: SEQ_BODY_HEADER,
            sequence: urids.sequence,
            midi_event: urids.midi_event,
        }
    }

    /// Appends one event; returns false (event dropped) when the buffer is full.
    pub fn push(&mut self, frames: u32, bytes: &[u8]) -> bool {
        let total = EVENT_HEADER + pad8(bytes.len());
        if self.capacity < SEQ_BODY_HEADER || self.used + total > self.capacity {
            return false;
        }
        // SAFETY: `used + total <= capacity`, and `begin` promised `capacity` writable bytes after the header.
        unsafe {
            let ev = self.base.add(ATOM_HEADER + self.used);
            ptr::write_unaligned(ev as *mut i64, i64::from(frames));
            ptr::write_unaligned(
                ev.add(8) as *mut Atom,
                Atom {
                    size: bytes.len() as u32,
                    type_: self.midi_event,
                },
            );
            let data = ev.add(EVENT_HEADER);
            ptr::write_bytes(data, 0, pad8(bytes.len()));
            ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
        }
        self.used += total;
        true
    }

    /// Writes the sequence header; must be called once per `run`, even with no events.
    pub fn finish(self) {
        if self.capacity < SEQ_BODY_HEADER {
            return;
        }
        // SAFETY: capacity >= 8 so both headers fit.
        unsafe {
            ptr::write_unaligned(
                self.base as *mut Atom,
                Atom {
                    size: self.used as u32,
                    type_: self.sequence,
                },
            );
            ptr::write_unaligned(self.base.add(ATOM_HEADER) as *mut u64, 0);
        }
    }
}

/// Transport fields from a `time:Position` object; absent fields are `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Position {
    pub bpm: Option<f32>,
    pub speed: Option<f32>,
    /// Whole bars since the start of the timeline.
    pub bar: Option<i64>,
    /// Beats since the start of the current bar.
    pub bar_beat: Option<f32>,
    pub beats_per_bar: Option<f32>,
    /// Denominator of the time signature (4 for a quarter-note beat).
    pub beat_unit: Option<i32>,
    pub frame: Option<i64>,
}

unsafe fn rd<T: Copy>(p: *const u8) -> T {
    ptr::read_unaligned(p as *const T)
}

/// Scans an input `atom:Sequence` for `time:Position` objects; later events override earlier ones.
///
/// # Safety
/// `seq` must point to a valid atom whose `size` bytes of body are readable.
pub unsafe fn read_position(seq: *const Atom, urids: &Urids) -> Position {
    let mut pos = Position::default();
    let head: Atom = rd(seq as *const u8);
    if head.type_ != urids.sequence || (head.size as usize) < SEQ_BODY_HEADER {
        return pos;
    }
    let body = (seq as *const u8).add(ATOM_HEADER);
    let size = head.size as usize;
    let mut off = SEQ_BODY_HEADER;
    while off + EVENT_HEADER <= size {
        let ev = body.add(off);
        let a: Atom = rd(ev.add(8));
        let len = a.size as usize;
        if off + EVENT_HEADER + len > size {
            break;
        }
        if (a.type_ == urids.object || a.type_ == urids.blank) && len >= 8 {
            let data = ev.add(EVENT_HEADER);
            let otype: u32 = rd(data.add(4));
            if otype == urids.position {
                read_properties(data.add(8), len - 8, urids, &mut pos);
            }
        }
        off += EVENT_HEADER + pad8(len);
    }
    pos
}

/// Calls `f` with the bytes of every `midi:MidiEvent` of an input `atom:Sequence`, in order.
/// Does not allocate.
///
/// # Safety
/// `seq` must point to a valid atom whose `size` bytes of body are readable.
pub unsafe fn for_each_midi(seq: *const Atom, urids: &Urids, mut f: impl FnMut(&[u8])) {
    let head: Atom = rd(seq as *const u8);
    if head.type_ != urids.sequence || (head.size as usize) < SEQ_BODY_HEADER {
        return;
    }
    let body = (seq as *const u8).add(ATOM_HEADER);
    let size = head.size as usize;
    let mut off = SEQ_BODY_HEADER;
    while off + EVENT_HEADER <= size {
        let ev = body.add(off);
        let a: Atom = rd(ev.add(8));
        let len = a.size as usize;
        if off + EVENT_HEADER + len > size {
            break;
        }
        if a.type_ == urids.midi_event {
            f(std::slice::from_raw_parts(ev.add(EVENT_HEADER), len));
        }
        off += EVENT_HEADER + pad8(len);
    }
}

unsafe fn read_properties(mut p: *const u8, mut left: usize, urids: &Urids, pos: &mut Position) {
    while left >= 16 {
        let key: u32 = rd(p);
        let value: Atom = rd(p.add(8));
        let vlen = value.size as usize;
        let total = 16 + pad8(vlen);
        if 16 + vlen > left {
            return;
        }
        let v = p.add(16);
        if value.type_ == urids.float && vlen == 4 {
            let f: f32 = rd(v);
            match key {
                k if k == urids.bpm => pos.bpm = Some(f),
                k if k == urids.speed => pos.speed = Some(f),
                k if k == urids.bar_beat => pos.bar_beat = Some(f),
                k if k == urids.beats_per_bar => pos.beats_per_bar = Some(f),
                _ => {}
            }
        } else if value.type_ == urids.long && vlen == 8 {
            let l: i64 = rd(v);
            match key {
                k if k == urids.frame => pos.frame = Some(l),
                k if k == urids.bar => pos.bar = Some(l),
                _ => {}
            }
        } else if value.type_ == urids.int && vlen == 4 && key == urids.beat_unit {
            pos.beat_unit = Some(rd(v));
        }
        p = p.add(total.min(left));
        left = left.saturating_sub(total);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urids() -> Urids {
        let mut n = 0;
        Urids::new(|_| {
            n += 1;
            n
        })
    }

    #[test]
    fn writer_pads_events_and_respects_capacity() {
        let u = urids();
        let mut buf = vec![0xAAu64; 16];
        let cap = 8 + 2 * 24;
        let mut w = unsafe { SeqWriter::begin(buf.as_mut_ptr() as *mut Atom, cap as u32, &u) };
        assert!(w.push(5, &[0x90, 60, 100]));
        assert!(w.push(7, &[0x80, 60, 0]));
        assert!(!w.push(9, &[0x80, 60, 0]));
        w.finish();
        let head = unsafe { *(buf.as_ptr() as *const Atom) };
        assert_eq!(head.size as usize, cap);
        assert_eq!(head.type_, u.sequence);
        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, 8 + cap) };
        assert_eq!(&bytes[16..24], &5i64.to_ne_bytes());
        assert_eq!(&bytes[32..38], &[0x90, 60, 100, 0, 0, 0]);
    }

    #[test]
    fn time_position_properties_are_read() {
        let u = urids();
        let mut props: Vec<u8> = Vec::new();
        let mut add = |key: u32, ty: u32, data: &[u8]| {
            for v in [key, 0, data.len() as u32, ty] {
                props.extend_from_slice(&v.to_ne_bytes());
            }
            props.extend_from_slice(data);
            props.resize(props.len().div_ceil(8) * 8, 0);
        };
        add(u.bpm, u.float, &90.0f32.to_ne_bytes());
        add(u.speed, u.float, &1.0f32.to_ne_bytes());
        add(u.bar, u.long, &7i64.to_ne_bytes());
        add(u.bar_beat, u.float, &2.5f32.to_ne_bytes());
        add(u.beats_per_bar, u.float, &3.0f32.to_ne_bytes());
        add(u.beat_unit, u.int, &8i32.to_ne_bytes());
        add(u.frame, u.long, &99i64.to_ne_bytes());
        let obj_size = 8 + props.len();
        let mut bytes: Vec<u8> = Vec::new();
        let words = [(8 + 16 + obj_size) as u32, u.sequence, 0, 0, 0, 0];
        for v in words
            .iter()
            .chain(&[obj_size as u32, u.object, 0, u.position])
        {
            bytes.extend_from_slice(&v.to_ne_bytes());
        }
        bytes.extend_from_slice(&props);
        let mut buf = vec![0u64; bytes.len().div_ceil(8)];
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), buf.as_mut_ptr() as *mut u8, bytes.len())
        };
        let pos = unsafe { read_position(buf.as_ptr() as *const Atom, &u) };
        assert_eq!(
            pos,
            Position {
                bpm: Some(90.0),
                speed: Some(1.0),
                bar: Some(7),
                bar_beat: Some(2.5),
                beats_per_bar: Some(3.0),
                beat_unit: Some(8),
                frame: Some(99),
            }
        );
    }

    #[test]
    fn empty_sequence_is_written() {
        let u = urids();
        let mut buf = vec![0u64; 4];
        unsafe { SeqWriter::begin(buf.as_mut_ptr() as *mut Atom, 24, &u) }.finish();
        let head = unsafe { *(buf.as_ptr() as *const Atom) };
        assert_eq!((head.size, head.type_), (8, u.sequence));
    }
}
