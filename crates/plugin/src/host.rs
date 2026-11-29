//! What a host hands the plugin core each audio block, and what comes back.

/// The host's transport at the first sample of a block. Every field the host does not provide
/// is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Transport {
    pub playing: bool,
    pub tempo_bpm: Option<f64>,
    /// Position of the first sample of the block in quarter notes from the song start.
    pub pos_beats: Option<f64>,
    /// `(numerator, denominator)`.
    pub time_sig: Option<(u8, u8)>,
    /// Position, in quarter notes, of the start of the bar that contains `pos_beats`.
    pub bar_start_beats: Option<f64>,
}

/// One audio block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub frames: u32,
    pub sample_rate: f64,
    /// `None` when the host gives no transport information at all.
    pub transport: Option<Transport>,
}

/// A three-byte MIDI message at a sample offset inside the block (`0..frames`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiEvent {
    pub offset: u32,
    pub bytes: [u8; 3],
}

impl MidiEvent {
    pub fn is_note_on(&self) -> bool {
        self.bytes[0] & 0xF0 == 0x90 && self.bytes[2] > 0
    }

    /// NOTE OFF, or NOTE ON with velocity 0.
    pub fn is_note_off(&self) -> bool {
        self.bytes[0] & 0xF0 == 0x80 || (self.bytes[0] & 0xF0 == 0x90 && self.bytes[2] == 0)
    }

    /// CC 123 (All Notes Off).
    pub fn is_all_notes_off(&self) -> bool {
        self.bytes[0] & 0xF0 == 0xB0 && self.bytes[1] == 123
    }

    /// MIDI channel 0-15.
    pub fn channel(&self) -> u8 {
        self.bytes[0] & 0x0F
    }
}
