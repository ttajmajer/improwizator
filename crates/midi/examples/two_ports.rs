//! Spike: two virtual ALSA-seq ports from one process.
//!
//! Usage: `two_ports [same|split] [lead_in_s] [note_s]`
//! - `same`: two clients named "improwizator", ports "pad" and "bass".
//! - `split`: clients "improwizator-pad" and "improwizator-bass", ports "pad" and "bass".
//!
//! After `lead_in_s` (time to inspect with `aconnect -l`, `pw-link -o`) plays one note per port,
//! pad first, then bass, each `note_s` long. Not connected to anything.
use std::sync::mpsc;
use std::time::Duration;

use midir::os::unix::VirtualOutput;
use midir::{MidiOutput, MidiOutputConnection};

const VELOCITY: u8 = 100;

fn open(client: &str, port: &str) -> Result<MidiOutputConnection, String> {
    MidiOutput::new(client)
        .map_err(|e| e.to_string())?
        .create_virtual(port)
        .map_err(|e| e.to_string())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let variant = args.next().unwrap_or_else(|| "same".into());
    let lead_in: f64 = args.next().map(|a| a.parse()).transpose()?.unwrap_or(0.0);
    let note_secs: f64 = args.next().map(|a| a.parse()).transpose()?.unwrap_or(1.0);
    let (pad_client, bass_client) = match variant.as_str() {
        "same" => ("improwizator", "improwizator"),
        "split" => ("improwizator-pad", "improwizator-bass"),
        other => return Err(format!("unknown variant {other:?}, use same|split").into()),
    };

    let (tx, rx) = mpsc::channel::<()>();
    ctrlc::set_handler(move || {
        let _ = tx.send(());
    })?;
    let wait = |secs: f64| rx.recv_timeout(Duration::from_secs_f64(secs)).is_ok();

    let mut pad = open(pad_client, "pad")?;
    let mut bass = open(bass_client, "bass")?;
    println!("variant {variant}: {pad_client}:pad, {bass_client}:bass");

    let mut ports = [(&mut pad, 0u8, 60u8, "pad"), (&mut bass, 1u8, 36u8, "bass")];
    let mut interrupted = lead_in > 0.0 && wait(lead_in);
    for (conn, channel, note, name) in ports.iter_mut() {
        if interrupted {
            break;
        }
        conn.send(&[0x90 | *channel, *note, VELOCITY])?;
        println!("{name}: note on {note} ch{}", *channel + 1);
        interrupted = wait(note_secs);
        let _ = conn.send(&[0x80 | *channel, *note, 0]);
        println!("{name}: note off");
    }
    for (conn, channel, _, _) in ports.iter_mut() {
        let _ = conn.send(&[0xB0 | *channel, 123, 0]);
    }
    Ok(())
}
