//! Battery levels of keyboards and mice on Windows.
//!
//! Keyboard: DAREU A87 Pro (2.4 GHz receiver with battery-reporting firmware, read-only listener).
//! Mice (multi-protocol, strictly read-only except verified CompX query):
//! 1. Rapoo 2.4 GHz / wired mice (VID 0x24AE, passive read-only listener on FF00:0002 for Nordic
//!    report 0x07 and legacy/Telink report 0xBB 0xB0 — zero bytes written to the receiver).
//! 2. CompX 2.4 GHz mice (VID 0x3554, e.g. EWEADN S9V2, verified read-only 17-byte query).
//! 3. Any connected Bluetooth / BLE mouse (via Windows native DEVPKEY_Bluetooth_Battery).
//! 4. Any USB mouse exposing a standard HID battery usage (0x06:0x20 or 0x85:0x65).

#![cfg_attr(not(windows), allow(dead_code))]

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

const META_KEY: &str = "peripherals";
/// Media key codes the keyboard firmware uses for its level; the voltage step is the offset + 0xB7.
const KEYBOARD_CODES: std::ops::RangeInclusive<u16> = 0x2F0..=0x338;
/// An unchanged level is written back this often, so a restart shows when it was last seen.
const RESAVE_MS: i64 = 10 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Keyboard,
    Mouse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Link {
    /// On its 2.4 GHz receiver.
    Wireless,
    /// Over Bluetooth (Windows reports the level natively).
    Bluetooth,
    /// Receiver plugged in, device asleep or switched off.
    Asleep,
    /// Used over the USB cable.
    Wired,
    /// Neither receiver, Bluetooth, nor cable.
    Absent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Peripheral {
    pub kind: Kind,
    pub name: String,
    pub link: Link,
    pub pct: Option<u8>,
    pub charging: bool,
    pub updated_at_ms: Option<i64>,
}

impl Peripheral {
    fn new(kind: Kind, name: &str) -> Self {
        Self {
            kind,
            name: name.to_string(),
            link: Link::Absent,
            pct: None,
            charging: false,
            updated_at_ms: None,
        }
    }
}

/// Last known state, including devices that have been seen before but are not here now.
pub fn load(conn: &rusqlite::Connection) -> Vec<Peripheral> {
    crate::db::get_meta(conn, META_KEY)
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(conn: &rusqlite::Connection, items: &[Peripheral]) -> anyhow::Result<()> {
    crate::db::set_meta(conn, META_KEY, &serde_json::to_string(items)?)
}

pub fn pct_of(items: &[Peripheral], kind: Kind) -> Option<f64> {
    let p = items.iter().find(|p| p.kind == kind)?;
    p.pct.map(f64::from)
}

/// Level in a report of the keyboard receiver's media key channel: `[3, code low, code high]`.
/// The vendor's own scale: voltage step 0xDC is empty, 0xFF is full.
fn keyboard_pct(report: &[u8]) -> Option<u8> {
    let [3, lo, hi, ..] = *report else {
        return None;
    };
    let code = u16::from_le_bytes([lo, hi]);
    if !KEYBOARD_CODES.contains(&code) {
        return None;
    }
    let step = u32::from(code - KEYBOARD_CODES.start()) + 0xB7;
    Some((step.saturating_sub(0xDC) * 100 / 0x23).min(100) as u8)
}

const MOUSE_ONLINE: u8 = 3;
const MOUSE_BATTERY: u8 = 4;

/// Every CompX mouse report, both ways, adds up to 0x55.
fn mouse_query(cmd: u8) -> [u8; 17] {
    let mut q = [0u8; 17];
    q[0] = 8;
    q[1] = cmd;
    q[16] = 0x55u8.wrapping_sub(8).wrapping_sub(cmd);
    q
}

/// Payload of a CompX reply to `cmd`; None for any other report or a damaged one.
fn mouse_reply(cmd: u8, report: &[u8]) -> Option<&[u8]> {
    let sum = report.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    (report.len() == 17 && report[0] == 8 && report[1] == cmd && sum == 0x55).then(|| &report[6..16])
}

fn mouse_level(payload: &[u8]) -> Option<(u8, bool)> {
    (payload[0] <= 100).then(|| (payload[0], payload[1] != 0))
}

/// Whether a CompX VID (0x3554) product is safe to query as a mouse.
/// Known mouse PIDs always pass; unknown ones must expose a mouse HID collection and not look like a keyboard.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_safe_compx_mouse(pid: u16, has_mouse_coll: bool, product_name: Option<&str>) -> bool {
    if pid == 0xF517 {
        return true;
    }
    if !has_mouse_coll {
        return false;
    }
    let name = product_name.unwrap_or("").to_ascii_lowercase();
    if name.contains("keyboard") || name.contains("keypad") || name.contains("royal kludge") {
        return false;
    }
    !name.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| {
        w == "kb"
            || w == "rk"
            || (w.len() > 2 && w.starts_with("rk") && w[2..].bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Decodes a Rapoo legacy/Telink passive heartbeat (`BB B0 ... <charge> <pct>`, 7 bytes).
fn decode_rapoo_legacy(report: &[u8]) -> Option<(u8, bool)> {
    if report.len() != 7 || report[0] != 0xBB || report[1] != 0xB0 {
        return None;
    }
    let pct = report[6];
    (1..=100).contains(&pct).then(|| (pct, (report[5] & 0x02) != 0))
}

/// Decodes a Rapoo Nordic nRF54L / Gen-2 passive status report (`0x07`, >= 9 bytes).
/// Byte 7: 0 or 1 = battery, 2 or 3 = charging. Byte 8: percentage 1..=100.
/// For VT7 Gen-2 (`0x1413` / `0x4613`), 0 and 1 are startup placeholders so only 2..=100 is valid.
fn decode_rapoo_nordic(pid: u16, report: &[u8]) -> Option<(u8, bool)> {
    if report.len() < 9 || report[0] != 0x07 {
        return None;
    }
    let pct = report[8];
    if matches!(pid, 0x1413 | 0x4613) {
        let valid_link = matches!(report[1] & 0xF0, 0x10 | 0x20);
        return (valid_link && (2..=100).contains(&pct)).then(|| (pct, (report[7] & 0x02) != 0));
    }
    let valid_link = (report[1] & 0x0F) <= 2;
    let valid_state = report[7] <= 3;
    (valid_link && valid_state && (1..=100).contains(&pct)).then(|| (pct, report[7] >= 2))
}

/// Decodes either Rapoo passive mouse report format, returning `(pct, charging, embedded_cable_pid)`.
#[cfg_attr(not(windows), allow(dead_code))]
fn decode_rapoo_report(pid: u16, report: &[u8]) -> Option<(u8, bool, Option<u16>)> {
    match report.first().copied()? {
        0xBB => decode_rapoo_legacy(report).map(|(p, c)| (p, c, None)),
        0x07 => decode_rapoo_nordic(pid, report).map(|(p, c)| {
            let embedded = (report.len() >= 15)
                .then(|| u16::from_le_bytes([report[13], report[14]]))
                .filter(|&v| v != 0);
            (p, c, embedded)
        }),
        _ => None,
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn rapoo_is_wired(pid: u16) -> bool {
    (0x4400..=0x4BFF).contains(&pid)
}

/// Known Rapoo mouse model names by receiver PID or cable PID (from Rapoo's public AHUB list).
fn lookup_rapoo_name(pid: u16) -> Option<&'static str> {
    const MODELS: &[(u16, u16, &str)] = &[
        (0x1464, 0x4664, "雷柏 VT3S V2"),
        (0x1462, 0x4662, "雷柏 VT3 V2"),
        (0x1B06, 0x4B06, "雷柏 VT3 Max V2"),
        (0x146D, 0x466D, "雷柏 VT3 Max 大师版 V2"),
        (0x146E, 0x466E, "雷柏 VT3S Max 大师版 V2"),
        (0x1417, 0x4617, "雷柏 VT3 Max 二代"),
        (0x1412, 0x4612, "雷柏 VT3"),
        (0x1411, 0x4611, "雷柏 VT3S"),
        (0x1421, 0x4621, "雷柏 VT3S Max"),
        (0x144B, 0x464B, "雷柏 VT3S Max V2"),
        (0x1B07, 0x4B07, "雷柏 VT3S Max V2"),
        (0x14A5, 0x46A5, "雷柏 VT3 Pro V2"),
        (0x14A6, 0x46A6, "雷柏 VT3S Pro V2"),
        (0x14A2, 0x46A2, "雷柏 VT3S Air Max"),
        (0x1B0C, 0x4B0C, "雷柏 VT3 Air Max V2"),
        (0x1B0D, 0x4B0D, "雷柏 VT3S Air Max V2"),
        (0x1413, 0x4613, "雷柏 VT7"),
        (0x1416, 0x4616, "雷柏 VT7 Max"),
        (0x1459, 0x4659, "雷柏 VT7S V2"),
        (0x14A7, 0x46A7, "雷柏 VT7 Pro V2"),
        (0x14A8, 0x46A8, "雷柏 VT7S Pro V2"),
        (0x1B05, 0x4B05, "雷柏 VT7 Max V2"),
        (0x1B02, 0x4B02, "雷柏 VT7S Max V2"),
        (0x1470, 0x4670, "雷柏 VT7 Max 大师版 V2"),
        (0x1471, 0x4671, "雷柏 VT7S Max 大师版 V2"),
        (0x1B0E, 0x4B0E, "雷柏 VT7 Air Max V2"),
        (0x1B0F, 0x4B0F, "雷柏 VT7S Air Max V2"),
        (0x1414, 0x4614, "雷柏 VT9"),
        (0x1418, 0x4618, "雷柏 VT9 Max"),
        (0x1466, 0x4666, "雷柏 VT9 V2"),
        (0x14A9, 0x46A9, "雷柏 VT9 Pro V2"),
        (0x1453, 0x4653, "雷柏 VT9S V2"),
        (0x14AA, 0x46AA, "雷柏 VT9S Pro V2"),
        (0x1B08, 0x4B08, "雷柏 VT9 Max V2"),
        (0x1B01, 0x4B01, "雷柏 VT9S Max V2"),
        (0x1473, 0x4673, "雷柏 VT9 Max 大师版 V2"),
        (0x1B10, 0x4B10, "雷柏 VT9 Air Max V2"),
        (0x1B11, 0x4B11, "雷柏 VT9S Air Max V2"),
        (0x1415, 0x4615, "雷柏 VT1"),
        (0x1444, 0x4644, "雷柏 VT1 Max"),
        (0x146A, 0x466A, "雷柏 VT1S V2"),
        (0x1B0A, 0x4B0A, "雷柏 VT1S Max V2"),
        (0x1410, 0x4610, "雷柏 VT0"),
        (0x1420, 0x4620, "雷柏 VT0 Max"),
        (0x144A, 0x464A, "雷柏 VT0 Max 大师版"),
        (0x14A1, 0x46A1, "雷柏 VT0 Air Max"),
        (0x1422, 0x4622, "雷柏 VT2"),
        (0x1423, 0x4623, "雷柏 VT2 Max"),
        (0x1468, 0x4668, "雷柏 VT2 V2"),
        (0x145D, 0x465D, "雷柏 VT2S V2"),
        (0x1B09, 0x4B09, "雷柏 VT2 Max V2"),
        (0x1B04, 0x4B04, "雷柏 VT2S Max V2"),
        (0x1475, 0x4675, "雷柏 VT2 Max 大师版 V2"),
        (0x1476, 0x4676, "雷柏 VT2S Max 大师版 V2"),
        (0x1B12, 0x4B12, "雷柏 VT2 Air Max V2"),
        (0x1B13, 0x4B13, "雷柏 VT2S Air Max V2"),
        (0x14A4, 0x46A4, "雷柏 VT2K Max"),
        (0x1B20, 0x4B20, "雷柏 VT2 RT V2"),
        (0x145B, 0x465B, "雷柏 VT4 V2"),
        (0x1B03, 0x4B03, "雷柏 VT4 Max V2"),
        (0x1477, 0x4677, "雷柏 VT4 Max 大师版 V2"),
        (0x1B14, 0x4B14, "雷柏 VT4 Air Max V2"),
        (0x1451, 0x4651, "雷柏 VT6"),
        (0x1452, 0x4652, "雷柏 VT6 Max"),
        (0x146C, 0x466C, "雷柏 VT8 V2"),
        (0x1B0B, 0x4B0B, "雷柏 VT8 Max V2"),
        (0x1478, 0x4678, "雷柏 VT8 Max 大师版 V2"),
        (0x1B15, 0x4B15, "雷柏 VT8 Air Max V2"),
    ];
    for &(rx, tx, name) in MODELS {
        if pid == rx || pid == tx {
            return Some(name);
        }
    }
    match pid {
        0x185A | 0x1211 => Some("雷柏 VT9 Pro"),
        0x1200 => Some("雷柏 VT9 Air"),
        0x1205 | 0x1601 => Some("雷柏 VT9 Pro 4K"),
        0x1215 => Some("雷柏 VT3 Pro"),
        0x1233 => Some("雷柏 VT1 Pro Max"),
        0x1244 => Some("雷柏 VT3 Pro Max"),
        0x1870 => Some("雷柏 MT760"),
        _ => None,
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn rapoo_model_name(pid: u16, frame_cable_pid: Option<u16>, usb_product: Option<&str>) -> String {
    if let Some(name) = lookup_rapoo_name(pid) {
        return name.to_string();
    }
    if let Some(name) = frame_cable_pid.and_then(lookup_rapoo_name) {
        return name.to_string();
    }
    if let Some(prod) = usb_product.map(str::trim).filter(|s| {
        !s.is_empty()
            && !s.eq_ignore_ascii_case("Rapoo Gaming Device")
            && !s.eq_ignore_ascii_case("Rapoo 2.4G Wireless Device")
    }) {
        return prod.to_string();
    }
    "雷柏鼠标".to_string()
}

/// Scales a raw standard HID battery value into 0..=100 using its report descriptor logical bounds.
#[cfg_attr(not(windows), allow(dead_code))]
fn scale_hid_battery(raw: u32, logical_min: i32, logical_max: i32) -> Option<u8> {
    if logical_max <= logical_min {
        return (raw <= 100).then_some(raw as u8);
    }
    let val = raw as i64;
    let min = i64::from(logical_min);
    let max = i64::from(logical_max);
    if val < min || val > max {
        return None;
    }
    let span = max - min;
    let pct = ((val - min) * 100 + span / 2) / span;
    Some(pct.clamp(0, 100) as u8)
}

pub type OnChange = Box<dyn Fn(&[Peripheral]) + Send + Sync>;

#[cfg(windows)]
#[derive(Clone)]
struct RapooLive {
    path: String,
    name: String,
    wired: bool,
    pct: u8,
    charging: bool,
    seen_at: std::time::Instant,
}

pub struct Monitor {
    items: Mutex<Vec<Peripheral>>,
    on_change: OnChange,
    #[cfg(windows)]
    last_poll: Mutex<Option<std::time::Instant>>,
    #[cfg(windows)]
    rapoo_live: Mutex<Option<RapooLive>>,
    #[cfg(windows)]
    rapoo_first_seen: Mutex<Option<(String, std::time::Instant)>>,
}

impl Monitor {
    pub fn new(known: Vec<Peripheral>, on_change: OnChange) -> Self {
        Self {
            items: Mutex::new(known),
            on_change,
            #[cfg(windows)]
            last_poll: Mutex::new(None),
            #[cfg(windows)]
            rapoo_live: Mutex::new(None),
            #[cfg(windows)]
            rapoo_first_seen: Mutex::new(None),
        }
    }

    pub fn snapshot(&self) -> Vec<Peripheral> {
        self.items.lock().unwrap().clone()
    }

    /// Marks the currently remembered device of `kind` as absent without changing its name or last level.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn mark_absent(&self, kind: Kind) {
        let mut items = self.items.lock().unwrap();
        let Some(cur) = items.iter_mut().find(|p| p.kind == kind) else {
            return;
        };
        if cur.link == Link::Absent && !cur.charging {
            return;
        }
        cur.link = Link::Absent;
        cur.charging = false;
        let snap = items.clone();
        drop(items);
        (self.on_change)(&snap);
    }

    /// Applies what was just observed and reports it onwards when it is worth showing or keeping.
    /// Switching to a different device of the same kind clears the previous device's stale level.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn observe(&self, kind: Kind, name: &str, link: Link, level: Option<(u8, bool)>, now_ms: i64) {
        if link == Link::Absent {
            self.mark_absent(kind);
            return;
        }
        let mut items = self.items.lock().unwrap();
        let at = match items.iter().position(|p| p.kind == kind) {
            Some(i) => i,
            None => {
                items.push(Peripheral::new(kind, name));
                items.sort_by_key(|p| p.kind == Kind::Mouse);
                items.iter().position(|p| p.kind == kind).unwrap_or(0)
            }
        };
        let old = items[at].clone();
        let cur = &mut items[at];
        if cur.name != name {
            cur.name = name.to_string();
            cur.pct = None;
            cur.charging = false;
            cur.updated_at_ms = None;
        }
        cur.link = link;
        if let Some((pct, charging)) = level {
            cur.pct = Some(pct);
            cur.charging = charging;
            cur.updated_at_ms = Some(now_ms);
        } else if matches!(link, Link::Asleep | Link::Absent) {
            cur.charging = false;
        }
        let looks_same = (old.name.as_str(), old.link, old.pct, old.charging)
            == (cur.name.as_str(), cur.link, cur.pct, cur.charging);
        if looks_same && (level.is_none() || !resave_due(&old, now_ms)) {
            return;
        }
        let snap = items.clone();
        drop(items);
        (self.on_change)(&snap);
    }
}

/// Whether an unchanged reading crosses into a new save slot, so the kept time never lags by more
/// than `RESAVE_MS` without a write per report.
fn resave_due(old: &Peripheral, now_ms: i64) -> bool {
    old.updated_at_ms.is_none_or(|t| t / RESAVE_MS != now_ms / RESAVE_MS)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDevicePropertyW, DIGCF_PRESENT, SP_DEVINFO_DATA,
    };
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetFeature, HidD_GetInputReport,
        HidD_GetPreparsedData, HidD_GetProductString, HidP_Feature, HidP_GetCaps,
        HidP_GetUsageValue, HidP_GetValueCaps, HidP_Input, HIDD_ATTRIBUTES, HIDP_CAPS,
        HIDP_REPORT_TYPE, HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS, PHIDP_PREPARSED_DATA,
    };
    use windows::Win32::Devices::Properties::{
        DEVPKEY_DeviceContainer_Category, DEVPKEY_Device_ContainerId,
        DEVPKEY_Device_FriendlyName, DEVPROPTYPE,
    };
    use windows::Win32::Foundation::{DEVPROPKEY, HANDLE};
    use windows::core::GUID;

    const KEYBOARD: &str = "达尔优 A87 Pro";
    const KEYBOARD_RECEIVER: &str = "vid_05ac&pid_024f";
    const KEYBOARD_CABLE: &str = "vid_260d&pid_0028";
    const COMPX_VID: u16 = 0x3554;
    const EWEADN_PID: u16 = 0xF517;
    const RAPOO_VID: u16 = 0x24AE;

    /// Time without a Rapoo heartbeat before marking the mouse asleep.
    const RAPOO_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
    /// Grace period after first spotting a Rapoo receiver before marking it asleep.
    const RAPOO_STARTUP_GRACE: Duration = Duration::from_secs(15);

    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_READ_WRITE: u32 = 3;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    const INVALID_HANDLE: isize = -1;
    const ERROR_IO_PENDING: i32 = 997;
    const WAIT_OBJECT_0: u32 = 0;
    const DIGCF_PRESENT_INTERFACE: u32 = 0x12;

    const GUID_DEVCLASS_MOUSE: GUID = GUID::from_u128(0x4d36e96f_e325_11ce_bfc1_08002be10318);
    const GUID_DEVCLASS_BLUETOOTH: GUID = GUID::from_u128(0xe0cbf06c_cd8b_4647_bb8a_263b43f0f974);
    const DEVPKEY_BLUETOOTH_BATTERY: DEVPROPKEY = DEVPROPKEY {
        fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
        pid: 2,
    };
    const DEVPKEY_DEVICE_IS_CONNECTED: DEVPROPKEY = DEVPROPKEY {
        fmtid: GUID::from_u128(0x83da6326_97a6_4088_9453_a1923f573b29),
        pid: 15,
    };

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RawGuid(u32, u16, u16, [u8; 8]);

    #[repr(C)]
    struct InterfaceData {
        size: u32,
        class: RawGuid,
        flags: u32,
        reserved: usize,
    }

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u64,
        event: isize,
    }

    #[link(name = "hid")]
    extern "system" {
        fn HidD_GetHidGuid(guid: *mut RawGuid);
        fn HidD_SetOutputReport(h: isize, buf: *const u8, len: u32) -> u8;
    }

    #[link(name = "setupapi")]
    extern "system" {
        #[link_name = "SetupDiGetClassDevsW"]
        fn raw_setup_di_get_class_devs_w(
            guid: *const RawGuid,
            en: *const u16,
            hwnd: isize,
            flags: u32,
        ) -> isize;
        fn SetupDiEnumDeviceInterfaces(
            set: isize,
            dev: *const c_void,
            guid: *const RawGuid,
            index: u32,
            out: *mut InterfaceData,
        ) -> i32;
        fn SetupDiGetDeviceInterfaceDetailW(
            set: isize,
            data: *const InterfaceData,
            detail: *mut c_void,
            size: u32,
            needed: *mut u32,
            dev: *mut c_void,
        ) -> i32;
        #[link_name = "SetupDiDestroyDeviceInfoList"]
        fn raw_setup_di_destroy_device_info_list(set: isize) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *const c_void,
            disposition: u32,
            flags: u32,
            template: isize,
        ) -> isize;
        fn CloseHandle(h: isize) -> i32;
        fn ReadFile(h: isize, buf: *mut u8, len: u32, read: *mut u32, ov: *mut Overlapped) -> i32;
        fn CreateEventW(
            security: *const c_void,
            manual: i32,
            initial: i32,
            name: *const u16,
        ) -> isize;
        fn WaitForSingleObject(h: isize, ms: u32) -> u32;
        fn GetOverlappedResult(h: isize, ov: *mut Overlapped, read: *mut u32, wait: i32) -> i32;
        fn CancelIoEx(h: isize, ov: *mut Overlapped) -> i32;
    }

    struct Handle(isize);

    impl Handle {
        fn open(path: &[u16], access: u32, flags: u32) -> Option<Self> {
            let h = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    access,
                    FILE_SHARE_READ_WRITE,
                    null(),
                    OPEN_EXISTING,
                    flags,
                    0,
                )
            };
            (h != INVALID_HANDLE && h != 0).then_some(Self(h))
        }

        fn as_win_handle(&self) -> HANDLE {
            HANDLE(self.0 as *mut c_void)
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    #[derive(Clone)]
    struct HidEntry {
        path_w: Vec<u16>,
        path_lower: String,
        vid: u16,
        pid: u16,
        usage_page: u16,
        usage: u16,
        in_len: u16,
        out_len: u16,
        feat_len: u16,
        product: Option<String>,
    }

    fn read_product_string(h: HANDLE) -> Option<String> {
        let mut buf = [0u16; 128];
        let ok = unsafe {
            HidD_GetProductString(h, buf.as_mut_ptr().cast(), (buf.len() * 2) as u32)
        };
        if !ok {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    /// Enumerates every present HID interface along with its VID/PID, usage caps, and product string.
    fn scan_hid() -> Vec<HidEntry> {
        let mut out = Vec::new();
        unsafe {
            let mut guid = RawGuid::default();
            HidD_GetHidGuid(&mut guid);
            let set = raw_setup_di_get_class_devs_w(&guid, null(), 0, DIGCF_PRESENT_INTERFACE);
            if set == INVALID_HANDLE {
                return out;
            }
            for index in 0.. {
                let mut data = InterfaceData {
                    size: std::mem::size_of::<InterfaceData>() as u32,
                    class: RawGuid::default(),
                    flags: 0,
                    reserved: 0,
                };
                if SetupDiEnumDeviceInterfaces(set, null(), &guid, index, &mut data) == 0 {
                    break;
                }
                let mut need = 0u32;
                let _ = SetupDiGetDeviceInterfaceDetailW(
                    set,
                    &data,
                    null_mut(),
                    0,
                    &mut need,
                    null_mut(),
                );
                let mut buf = vec![0u32; (need as usize).div_ceil(4).max(2)];
                buf[0] = 8;
                let ok = SetupDiGetDeviceInterfaceDetailW(
                    set,
                    &data,
                    buf.as_mut_ptr().cast(),
                    need,
                    null_mut(),
                    null_mut(),
                );
                if ok == 0 {
                    continue;
                }
                let text = std::slice::from_raw_parts(
                    buf.as_ptr().add(1).cast::<u16>(),
                    (buf.len() - 1) * 2,
                );
                let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
                let mut path_w = text[..end].to_vec();
                path_w.push(0);
                let path_lower = String::from_utf16_lossy(&text[..end]).to_ascii_lowercase();

                let Some(h) = Handle::open(&path_w, 0, 0) else {
                    continue;
                };
                let wh = h.as_win_handle();
                let mut attr = HIDD_ATTRIBUTES {
                    Size: std::mem::size_of::<HIDD_ATTRIBUTES>() as u32,
                    ..Default::default()
                };
                if !HidD_GetAttributes(wh, &mut attr) {
                    continue;
                }
                let mut pp = PHIDP_PREPARSED_DATA::default();
                if !HidD_GetPreparsedData(wh, &mut pp) {
                    continue;
                }
                let mut caps = HIDP_CAPS::default();
                let ok_caps = HidP_GetCaps(pp, &mut caps) == HIDP_STATUS_SUCCESS;
                let _ = HidD_FreePreparsedData(pp);
                if !ok_caps {
                    continue;
                }
                let product = read_product_string(wh);
                out.push(HidEntry {
                    path_w,
                    path_lower,
                    vid: attr.VendorID,
                    pid: attr.ProductID,
                    usage_page: caps.UsagePage,
                    usage: caps.Usage,
                    in_len: caps.InputReportByteLength,
                    out_len: caps.OutputReportByteLength,
                    feat_len: caps.FeatureReportByteLength,
                    product,
                });
            }
            let _ = raw_setup_di_destroy_device_info_list(set);
        }
        out
    }

    fn mouse_vid_pids(entries: &[HidEntry]) -> HashSet<(u16, u16)> {
        entries
            .iter()
            .filter(|e| e.usage_page == 0x01 && e.usage == 0x02)
            .map(|e| (e.vid, e.pid))
            .collect()
    }

    /// Finds the preferred Rapoo passive mouse battery channel (wired preferred over dongle).
    fn find_rapoo_channel(entries: &[HidEntry]) -> Option<HidEntry> {
        let mice = mouse_vid_pids(entries);
        let mut candidates: Vec<&HidEntry> = entries
            .iter()
            .filter(|e| {
                e.vid == RAPOO_VID
                    && e.usage_page == 0xFF00
                    && e.usage == 0x0002
                    && e.in_len >= 7
                    && mice.contains(&(e.vid, e.pid))
            })
            .collect();
        candidates.sort_by_key(|e| (!rapoo_is_wired(e.pid), e.pid));
        candidates.into_iter().next().cloned()
    }

    /// Sends one read-only query to a CompX mouse receiver and waits briefly for its reply.
    fn ask_compx_mouse(path: &[u16], cmd: u8) -> Option<[u8; 17]> {
        let reader = Handle::open(path, GENERIC_READ, FILE_FLAG_OVERLAPPED)?;
        let writer = Handle::open(path, GENERIC_WRITE, 0)?;
        let event = Handle(unsafe { CreateEventW(null(), 1, 0, null()) });
        if event.0 == 0 {
            return None;
        }
        let query = mouse_query(cmd);
        let deadline = Instant::now() + Duration::from_millis(300);
        let mut sent = false;
        loop {
            let mut buf = [0u8; 17];
            let mut read = 0u32;
            let mut ov = Overlapped {
                internal: 0,
                internal_high: 0,
                offset: 0,
                event: event.0,
            };
            unsafe {
                let started = ReadFile(reader.0, buf.as_mut_ptr(), 17, null_mut(), &mut ov) != 0
                    || std::io::Error::last_os_error().raw_os_error() == Some(ERROR_IO_PENDING);
                if !started {
                    return None;
                }
                let asked = sent || HidD_SetOutputReport(writer.0, query.as_ptr(), 17) != 0;
                sent = true;
                let left = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
                let answered = asked && WaitForSingleObject(event.0, left) == WAIT_OBJECT_0;
                if !answered {
                    let _ = CancelIoEx(reader.0, &mut ov);
                }
                let done = GetOverlappedResult(reader.0, &mut ov, &mut read, 1) != 0;
                if !answered || !done {
                    return None;
                }
            }
            if mouse_reply(cmd, &buf[..(read as usize).min(17)]).is_some() {
                return Some(buf);
            }
        }
    }

    struct MouseReading {
        name: String,
        link: Link,
        level: Option<(u8, bool)>,
    }

    fn poll_compx_mouse(entries: &[HidEntry]) -> Option<MouseReading> {
        let mice = mouse_vid_pids(entries);
        let mut candidates: Vec<&HidEntry> = entries
            .iter()
            .filter(|e| {
                e.vid == COMPX_VID
                    && e.usage_page == 0xFF02
                    && e.usage == 0x0002
                    && e.in_len == 17
                    && e.out_len == 17
                    && is_safe_compx_mouse(
                        e.pid,
                        mice.contains(&(e.vid, e.pid)),
                        e.product.as_deref(),
                    )
            })
            .collect();
        candidates.sort_by_key(|e| e.pid != EWEADN_PID);
        let mut asleep_fallback: Option<String> = None;
        for entry in candidates {
            let name = if entry.pid == EWEADN_PID {
                "EWEADN S9V2".to_string()
            } else {
                entry
                    .product
                    .clone()
                    .unwrap_or_else(|| format!("2.4G 鼠标 ({:04X})", entry.pid))
            };
            let online = ask_compx_mouse(&entry.path_w, MOUSE_ONLINE)
                .is_some_and(|r| mouse_reply(MOUSE_ONLINE, &r).is_some_and(|p| p[0] == 1));
            if online {
                let level = ask_compx_mouse(&entry.path_w, MOUSE_BATTERY)
                    .and_then(|r| mouse_level(mouse_reply(MOUSE_BATTERY, &r)?));
                return Some(MouseReading {
                    name,
                    link: Link::Wireless,
                    level,
                });
            }
            if asleep_fallback.is_none() {
                asleep_fallback = Some(name);
            }
        }
        asleep_fallback.map(|name| MouseReading {
            name,
            link: Link::Asleep,
            level: None,
        })
    }

    /// Reads battery from any USB mouse exposing a standard HID battery usage (0x06:0x20 or 0x85:0x65).
    fn read_standard_hid_mouse(entries: &[HidEntry]) -> Option<(String, u8)> {
        let mice = mouse_vid_pids(entries);
        let mut names_by_dev: HashMap<(u16, u16), String> = HashMap::new();
        for e in entries {
            if let Some(p) = &e.product {
                names_by_dev.entry((e.vid, e.pid)).or_insert_with(|| p.clone());
            }
        }
        for e in entries {
            if !mice.contains(&(e.vid, e.pid)) {
                continue;
            }
            if let Some(pct) = read_standard_hid_collection(e) {
                let name = names_by_dev
                    .get(&(e.vid, e.pid))
                    .cloned()
                    .unwrap_or_else(|| "无线鼠标".to_string());
                return Some((name, pct));
            }
        }
        None
    }

    fn is_standard_battery_usage(page: u16, usage: u16) -> bool {
        (page == 0x06 && usage == 0x20) || (page == 0x85 && usage == 0x65)
    }

    fn read_standard_hid_collection(entry: &HidEntry) -> Option<u8> {
        let h = Handle::open(&entry.path_w, 0, 0)?;
        let wh = h.as_win_handle();
        let mut pp = PHIDP_PREPARSED_DATA::default();
        if !unsafe { HidD_GetPreparsedData(wh, &mut pp) } {
            return None;
        }
        let mut caps = HIDP_CAPS::default();
        let result = if unsafe { HidP_GetCaps(pp, &mut caps) } == HIDP_STATUS_SUCCESS {
            let kinds: [(HIDP_REPORT_TYPE, u16, u16); 2] = [
                (HidP_Feature, caps.NumberFeatureValueCaps, entry.feat_len),
                (HidP_Input, caps.NumberInputValueCaps, entry.in_len),
            ];
            let mut found = None;
            for (rtype, count, report_len) in kinds {
                if count == 0 || report_len == 0 {
                    continue;
                }
                let mut len = count;
                let mut vcaps = vec![HIDP_VALUE_CAPS::default(); usize::from(count)];
                if unsafe { HidP_GetValueCaps(rtype, vcaps.as_mut_ptr(), &mut len, pp) }
                    != HIDP_STATUS_SUCCESS
                {
                    continue;
                }
                for vc in &vcaps[..usize::from(len)] {
                    let usage = unsafe { vc.Anonymous.NotRange.Usage };
                    if vc.IsRange || !is_standard_battery_usage(vc.UsagePage, usage) {
                        continue;
                    }
                    let mut buf = vec![0u8; usize::from(report_len)];
                    buf[0] = vc.ReportID;
                    let ok = unsafe {
                        if rtype == HidP_Feature {
                            HidD_GetFeature(wh, buf.as_mut_ptr().cast(), buf.len() as u32)
                        } else {
                            HidD_GetInputReport(wh, buf.as_mut_ptr().cast(), buf.len() as u32)
                        }
                    };
                    if !ok {
                        continue;
                    }
                    let mut raw = 0u32;
                    let status = unsafe {
                        HidP_GetUsageValue(
                            rtype,
                            vc.UsagePage,
                            Some(vc.LinkCollection),
                            usage,
                            &mut raw,
                            pp,
                            &buf,
                        )
                    };
                    if status == HIDP_STATUS_SUCCESS {
                        if let Some(pct) = scale_hid_battery(raw, vc.LogicalMin, vc.LogicalMax) {
                            found = Some(pct);
                            break;
                        }
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            found
        } else {
            None
        };
        unsafe {
            let _ = HidD_FreePreparsedData(pp);
        }
        result
    }

    fn dev_prop_bytes(
        dev_info: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
        dev_data: &SP_DEVINFO_DATA,
        key: &DEVPROPKEY,
    ) -> Option<Vec<u8>> {
        let mut prop_type = DEVPROPTYPE::default();
        let mut needed = 0u32;
        unsafe {
            let _ = SetupDiGetDevicePropertyW(
                dev_info,
                dev_data,
                key,
                &mut prop_type,
                None,
                Some(&mut needed),
                0,
            );
            if needed == 0 || needed > 4096 {
                return None;
            }
            let mut buf = vec![0u8; needed as usize];
            SetupDiGetDevicePropertyW(
                dev_info,
                dev_data,
                key,
                &mut prop_type,
                Some(&mut buf),
                Some(&mut needed),
                0,
            )
            .ok()?;
            buf.truncate(needed as usize);
            Some(buf)
        }
    }

    fn dev_prop_string(
        dev_info: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
        dev_data: &SP_DEVINFO_DATA,
        key: &DEVPROPKEY,
    ) -> Option<String> {
        let bytes = dev_prop_bytes(dev_info, dev_data, key)?;
        if bytes.len() < 2 {
            return None;
        }
        let u16s: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
        let s = String::from_utf16_lossy(&u16s[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    fn present_mouse_containers() -> HashSet<[u8; 16]> {
        let mut set = HashSet::new();
        let Ok(info) =
            (unsafe { SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_MOUSE), None, None, DIGCF_PRESENT) })
        else {
            return set;
        };
        let mut idx = 0u32;
        loop {
            let mut data = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if unsafe { SetupDiEnumDeviceInfo(info, idx, &mut data) }.is_err() {
                break;
            }
            idx += 1;
            if let Some(bytes) = dev_prop_bytes(info, &data, &DEVPKEY_Device_ContainerId) {
                if let Ok(arr) = <[u8; 16]>::try_from(bytes.as_slice()) {
                    set.insert(arr);
                }
            }
        }
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(info);
        }
        set
    }

    /// Reads battery of any currently connected Bluetooth / BLE mouse reported by Windows.
    fn read_bluetooth_mouse() -> Option<(String, u8)> {
        let mouse_cids = present_mouse_containers();
        if mouse_cids.is_empty() {
            return None;
        }
        let Ok(info) = (unsafe {
            SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_BLUETOOTH), None, None, DIGCF_PRESENT)
        }) else {
            return None;
        };
        let mut found = None;
        let mut idx = 0u32;
        loop {
            let mut data = SP_DEVINFO_DATA {
                cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            if unsafe { SetupDiEnumDeviceInfo(info, idx, &mut data) }.is_err() {
                break;
            }
            idx += 1;
            let connected = dev_prop_bytes(info, &data, &DEVPKEY_DEVICE_IS_CONNECTED)
                .and_then(|b| b.first().copied())
                .is_some_and(|v| v != 0);
            if !connected {
                continue;
            }
            let Some(cid_bytes) = dev_prop_bytes(info, &data, &DEVPKEY_Device_ContainerId) else {
                continue;
            };
            let Ok(cid) = <[u8; 16]>::try_from(cid_bytes.as_slice()) else {
                continue;
            };
            if !mouse_cids.contains(&cid) {
                continue;
            }
            if let Some(cat) = dev_prop_string(info, &data, &DEVPKEY_DeviceContainer_Category) {
                let low = cat.to_ascii_lowercase();
                if low.contains("keyboard") || low.contains("audio") || low.contains("phone") {
                    continue;
                }
            }
            let Some(pct) = dev_prop_bytes(info, &data, &DEVPKEY_BLUETOOTH_BATTERY)
                .and_then(|b| b.first().copied())
                .filter(|&v| v <= 100)
            else {
                continue;
            };
            let name = dev_prop_string(info, &data, &DEVPKEY_Device_FriendlyName)
                .unwrap_or_else(|| "蓝牙鼠标".to_string());
            found = Some((name, pct));
            break;
        }
        unsafe {
            let _ = SetupDiDestroyDeviceInfoList(info);
        }
        found
    }

    impl Monitor {
        /// Scans connected keyboards and mice unless polled less than `min_age` ago.
        pub fn poll(&self, min_age: Duration) {
            let mut last = self.last_poll.lock().unwrap();
            if last.is_some_and(|t| t.elapsed() < min_age) {
                return;
            }
            let entries = scan_hid();
            let now = crate::updater::now_ms();
            let has_path = |id: &str| entries.iter().any(|e| e.path_lower.contains(id));

            // 1. Keyboard (DAREU A87 Pro)
            let keyboard = if has_path(KEYBOARD_CABLE) {
                Link::Wired
            } else if has_path(KEYBOARD_RECEIVER) {
                Link::Wireless
            } else {
                Link::Absent
            };
            self.observe(Kind::Keyboard, KEYBOARD, keyboard, None, now);

            // 2. Mouse (multi-protocol priority: active live mouse > asleep receiver > absent)
            let rapoo_chan = find_rapoo_channel(&entries);
            let rapoo_state = if let Some(chan) = &rapoo_chan {
                let first_seen = {
                    let mut fs = self.rapoo_first_seen.lock().unwrap();
                    match &*fs {
                        Some((p, t)) if p == &chan.path_lower => *t,
                        _ => {
                            let t = Instant::now();
                            *fs = Some((chan.path_lower.clone(), t));
                            t
                        }
                    }
                };
                let live = self.rapoo_live.lock().unwrap().clone();
                match live {
                    Some(l) if l.path == chan.path_lower && l.seen_at.elapsed() < RAPOO_IDLE_TIMEOUT => {
                        let link = if l.wired { Link::Wired } else { Link::Wireless };
                        Some((l.name, link, Some((l.pct, l.charging)), true))
                    }
                    Some(l) if l.path == chan.path_lower => {
                        Some((l.name, Link::Asleep, None, false))
                    }
                    _ => {
                        let name = rapoo_model_name(chan.pid, None, chan.product.as_deref());
                        let wired = rapoo_is_wired(chan.pid);
                        if first_seen.elapsed() < RAPOO_STARTUP_GRACE {
                            let link = if wired { Link::Wired } else { Link::Wireless };
                            Some((name, link, None, true))
                        } else {
                            Some((name, Link::Asleep, None, false))
                        }
                    }
                }
            } else {
                *self.rapoo_first_seen.lock().unwrap() = None;
                *self.rapoo_live.lock().unwrap() = None;
                None
            };

            let compx_state = poll_compx_mouse(&entries);

            if let Some((name, link, level, true)) = rapoo_state {
                self.observe(Kind::Mouse, &name, link, level, now);
            } else if let Some(MouseReading { name, link: Link::Wireless, level }) = compx_state {
                self.observe(Kind::Mouse, &name, Link::Wireless, level, now);
            } else if let Some((name, pct)) = read_bluetooth_mouse() {
                self.observe(Kind::Mouse, &name, Link::Bluetooth, Some((pct, false)), now);
            } else if let Some((name, pct)) = read_standard_hid_mouse(&entries) {
                self.observe(Kind::Mouse, &name, Link::Wireless, Some((pct, false)), now);
            } else if let Some((name, link, level, false)) = rapoo_state {
                self.observe(Kind::Mouse, &name, link, level, now);
            } else if let Some(MouseReading { name, link, level }) = compx_state {
                self.observe(Kind::Mouse, &name, link, level, now);
            } else {
                self.mark_absent(Kind::Mouse);
            }
            *last = Some(Instant::now());
        }

        /// Blocks on the keyboard receiver's media key channel until it is unplugged.
        fn listen_to_keyboard(&self) {
            let entries = scan_hid();
            let Some(entry) = entries.iter().find(|e| {
                e.path_lower.contains(KEYBOARD_RECEIVER)
                    && (e.usage_page, e.usage, e.in_len, e.out_len) == (0x0C, 1, 3, 0)
            }) else {
                return;
            };
            let Some(h) = Handle::open(&entry.path_w, GENERIC_READ, 0) else {
                return;
            };
            loop {
                let mut buf = [0u8; 3];
                let mut read = 0u32;
                if unsafe { ReadFile(h.0, buf.as_mut_ptr(), 3, &mut read, null_mut()) } == 0 {
                    return;
                }
                if let Some(pct) = keyboard_pct(&buf[..read as usize]) {
                    let now = crate::updater::now_ms();
                    self.observe(Kind::Keyboard, KEYBOARD, Link::Wireless, Some((pct, false)), now);
                }
            }
        }

        /// Passively listens on a Rapoo mouse's vendor status channel (0xFF00:0x0002) with zero writes.
        fn listen_to_rapoo(&self) {
            let entries = scan_hid();
            let Some(entry) = find_rapoo_channel(&entries) else {
                return;
            };
            let Some(h) = Handle::open(&entry.path_w, GENERIC_READ, FILE_FLAG_OVERLAPPED) else {
                return;
            };
            let event = Handle(unsafe { CreateEventW(null(), 1, 0, null()) });
            if event.0 == 0 {
                return;
            }
            let wired = rapoo_is_wired(entry.pid);
            let live_link = if wired { Link::Wired } else { Link::Wireless };
            let mut name = rapoo_model_name(entry.pid, None, entry.product.as_deref());
            let opened_at = Instant::now();
            let mut last_packet: Option<Instant> = None;
            let mut marked_asleep = false;
            let mut idle_ticks = 0u32;

            loop {
                let mut buf = vec![0u8; usize::from(entry.in_len).max(19)];
                let mut read = 0u32;
                let mut ov = Overlapped {
                    internal: 0,
                    internal_high: 0,
                    offset: 0,
                    event: event.0,
                };
                let got = unsafe {
                    let started = ReadFile(
                        h.0,
                        buf.as_mut_ptr(),
                        buf.len() as u32,
                        null_mut(),
                        &mut ov,
                    ) != 0
                        || std::io::Error::last_os_error().raw_os_error()
                            == Some(ERROR_IO_PENDING);
                    if !started {
                        break;
                    }
                    let waited = WaitForSingleObject(event.0, 3_000) == WAIT_OBJECT_0;
                    if !waited {
                        let _ = CancelIoEx(h.0, &mut ov);
                        let _ = GetOverlappedResult(h.0, &mut ov, &mut read, 1);
                        false
                    } else if GetOverlappedResult(h.0, &mut ov, &mut read, 1) == 0 {
                        break;
                    } else {
                        true
                    }
                };
                if got {
                    idle_ticks = 0;
                    let slice = &buf[..(read as usize).min(buf.len())];
                    if let Some((pct, charging, embedded_pid)) =
                        decode_rapoo_report(entry.pid, slice)
                    {
                        name = rapoo_model_name(entry.pid, embedded_pid, entry.product.as_deref());
                        let now_inst = Instant::now();
                        last_packet = Some(now_inst);
                        marked_asleep = false;
                        *self.rapoo_live.lock().unwrap() = Some(RapooLive {
                            path: entry.path_lower.clone(),
                            name: name.clone(),
                            wired,
                            pct,
                            charging,
                            seen_at: now_inst,
                        });
                        let now_ms = crate::updater::now_ms();
                        self.observe(
                            Kind::Mouse,
                            &name,
                            live_link,
                            Some((pct, charging)),
                            now_ms,
                        );
                    }
                } else {
                    idle_ticks = idle_ticks.saturating_add(1);
                    let timed_out = match last_packet {
                        Some(t) => t.elapsed() >= RAPOO_IDLE_TIMEOUT,
                        None => opened_at.elapsed() >= RAPOO_STARTUP_GRACE,
                    };
                    if timed_out && !marked_asleep {
                        marked_asleep = true;
                        let now_ms = crate::updater::now_ms();
                        self.observe(Kind::Mouse, &name, Link::Asleep, None, now_ms);
                    }
                    // Every ~15s while silent, re-check if a wired cable or different Rapoo receiver appeared.
                    if idle_ticks.is_multiple_of(5) {
                        let current = scan_hid();
                        let best = find_rapoo_channel(&current);
                        if best.as_ref().map(|e| e.path_lower.as_str())
                            != Some(entry.path_lower.as_str())
                        {
                            break;
                        }
                    }
                }
            }

            let mut guard = self.rapoo_live.lock().unwrap();
            if guard.as_ref().is_some_and(|l| l.path == entry.path_lower) {
                *guard = None;
            }
        }

        pub fn start(self: &Arc<Self>) {
            let keys = self.clone();
            std::thread::spawn(move || loop {
                keys.listen_to_keyboard();
                std::thread::sleep(Duration::from_secs(5));
            });
            let rapoo = self.clone();
            std::thread::spawn(move || loop {
                rapoo.listen_to_rapoo();
                std::thread::sleep(Duration::from_secs(5));
            });
            let all = self.clone();
            std::thread::spawn(move || loop {
                all.poll(Duration::from_secs(1));
                std::thread::sleep(Duration::from_secs(60));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn keyboard_level_comes_only_from_its_own_codes() {
        assert_eq!(keyboard_pct(&[0x03, 0x38, 0x03]), Some(100));
        assert_eq!(keyboard_pct(&[0x03, 0xe9, 0x00]), None);
        assert_eq!(keyboard_pct(&[0x03, 0x21, 0x02]), None);
        assert_eq!(keyboard_pct(&[0x03, 0x00, 0x00]), None);
        assert_eq!(keyboard_pct(&[0x03, 0xef, 0x02]), None);
        assert_eq!(keyboard_pct(&[0x03, 0x39, 0x03]), None);
        assert_eq!(keyboard_pct(&[0x06, 0x38, 0x03]), None);
        assert_eq!(keyboard_pct(&[0x03, 0x38]), None);
    }

    #[test]
    fn keyboard_scale_is_monotonic_and_empty_below_the_cutoff() {
        let at = |code: u16| keyboard_pct(&[3, code.to_le_bytes()[0], code.to_le_bytes()[1]]).unwrap();
        let all: Vec<u8> = KEYBOARD_CODES.map(at).collect();
        assert!(all.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!((all[0], all[0xDC - 0xB7], all[0xDD - 0xB7]), (0, 0, 2));
        assert_eq!(at(0x239 + 0xEE), 51);
    }

    #[test]
    fn mouse_replies_are_checked_before_use() {
        assert_eq!(mouse_query(4), [8, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x49]);
        let mut r = [8, 4, 0, 0, 0, 2, 0x5a, 0, 0x0f, 0xda, 0, 0, 0, 0, 0, 0, 4];
        assert_eq!(mouse_level(mouse_reply(4, &r).unwrap()), Some((90, false)));
        assert!(mouse_reply(3, &r).is_none(), "answer to another query");
        assert!(mouse_reply(4, &r[..16]).is_none(), "cut short");
        r[6] = 0x5b;
        assert!(mouse_reply(4, &r).is_none(), "damaged");
        assert_eq!(mouse_level(&[0xff, 0]), None, "a sleeping device answers 0xFF, not 255 %");
        let off = [8, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x49];
        assert_eq!(mouse_reply(3, &off).unwrap()[0], 0);
    }

    #[test]
    fn rapoo_nordic_decodes_live_vt3s_v2_and_charging_frames() {
        // Captured live from 24AE:1464 (Rapoo VT3S V2) at 85 % on battery.
        let live = [
            0x07u8, 0x20, 0x00, 0x12, 0x0C, 0x12, 0x0C, 0x01, 0x55, 0x00, 0x03, 0x01, 0x00, 0x64,
            0x46, 0x01, 0x02, 0x02, 0xC1,
        ];
        assert_eq!(decode_rapoo_report(0x1464, &live), Some((85, false, Some(0x4664))));
        // State 0 is also discharging on some Nordic models; 2 and 3 mean charging.
        let mut s0 = live;
        s0[7] = 0;
        assert_eq!(decode_rapoo_nordic(0x1421, &s0), Some((85, false)));
        let mut chg = live;
        chg[7] = 2;
        chg[8] = 100;
        assert_eq!(decode_rapoo_nordic(0x1464, &chg), Some((100, true)));
        chg[7] = 3;
        assert_eq!(decode_rapoo_nordic(0x1464, &chg), Some((100, true)));
        // VT7 rejects startup placeholder 1 % while other Nordic models allow 1 %.
        assert_eq!(decode_rapoo_nordic(0x1413, &[7, 0x20, 0, 0, 0, 0, 0, 1, 1]), None);
        assert_eq!(decode_rapoo_nordic(0x1413, &[7, 0x20, 0, 0, 0, 0, 0, 2, 64]), Some((64, true)));
        assert_eq!(decode_rapoo_nordic(0x1464, &[7, 0x20, 0, 0, 0, 0, 0, 1, 1]), Some((1, false)));
        // Invalid values rejected.
        assert_eq!(decode_rapoo_nordic(0x1464, &[7, 0x20, 0, 0, 0, 0, 0, 4, 80]), None);
        assert_eq!(decode_rapoo_nordic(0x1464, &[7, 0x20, 0, 0, 0, 0, 0, 1, 0]), None);
        assert_eq!(decode_rapoo_nordic(0x1464, &[7, 0x20, 0, 0, 0, 0, 0, 1, 101]), None);
        assert_eq!(decode_rapoo_nordic(0x1464, &[7, 0x23, 0, 0, 0, 0, 0, 1, 80]), None);
        assert_eq!(decode_rapoo_nordic(0x1464, &[6, 0x20, 0, 0, 0, 0, 0, 1, 80]), None);
    }

    #[test]
    fn rapoo_legacy_decodes_bb_b0_frames_and_rejects_bad_frames() {
        assert_eq!(
            decode_rapoo_report(0x185A, &[0xBB, 0xB0, 0x42, 0x40, 0x06, 0x01, 0x5F]),
            Some((95, false, None))
        );
        assert_eq!(
            decode_rapoo_legacy(&[0xBB, 0xB0, 0x42, 0x40, 0x06, 0x02, 0x5F]),
            Some((95, true))
        );
        assert_eq!(decode_rapoo_legacy(&[0xBB, 0xB0, 0x42, 0x40, 0x06, 0x01]), None);
        assert_eq!(decode_rapoo_legacy(&[0xBB, 0xB0, 0x42, 0x40, 0x06, 0x01, 0]), None);
        assert_eq!(decode_rapoo_legacy(&[0xBB, 0xB0, 0x42, 0x40, 0x06, 0x01, 101]), None);
        assert_eq!(decode_rapoo_legacy(&[0xBD, 0x01, 0x00, 0x6E, 0x64, 0x64, 0x00]), None);
    }

    #[test]
    fn rapoo_model_name_prefers_known_pid_then_frame_pid_then_usb_product() {
        assert_eq!(rapoo_model_name(0x1464, None, Some("Rapoo Gaming Device")), "雷柏 VT3S V2");
        assert_eq!(rapoo_model_name(0x4664, None, None), "雷柏 VT3S V2");
        assert_eq!(rapoo_model_name(0x9999, Some(0x4664), Some("Rapoo Gaming Device")), "雷柏 VT3S V2");
        assert_eq!(rapoo_model_name(0x9999, None, Some("Rapoo VT99")), "Rapoo VT99");
        assert_eq!(rapoo_model_name(0x9999, None, Some("Rapoo Gaming Device")), "雷柏鼠标");
        assert!(rapoo_is_wired(0x4664));
        assert!(!rapoo_is_wired(0x1464));
    }

    #[test]
    fn scale_hid_battery_handles_percentage_and_custom_ranges() {
        assert_eq!(scale_hid_battery(85, 0, 100), Some(85));
        assert_eq!(scale_hid_battery(7, 0, 10), Some(70));
        assert_eq!(scale_hid_battery(30, 10, 50), Some(50));
        assert_eq!(scale_hid_battery(101, 0, 100), None);
        assert_eq!(scale_hid_battery(50, 0, 0), Some(50));
        assert_eq!(scale_hid_battery(150, 0, 0), None);
    }

    #[test]
    fn compx_mouse_filter_accepts_safe_mice_and_skips_keyboards() {
        assert!(is_safe_compx_mouse(0xF517, false, None));
        assert!(is_safe_compx_mouse(0xF510, true, Some("Attack Shark X3")));
        assert!(is_safe_compx_mouse(0xF511, true, Some("Darmoshark M3")));
        assert!(!is_safe_compx_mouse(0xFA09, true, Some("RK R65 Keyboard")));
        assert!(!is_safe_compx_mouse(0xFA09, true, Some("RK61")));
        assert!(!is_safe_compx_mouse(0xFA09, false, Some("Unknown Device")));
    }

    fn recorder(known: Vec<Peripheral>) -> (Monitor, Arc<Mutex<Vec<Vec<Peripheral>>>>) {
        let seen: Arc<Mutex<Vec<Vec<Peripheral>>>> = Arc::default();
        let sink = seen.clone();
        let m = Monitor::new(known, Box::new(move |p| sink.lock().unwrap().push(p.to_vec())));
        (m, seen)
    }

    #[test]
    fn last_level_survives_sleep_unplugging_and_restart() {
        let (m, seen) = recorder(Vec::new());
        m.observe(Kind::Mouse, "M", Link::Wireless, Some((90, true)), 1_000);
        m.observe(Kind::Mouse, "M", Link::Asleep, None, 61_000);
        m.observe(Kind::Mouse, "M", Link::Absent, None, 121_000);
        let last = m.snapshot().remove(0);
        assert_eq!((last.pct, last.updated_at_ms), (Some(90), Some(1_000)));
        assert!(!last.charging, "charging is not known while it is away");
        assert_eq!(seen.lock().unwrap().len(), 3);

        let conn = crate::db::open_db(std::path::Path::new(":memory:")).unwrap();
        save(&conn, &m.snapshot()).unwrap();
        assert_eq!(load(&conn), vec![last]);
        assert_eq!(pct_of(&load(&conn), Kind::Mouse), Some(90.0));
        assert_eq!(pct_of(&load(&conn), Kind::Keyboard), None);
    }

    #[test]
    fn switching_to_another_mouse_replaces_name_and_clears_stale_level() {
        let (m, _) = recorder(vec![Peripheral {
            kind: Kind::Mouse,
            name: "EWEADN S9V2".into(),
            link: Link::Absent,
            pct: Some(65),
            charging: false,
            updated_at_ms: Some(1_000),
        }]);
        // Switching to Rapoo VT3S V2 before its first report must NOT carry over EWEADN's 65 %.
        m.observe(Kind::Mouse, "雷柏 VT3S V2", Link::Wireless, None, 2_000);
        let cur = m.snapshot().remove(0);
        assert_eq!(cur.name, "雷柏 VT3S V2");
        assert_eq!(cur.pct, None);
        assert_eq!(cur.updated_at_ms, None);

        // First live report arrives.
        m.observe(Kind::Mouse, "雷柏 VT3S V2", Link::Wireless, Some((85, false)), 5_000);
        let cur = m.snapshot().remove(0);
        assert_eq!((cur.name.as_str(), cur.link, cur.pct), ("雷柏 VT3S V2", Link::Wireless, Some(85)));

        // Unplugging preserves the new mouse's name and reading.
        m.mark_absent(Kind::Mouse);
        let cur = m.snapshot().remove(0);
        assert_eq!((cur.name.as_str(), cur.link, cur.pct), ("雷柏 VT3S V2", Link::Absent, Some(85)));
    }

    #[test]
    fn devices_never_seen_get_no_entry_and_the_keyboard_comes_first() {
        let (m, seen) = recorder(Vec::new());
        m.observe(Kind::Keyboard, "K", Link::Absent, None, 1);
        assert!(m.snapshot().is_empty() && seen.lock().unwrap().is_empty());
        m.observe(Kind::Mouse, "M", Link::Asleep, None, 2);
        m.observe(Kind::Keyboard, "K", Link::Wireless, None, 3);
        let kinds: Vec<Kind> = m.snapshot().iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [Kind::Keyboard, Kind::Mouse]);
    }

    #[test]
    fn repeated_readings_do_not_write_every_time_but_keep_the_time_fresh() {
        let (m, seen) = recorder(Vec::new());
        for i in 0..360 {
            m.observe(Kind::Keyboard, "K", Link::Wireless, Some((80, false)), i * 10_000);
        }
        let writes = seen.lock().unwrap().len();
        assert!((6..=7).contains(&writes), "{writes} writes");
        assert_eq!(m.snapshot()[0].updated_at_ms, Some(3_590_000));
        let kept = seen.lock().unwrap().last().unwrap()[0].updated_at_ms.unwrap();
        assert!(3_590_000 - kept < RESAVE_MS);
        m.observe(Kind::Keyboard, "K", Link::Wireless, None, 3_595_000);
        assert_eq!(seen.lock().unwrap().len(), writes);
        m.observe(Kind::Keyboard, "K", Link::Wireless, Some((79, false)), 3_596_000);
        assert_eq!(seen.lock().unwrap().len(), writes + 1);
    }

    #[test]
    fn state_uses_the_words_the_ui_checks_for() {
        let json = serde_json::to_string(&Peripheral::new(Kind::Keyboard, "K")).unwrap();
        assert!(json.contains(r#""kind":"keyboard""#) && json.contains(r#""link":"absent""#));
        let bt = serde_json::to_string(&Link::Bluetooth).unwrap();
        assert_eq!(bt, r#""bluetooth""#);
    }
}
