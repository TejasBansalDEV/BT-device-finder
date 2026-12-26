//! Simulated devices, for trying the app without a Bluetooth adapter (`--demo`).

use crate::model::{Event, Kind, Radio, Sighting, guess_from_manufacturer};
use std::sync::mpsc::Sender;
use std::time::Duration;

/// Address, name, maker id, maker data, paired, average strength, swing.
type Fake = (u64, Option<&'static str>, u16, &'static [u8], bool, f32, f32);

pub fn spawn(tx: Sender<Event>) {
    std::thread::spawn(move || run(&tx));
}

fn run(tx: &Sender<Event>) -> Option<()> {
    let send = |s: Sighting| tx.send(Event::Sighting(s)).ok();
    tx.send(Event::Radio(Radio::On)).ok()?;
    send(Sighting {
        addr: 0xA1,
        name: Some("Kitchen Speaker".into()),
        kind: Some(Kind::Audio),
        paired: Some(true),
        connected: Some(true),
        ..Default::default()
    })?;
    send(Sighting {
        addr: 0xA3,
        name: Some("Old Headset".into()),
        kind: Some(Kind::Audio),
        paired: Some(true),
        ..Default::default()
    })?;

    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 1000) as f32 / 1000.0 * 8.0 - 4.0
    };
    let mut t = 0.0_f32;
    loop {
        let nearby: [Fake; 6] = [
            (0xA2, Some("My Phone"), 0, &[], true, -66.0, 24.0),
            (0xB1C4, Some("Galaxy Buds2"), 0x75, &[], false, -71.0, 5.0),
            (0x4F2A, None, 0x4C, &[0x10], false, -78.0, 6.0),
            (0x09D3, None, 0x06, &[1, 0x2F], false, -83.0, 4.0),
            (0x77E0, None, 0xFFFF, &[], false, -88.0, 3.0),
            (0x1B5C, None, 0xFFFF, &[], false, -91.0, 3.0),
        ];
        for (addr, name, company, data, paired, mean, swing) in nearby {
            let (guess, kind) = guess_from_manufacturer(company, data);
            send(Sighting {
                addr,
                name: name.map(Into::into),
                guess,
                kind,
                paired: Some(paired),
                rssi: Some((mean - swing * (t * 0.35).cos() + noise()) as i16),
                heard: true,
                ble: true,
                ..Default::default()
            })?;
        }
        t += 0.15;
        std::thread::sleep(Duration::from_millis(150));
    }
}
