//! Device list and signal maths. No OS calls, so everything here is unit-tested.
//! Times are seconds since the app started.

use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Radio {
    Checking,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Phone,
    Computer,
    Audio,
    Wearable,
    Accessory,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Phone => "Phone",
            Kind::Computer => "Computer",
            Kind::Audio => "Audio",
            Kind::Wearable => "Wearable",
            Kind::Accessory => "Accessory",
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    /// Major class from the Classic Bluetooth "class of device" field.
    pub fn from_major_class(major: u32) -> Option<Kind> {
        match major {
            1 => Some(Kind::Computer),
            2 => Some(Kind::Phone),
            4 => Some(Kind::Audio),
            5 | 6 => Some(Kind::Accessory),
            7 => Some(Kind::Wearable),
            _ => None,
        }
    }
}

/// One report from the scanner. `None` means "this report didn't say".
#[derive(Clone, Debug, Default)]
pub struct Sighting {
    pub addr: u64,
    pub name: Option<String>,
    /// What an unnamed device probably is, from its broadcast data.
    pub guess: Option<&'static str>,
    pub kind: Option<Kind>,
    pub paired: Option<bool>,
    pub connected: Option<bool>,
    pub rssi: Option<i16>,
    /// The device was heard over the air just now (not merely remembered by Windows).
    pub heard: bool,
    /// Heard through Bluetooth LE, which updates many times a second.
    pub ble: bool,
}

pub enum Event {
    Radio(Radio),
    Sighting(Sighting),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trend {
    Warmer,
    Colder,
    Steady,
}

/// Turns jumpy raw readings into a steady one.
#[derive(Default)]
pub struct Signal {
    raw: VecDeque<(f64, f32)>,
    smooth: VecDeque<(f64, f32)>,
}

impl Signal {
    const MEDIAN_WINDOW: f64 = 2.0;
    const MEDIAN_MAX: usize = 7;
    const TIME_CONSTANT: f64 = 0.7;
    const HISTORY: f64 = 40.0;
    const TREND_LOOKBACK: f64 = 3.0;
    const TREND_DB: f32 = 3.0;

    pub fn push(&mut self, now: f64, rssi: f32) {
        self.raw.push_back((now, rssi));
        while self.raw.len() > Self::MEDIAN_MAX
            || self.raw.front().is_some_and(|r| now - r.0 > Self::MEDIAN_WINDOW)
        {
            self.raw.pop_front();
        }
        let mut sorted: Vec<f32> = self.raw.iter().map(|r| r.1).collect();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];

        let value = match self.smooth.back() {
            Some(&(t, prev)) => {
                let blend = 1.0 - (-(now - t).max(0.0) / Self::TIME_CONSTANT).exp();
                prev + (median - prev) * blend as f32
            }
            None => median,
        };
        self.smooth.push_back((now, value));
        while self.smooth.front().is_some_and(|s| now - s.0 > Self::HISTORY) {
            self.smooth.pop_front();
        }
    }

    pub fn dbm(&self) -> Option<f32> {
        self.smooth.back().map(|s| s.1)
    }

    pub fn last_time(&self) -> Option<f64> {
        self.smooth.back().map(|s| s.0)
    }

    pub fn trend(&self) -> Trend {
        let Some(&(now, current)) = self.smooth.back() else {
            return Trend::Steady;
        };
        let earlier = self
            .smooth
            .iter()
            .rev()
            .find(|s| now - s.0 >= Self::TREND_LOOKBACK);
        match earlier.map(|s| current - s.1) {
            Some(d) if d >= Self::TREND_DB => Trend::Warmer,
            Some(d) if d <= -Self::TREND_DB => Trend::Colder,
            _ => Trend::Steady,
        }
    }
}

/// 0.0 = barely audible, 1.0 = right next to it.
pub fn level(dbm: f32) -> f32 {
    ((dbm + 95.0) / 55.0).clamp(0.0, 1.0)
}

/// Words plus a deliberately coarse distance: walls, pockets and bodies move
/// the reading too much for a precise figure to be honest.
pub fn proximity(dbm: f32) -> (&'static str, &'static str) {
    match dbm {
        d if d >= -48.0 => ("Right here", "within about 1 m"),
        d if d >= -62.0 => ("Very close", "roughly 1\u{2013}3 m"),
        d if d >= -74.0 => ("Close", "roughly 3\u{2013}8 m"),
        d if d >= -85.0 => ("Nearby", "roughly 8\u{2013}15 m"),
        _ => ("Far", "15 m or more"),
    }
}

/// Seconds between beeps, like a parking sensor.
pub fn beep_interval(level: f32) -> f64 {
    let (slow, fast) = (1.2_f64, 0.12_f64);
    slow * (fast / slow).powf(f64::from(level.clamp(0.0, 1.0)))
}

pub struct Device {
    pub addr: u64,
    pub name: Option<String>,
    pub guess: Option<&'static str>,
    kind: Option<Kind>,
    pub paired: bool,
    pub connected: bool,
    pub ble: bool,
    pub signal: Signal,
    pub last_heard: Option<f64>,
}

impl Device {
    fn new(addr: u64) -> Self {
        Device {
            addr,
            name: None,
            guess: None,
            kind: None,
            paired: false,
            connected: false,
            ble: false,
            signal: Signal::default(),
            last_heard: None,
        }
    }

    pub fn title(&self) -> &str {
        self.name.as_deref().or(self.guess).unwrap_or("Unknown device")
    }

    pub fn kind(&self) -> Option<Kind> {
        self.kind.or_else(|| self.name.as_deref().and_then(kind_from_name))
    }

    pub fn identified(&self) -> bool {
        self.paired || self.name.is_some() || self.guess.is_some()
    }

    /// Last two address bytes, to tell apart several "Apple device" rows.
    pub fn short_addr(&self) -> String {
        format!("{:02X}:{:02X}", (self.addr >> 8) & 0xff, self.addr & 0xff)
    }

    /// How long a reading stays valid. Classic Bluetooth only reports once per
    /// scan round, which can take half a minute; LE reports many times a second.
    fn patience(&self) -> f64 {
        if self.ble { 8.0 } else { 45.0 }
    }

    /// Current smoothed strength, or `None` if there is no recent reading.
    pub fn dbm(&self, now: f64) -> Option<f32> {
        let age = now - self.signal.last_time()?;
        (age <= self.patience()).then(|| self.signal.dbm())?
    }

    /// In range right now, even if Windows gave no strength for it.
    pub fn in_range(&self, now: f64) -> bool {
        self.last_heard.is_some_and(|t| now - t <= self.patience())
    }
}

#[derive(Default)]
pub struct Store {
    pub devices: HashMap<u64, Device>,
}

impl Store {
    const FORGET_AFTER: f64 = 90.0;

    pub fn apply(&mut self, now: f64, s: Sighting) {
        let d = self.devices.entry(s.addr).or_insert_with(|| Device::new(s.addr));
        if let Some(name) = s.name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()) {
            d.name = Some(name);
        }
        d.guess = s.guess.or(d.guess);
        d.kind = s.kind.or(d.kind);
        d.paired = s.paired.unwrap_or(d.paired);
        d.connected = s.connected.unwrap_or(d.connected);
        if s.heard {
            d.last_heard = Some(now);
            d.ble |= s.ble;
        }
        // 127 and -127 are "not available" markers, not readings.
        if let Some(rssi) = s.rssi.filter(|r| (-126..=20).contains(r)) {
            d.signal.push(now, f32::from(rssi));
        }
    }

    /// Drops strangers that have gone quiet. Paired devices and `keep` stay.
    pub fn prune(&mut self, now: f64, keep: Option<u64>) {
        self.devices.retain(|addr, d| {
            d.paired
                || Some(*addr) == keep
                || d.last_heard.is_some_and(|t| now - t < Self::FORGET_AFTER)
        });
    }
}

fn kind_from_name(name: &str) -> Option<Kind> {
    let n = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["buds", "airpods", "headphone", "headset", "speaker", "soundbar", "jbl", "bose", "earphone"]) {
        Some(Kind::Audio)
    } else if has(&["watch", "band", "fitbit"]) {
        Some(Kind::Wearable)
    } else if has(&["laptop", "desktop-", "macbook", "thinkpad", "notebook"]) {
        Some(Kind::Computer)
    } else if has(&["iphone", "phone", "pixel", "galaxy", "redmi", "oneplus"]) {
        Some(Kind::Phone)
    } else {
        None
    }
}

/// Best guess at an unnamed LE device from its manufacturer data.
pub fn guess_from_manufacturer(company: u16, data: &[u8]) -> (Option<&'static str>, Option<Kind>) {
    match company {
        0x004C => match data.first() {
            Some(0x07) => (Some("AirPods or Beats"), Some(Kind::Audio)),
            Some(0x12) => (Some("Apple Find My item"), None),
            Some(0x02) => (Some("Bluetooth beacon"), None),
            _ => (Some("Apple device"), None),
        },
        // Windows "connected devices" beacon: the low 5 bits of byte 1 are the device type.
        0x0006 if data.first() == Some(&0x01) => match data.get(1).map(|b| b & 0x1f) {
            Some(1) => (Some("Xbox"), None),
            Some(9) => (Some("Windows PC"), Some(Kind::Computer)),
            Some(15) => (Some("Windows laptop"), Some(Kind::Computer)),
            Some(16) => (Some("Windows tablet"), Some(Kind::Computer)),
            _ => (Some("Windows device"), None),
        },
        0x0006 => (Some("Microsoft device"), None),
        0x0075 => (Some("Samsung device"), None),
        0x00E0 => (Some("Google device"), None),
        0x0057 => (Some("JBL or Harman device"), Some(Kind::Audio)),
        0x009E => (Some("Bose device"), Some(Kind::Audio)),
        0x012D => (Some("Sony device"), None),
        0x00C4 => (Some("LG device"), None),
        0x027D => (Some("Huawei device"), None),
        0x038F => (Some("Xiaomi device"), None),
        0x0087 => (Some("Garmin device"), Some(Kind::Wearable)),
        0x01DA => (Some("Logitech device"), Some(Kind::Accessory)),
        _ => (None, None),
    }
}

/// Reads the remote address from a Windows device id such as
/// `Bluetooth#Bluetooth00:11:22:33:44:55-66:77:88:99:aa:bb`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn addr_from_id(id: &str) -> Option<u64> {
    let tail = id.rsplit('-').next()?;
    let parts: Vec<&str> = tail.split(':').collect();
    if parts.len() != 6 || parts.iter().any(|p| p.len() != 2) {
        return None;
    }
    u64::from_str_radix(&parts.concat(), 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(addr: u64, rssi: i16) -> Sighting {
        Sighting { addr, rssi: Some(rssi), heard: true, ble: true, ..Default::default() }
    }

    #[test]
    fn one_wild_reading_barely_moves_the_result() {
        let mut s = Signal::default();
        for i in 0..20 {
            s.push(f64::from(i) * 0.1, -60.0);
        }
        s.push(2.0, -95.0);
        assert!((s.dbm().unwrap() + 60.0).abs() < 0.5);
    }

    #[test]
    fn follows_a_real_change_within_two_seconds() {
        let mut s = Signal::default();
        for i in 0..20 {
            s.push(f64::from(i) * 0.1, -80.0);
        }
        for i in 20..40 {
            s.push(f64::from(i) * 0.1, -50.0);
        }
        assert!(s.dbm().unwrap() > -56.0, "{:?}", s.dbm());
        assert_eq!(s.trend(), Trend::Warmer);
    }

    #[test]
    fn trend_colder_and_steady() {
        let mut s = Signal::default();
        assert_eq!(s.trend(), Trend::Steady);
        for i in 0..50 {
            s.push(f64::from(i) * 0.1, -50.0);
        }
        assert_eq!(s.trend(), Trend::Steady);
        for i in 50..80 {
            s.push(f64::from(i) * 0.1, -70.0);
        }
        assert_eq!(s.trend(), Trend::Colder);
    }

    #[test]
    fn slow_classic_readings_still_give_a_trend() {
        let mut s = Signal::default();
        s.push(0.0, -80.0);
        s.push(12.0, -60.0);
        assert!((s.dbm().unwrap() + 60.0).abs() < 0.1);
        assert_eq!(s.trend(), Trend::Warmer);
    }

    #[test]
    fn placeholder_readings_are_ignored() {
        let mut store = Store::default();
        store.apply(0.0, heard(1, -127));
        store.apply(0.0, heard(1, 127));
        let d = &store.devices[&1];
        assert_eq!(d.dbm(0.0), None);
        assert!(d.in_range(0.0));
    }

    #[test]
    fn readings_expire() {
        let mut store = Store::default();
        store.apply(0.0, heard(1, -60));
        assert!(store.devices[&1].dbm(5.0).is_some());
        assert!(store.devices[&1].dbm(9.0).is_none());
        // Classic-only devices report far less often, so they get longer.
        store.apply(0.0, Sighting { ble: false, ..heard(2, -60) });
        assert!(store.devices[&2].dbm(40.0).is_some());
        assert!(store.devices[&2].dbm(46.0).is_none());
    }

    #[test]
    fn prune_keeps_paired_and_tracked() {
        let mut store = Store::default();
        for addr in 1..=3 {
            store.apply(0.0, heard(addr, -60));
        }
        store.apply(0.0, Sighting { addr: 2, paired: Some(true), ..Default::default() });
        store.prune(100.0, Some(3));
        let mut left: Vec<_> = store.devices.keys().copied().collect();
        left.sort_unstable();
        assert_eq!(left, [2, 3]);
    }

    #[test]
    fn later_reports_do_not_erase_what_is_known() {
        let mut store = Store::default();
        store.apply(0.0, Sighting { name: Some("My Phone".into()), paired: Some(true), ..heard(1, -60) });
        store.apply(1.0, Sighting { name: Some("  ".into()), guess: Some("Apple device"), ..heard(1, -61) });
        let d = &store.devices[&1];
        assert_eq!(d.title(), "My Phone");
        assert_eq!(d.kind(), Some(Kind::Phone));
        assert!(d.paired);
    }

    #[test]
    fn level_and_beeps_rise_with_strength() {
        assert_eq!(level(-120.0), 0.0);
        assert_eq!(level(-30.0), 1.0);
        assert!(level(-60.0) > level(-80.0));
        assert!((beep_interval(0.0) - 1.2).abs() < 1e-9);
        assert!((beep_interval(1.0) - 0.12).abs() < 1e-9);
        assert!(beep_interval(0.7) < beep_interval(0.3));
    }

    #[test]
    fn windows_ids() {
        assert_eq!(
            addr_from_id("Bluetooth#Bluetooth00:11:22:33:44:55-66:77:88:99:aa:bb"),
            Some(0x6677_8899_aabb)
        );
        assert_eq!(
            addr_from_id("BluetoothLE#BluetoothLE00:11:22:33:44:55-66:77:88:99:aa:bb"),
            Some(0x6677_8899_aabb)
        );
        assert_eq!(addr_from_id("Bluetooth#nonsense"), None);
        assert_eq!(addr_from_id(""), None);
    }

    #[test]
    fn manufacturer_guesses() {
        assert_eq!(guess_from_manufacturer(0x004C, &[0x10, 5]).0, Some("Apple device"));
        assert_eq!(guess_from_manufacturer(0x004C, &[0x07, 5]).1, Some(Kind::Audio));
        assert_eq!(guess_from_manufacturer(0x0006, &[1, 0x20 | 15]).0, Some("Windows laptop"));
        assert_eq!(guess_from_manufacturer(0x0006, &[1]).0, Some("Windows device"));
        assert_eq!(guess_from_manufacturer(0xFFFF, &[]), (None, None));
    }
}
