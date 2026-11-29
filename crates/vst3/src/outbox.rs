//! The core's MIDI events as nice-plug note events. The queue that keeps events the host has no
//! room for is [`impro_plugin::outbox`].

use impro_plugin::MidiEvent;
use nice_plug::midi::{Channel, Key, NoteEvent, VoiceID};

pub use impro_plugin::outbox::{Outbox, Sent, CAPACITY};

/// The core's three-byte message as a nice-plug event; `None` for anything else.
pub fn to_note_event(e: MidiEvent) -> Option<NoteEvent<()>> {
    let [status, data1, data2] = e.bytes;
    let channel = status & 0x0F;
    let timing = e.offset;
    match status & 0xF0 {
        0x90 if data2 > 0 => Some(NoteEvent::NoteOn {
            timing,
            voice_id: VoiceID::Wildcard,
            channel: Channel::Number(channel),
            key: Key::Number(data1 & 0x7F),
            velocity: f32::from(data2.min(127)) / 127.0,
        }),
        0x80 | 0x90 => Some(NoteEvent::NoteOff {
            timing,
            voice_id: VoiceID::Wildcard,
            channel: Channel::Number(channel),
            key: Key::Number(data1 & 0x7F),
            velocity: 0.0,
        }),
        0xB0 => Some(NoteEvent::MidiCC {
            timing,
            channel,
            cc: data1 & 0x7F,
            value: f32::from(data2.min(127)) / 127.0,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_core_messages() {
        let on = to_note_event(MidiEvent {
            offset: 7,
            bytes: [0x92, 64, 127],
        });
        assert!(matches!(
            on,
            Some(NoteEvent::NoteOn { timing: 7, channel: Channel::Number(2), key: Key::Number(64), velocity, .. }) if velocity == 1.0
        ));
        let off = to_note_event(MidiEvent {
            offset: 1,
            bytes: [0x90, 64, 0],
        });
        assert!(matches!(off, Some(NoteEvent::NoteOff { .. })));
        let cc = to_note_event(MidiEvent {
            offset: 0,
            bytes: [0xB1, 123, 0],
        });
        assert!(matches!(
            cc,
            Some(NoteEvent::MidiCC {
                channel: 1,
                cc: 123,
                ..
            })
        ));
    }
}
