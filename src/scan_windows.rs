//! Listens for Bluetooth devices through the Windows Bluetooth APIs.
//!
//! * LE advertisements: fast, live signal strength (phones, laptops, tags, earbuds).
//! * Classic inquiry: devices in pairing mode, one reading per scan round.
//! * Paired devices: names, type and whether they are connected.

use crate::model::{Event, Kind, Radio, Sighting, addr_from_id, guess_from_manufacturer};
use std::sync::mpsc::Sender;
use std::time::Duration;
use windows::Devices::Bluetooth::Advertisement::{
    BluetoothLEAdvertisementReceivedEventArgs, BluetoothLEAdvertisementWatcher,
    BluetoothLEAdvertisementWatcherStatus as LeStatus, BluetoothLEScanningMode,
};
use windows::Devices::Bluetooth::{BluetoothAdapter, BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{
    DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher,
    DeviceWatcherStatus,
};
use windows::Devices::Radios::RadioState;
use windows::Foundation::{IPropertyValue, TypedEventHandler};
use windows::Storage::Streams::DataReader;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HSTRING, IInspectable, Interface, Result};
use windows_collections::{IIterable, IMapView};

const IS_CONNECTED: &str = "System.Devices.Aep.IsConnected";
const IS_PAIRED: &str = "System.Devices.Aep.IsPaired";
const IS_PRESENT: &str = "System.Devices.Aep.IsPresent";
const SIGNAL_STRENGTH: &str = "System.Devices.Aep.SignalStrength";
const MAJOR_CLASS: &str = "System.Devices.Aep.Bluetooth.Cod.Major";

pub fn spawn(tx: Sender<Event>) {
    std::thread::spawn(move || {
        // SAFETY: first COM/WinRT call on this thread.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        run(&tx);
    });
}

fn run(tx: &Sender<Event>) {
    let mut scan: Option<Scan> = None;
    loop {
        let mut radio = radio_state();
        if radio != Radio::On {
            scan = None;
        } else if scan.is_none() {
            scan = Scan::start(tx).ok();
            if scan.is_none() {
                radio = Radio::Off;
            }
        }
        if tx.send(Event::Radio(radio)).is_err() {
            return; // window closed
        }
        for _ in 0..6 {
            std::thread::sleep(Duration::from_millis(500));
            if let Some(scan) = &scan {
                scan.keep_going();
            }
        }
    }
}

fn radio_state() -> Radio {
    let Ok(adapter) = BluetoothAdapter::GetDefaultAsync().and_then(|op| op.join()) else {
        return Radio::Off;
    };
    let state = adapter
        .GetRadioAsync()
        .and_then(|op| op.join())
        .and_then(|radio| radio.State());
    match state {
        Ok(RadioState::Off | RadioState::Disabled) => Radio::Off,
        // An adapter whose radio can't be queried may still work, so try it.
        _ => Radio::On,
    }
}

struct Scan {
    le: BluetoothLEAdvertisementWatcher,
    inquiry: DeviceWatcher,
    paired: Vec<DeviceWatcher>,
}

impl Scan {
    fn start(tx: &Sender<Event>) -> Result<Scan> {
        let scan = Scan {
            le: le_watcher(tx)?,
            inquiry: aep_watcher(&BluetoothDevice::GetDeviceSelectorFromPairingState(false)?, true, tx)?,
            paired: vec![
                aep_watcher(&BluetoothDevice::GetDeviceSelectorFromPairingState(true)?, false, tx)?,
                aep_watcher(&BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?, false, tx)?,
            ],
        };
        // `scan` owns everything from here, so an error below still stops what was started.
        scan.le.Start()?;
        scan.inquiry.Start()?;
        for w in &scan.paired {
            w.Start()?;
        }
        Ok(scan)
    }

    /// Windows ends an inquiry after one round, and can drop any watcher, so
    /// restart whatever has stopped.
    fn keep_going(&self) {
        if matches!(self.le.Status(), Ok(LeStatus::Stopped | LeStatus::Aborted)) {
            let _ = self.le.Start();
        }
        if self.inquiry.Status() == Ok(DeviceWatcherStatus::EnumerationCompleted) {
            let _ = self.inquiry.Stop();
        }
        for w in self.paired.iter().chain([&self.inquiry]) {
            if matches!(w.Status(), Ok(DeviceWatcherStatus::Stopped | DeviceWatcherStatus::Aborted)) {
                let _ = w.Start();
            }
        }
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        let _ = self.le.Stop();
        for w in self.paired.iter().chain([&self.inquiry]) {
            let _ = w.Stop();
        }
    }
}

fn le_watcher(tx: &Sender<Event>) -> Result<BluetoothLEAdvertisementWatcher> {
    let w = BluetoothLEAdvertisementWatcher::new()?;
    // Active scanning also asks devices for their name.
    w.SetScanningMode(BluetoothLEScanningMode::Active)?;
    // Only on newer Windows and adapters; plain scanning works without it.
    let _ = w.SetAllowExtendedAdvertisements(true);
    let tx = tx.clone();
    w.Received(&TypedEventHandler::<
        BluetoothLEAdvertisementWatcher,
        BluetoothLEAdvertisementReceivedEventArgs,
    >::new(move |_, args| {
        if let Some(args) = args.as_ref() {
            let _ = tx.send(Event::Sighting(read_advertisement(args)?));
        }
        Ok(())
    }))?;
    Ok(w)
}

fn read_advertisement(args: &BluetoothLEAdvertisementReceivedEventArgs) -> Result<Sighting> {
    let mut s = Sighting {
        addr: args.BluetoothAddress()?,
        rssi: Some(args.RawSignalStrengthInDBm()?),
        heard: true,
        ble: true,
        ..Default::default()
    };
    if let Ok(ad) = args.Advertisement() {
        s.name = ad.LocalName().ok().map(|n| n.to_string_lossy());
        if let Ok(makers) = ad.ManufacturerData() {
            for maker in makers {
                let data = maker.Data().and_then(|buffer| {
                    let mut bytes = vec![0u8; buffer.Length()? as usize];
                    DataReader::FromBuffer(&buffer)?.ReadBytes(&mut bytes)?;
                    Ok(bytes)
                });
                let (guess, kind) =
                    guess_from_manufacturer(maker.CompanyId()?, &data.unwrap_or_default());
                s.guess = s.guess.or(guess);
                s.kind = s.kind.or(kind);
            }
        }
    }
    Ok(s)
}

/// `live` watchers search the air; the others list what Windows remembers, so
/// their strength and presence values may be old and are not used.
fn aep_watcher(selector: &HSTRING, live: bool, tx: &Sender<Event>) -> Result<DeviceWatcher> {
    let properties: Vec<HSTRING> = [IS_CONNECTED, IS_PAIRED, IS_PRESENT, SIGNAL_STRENGTH, MAJOR_CLASS]
        .into_iter()
        .map(HSTRING::from)
        .collect();
    let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        selector,
        &IIterable::<HSTRING>::from(properties),
        DeviceInformationKind::AssociationEndpoint,
    )?;

    let added = tx.clone();
    w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, info| {
        if let Some(info) = info.as_ref() {
            let name = info.Name().ok().map(|n| n.to_string_lossy());
            send(&added, &info.Id()?, name, &info.Properties()?, live);
        }
        Ok(())
    }))?;

    let updated = tx.clone();
    w.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, info| {
        if let Some(info) = info.as_ref() {
            send(&updated, &info.Id()?, None, &info.Properties()?, live);
        }
        Ok(())
    }))?;

    let removed = tx.clone();
    w.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, info| {
        // Leaving the paired list means it was unpaired.
        if let (false, Some(info)) = (live, info.as_ref())
            && let Some(addr) = addr_from_id(&info.Id()?.to_string_lossy())
        {
            let _ = removed.send(Event::Sighting(Sighting {
                addr,
                paired: Some(false),
                connected: Some(false),
                ..Default::default()
            }));
        }
        Ok(())
    }))?;
    Ok(w)
}

fn send(
    tx: &Sender<Event>,
    id: &HSTRING,
    name: Option<String>,
    properties: &IMapView<HSTRING, IInspectable>,
    live: bool,
) {
    let Some(addr) = addr_from_id(&id.to_string_lossy()) else {
        return;
    };
    let value = |key: &str| -> Option<IPropertyValue> {
        properties.Lookup(&HSTRING::from(key)).ok()?.cast().ok()
    };
    let flag = |key: &str| value(key)?.GetBoolean().ok();

    let rssi = value(SIGNAL_STRENGTH).and_then(|v| v.GetInt32().ok()).and_then(|v| i16::try_from(v).ok());
    let heard = live && flag(IS_PRESENT).unwrap_or(rssi.is_some());
    let _ = tx.send(Event::Sighting(Sighting {
        addr,
        name,
        guess: None,
        kind: value(MAJOR_CLASS)
            .and_then(|v| v.GetUInt16().map(u32::from).or_else(|_| v.GetUInt32()).ok())
            .and_then(Kind::from_major_class),
        paired: flag(IS_PAIRED),
        connected: flag(IS_CONNECTED),
        rssi: rssi.filter(|_| heard),
        heard,
        ble: false,
    }));
}
