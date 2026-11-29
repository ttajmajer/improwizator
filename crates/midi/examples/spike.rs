use std::sync::mpsc;
use std::time::Duration;

use midir::os::unix::VirtualOutput;
use midir::MidiOutput;

const NOTES: [u8; 3] = [60, 64, 67];
const VELOCITY: u8 = 100;
const PORT_NAME: &str = "improwizator-spike";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let secs: f64 = std::env::args()
        .nth(1)
        .map(|a| a.parse())
        .transpose()?
        .unwrap_or(1.0);

    let (tx, rx) = mpsc::channel::<()>();
    ctrlc::set_handler(move || {
        let _ = tx.send(());
    })?;

    let mut conn = MidiOutput::new("improwizator")?
        .create_virtual(PORT_NAME)
        .map_err(|e| e.to_string())?;
    println!("port: {PORT_NAME}");

    let lead_in: f64 = std::env::args()
        .nth(2)
        .map(|a| a.parse())
        .transpose()?
        .unwrap_or(0.0);
    if lead_in > 0.0 && rx.recv_timeout(Duration::from_secs_f64(lead_in)).is_ok() {
        return Ok(());
    }

    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        for n in NOTES {
            conn.send(&[0x90, n, VELOCITY])?;
        }
        println!("chord on, holding {secs} s");
        if rx.recv_timeout(Duration::from_secs_f64(secs)).is_ok() {
            println!("signal received");
        }
        Ok(())
    })();

    for n in NOTES {
        let _ = conn.send(&[0x80, n, 0]);
    }
    let _ = conn.send(&[0xB0, 123, 0]);
    println!("chord off");
    result
}
