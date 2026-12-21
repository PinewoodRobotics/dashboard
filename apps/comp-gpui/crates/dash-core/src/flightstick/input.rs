use crate::stick_led::StickControls;

pub const INPUT_LEN: usize = 51;
pub const INPUT_ID: u8 = 0x01;

/// The F2 joystick descriptor as read from a kernel 5 stick (interface 4). Used when a
/// platform cannot read the descriptor, and as the reference layout.
pub const F2_DESCRIPTOR: [u8; 173] = [
    0x05, 0x01, 0x09, 0x04, 0xa1, 0x01, 0x85, 0x01, 0x09, 0x01, 0xa1, 0x00, 0x09, 0x30, 0x15, 0x00,
    0x27, 0xff, 0xff, 0x00, 0x00, 0x35, 0x00, 0x47, 0xff, 0xff, 0x00, 0x00, 0x75, 0x10, 0x95, 0x01,
    0x81, 0x02, 0x09, 0x31, 0x15, 0x00, 0x27, 0xff, 0xff, 0x00, 0x00, 0x47, 0xff, 0xff, 0x00, 0x00,
    0x75, 0x10, 0x95, 0x01, 0x81, 0x02, 0xc0, 0x09, 0x32, 0x09, 0x33, 0x09, 0x34, 0x09, 0x35, 0x09,
    0x36, 0x09, 0x37, 0x15, 0x00, 0x27, 0xff, 0xff, 0x00, 0x00, 0x47, 0xff, 0xff, 0x00, 0x00, 0x75,
    0x10, 0x95, 0x06, 0x81, 0x02, 0x09, 0x39, 0x15, 0x01, 0x25, 0x08, 0x35, 0x00, 0x46, 0x3b, 0x01,
    0x66, 0x14, 0x00, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, 0x45, 0x00, 0x66, 0x00, 0x00, 0x05, 0x09,
    0x19, 0x01, 0x29, 0x20, 0x15, 0x00, 0x25, 0x01, 0x45, 0x01, 0x75, 0x01, 0x95, 0x20, 0x81, 0x02,
    0x06, 0xff, 0x00, 0x09, 0x02, 0x15, 0x00, 0x26, 0xff, 0x00, 0x35, 0x00, 0x46, 0xff, 0x00, 0x75,
    0x08, 0x95, 0x1d, 0x81, 0x02, 0x06, 0xff, 0x00, 0x09, 0x02, 0xa1, 0x02, 0x85, 0x03, 0x09, 0x20,
    0x15, 0x00, 0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x28, 0x91, 0x02, 0xc0, 0xc0,
];

const PAGE_DESKTOP: u16 = 0x01;
const PAGE_BUTTON: u16 = 0x09;
/// X, Y, Z, Rx, Ry, Rz, Slider, Dial: the order of `StickControls::axes`.
const AXIS_USAGES: [u16; 8] = [0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37];
const HAT_USAGE: u16 = 0x39;

/// One variable input field of report 1, its bit offset counted after the report ID byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub page: u16,
    pub usage: u16,
    pub bit: u32,
    pub size: u32,
    pub min: i32,
    pub max: i32,
}

impl Field {
    fn raw(&self, data: &[u8]) -> Option<u32> {
        if self.size == 0 || self.size > 32 {
            return None;
        }
        let mut v = 0u64;
        for n in 0..self.size {
            let bit = self.bit + n;
            let byte = *data.get((bit / 8) as usize)?;
            v |= u64::from((byte >> (bit % 8)) & 1) << n;
        }
        Some(v as u32)
    }

    fn value(&self, data: &[u8]) -> Option<i64> {
        let raw = self.raw(data)?;
        Some(
            if self.min < 0 && self.size < 32 && raw >> (self.size - 1) & 1 == 1 {
                i64::from(raw) - (1i64 << self.size)
            } else {
                i64::from(raw)
            },
        )
    }

    /// -1 to 1 across the logical range, as WPILib scales HID axes.
    fn axis(&self, data: &[u8]) -> Option<f32> {
        let v = self.value(data)?;
        let span = i64::from(self.max) - i64::from(self.min);
        if span <= 0 {
            return None;
        }
        let t = (v - i64::from(self.min)) as f64 / span as f64;
        Some(((2.0 * t - 1.0) as f32).clamp(-1.0, 1.0))
    }
}

/// The input fields of report 1 from a report descriptor. Only what the stick uses is understood:
/// short items, variable inputs, usages, usage ranges and the globals that size them.
pub fn input_fields(descriptor: &[u8], report_id: u8) -> Vec<Field> {
    #[derive(Clone, Copy, Default)]
    struct Globals {
        page: u16,
        min: i32,
        max: i32,
        size: u32,
        count: u32,
        id: u8,
    }
    let mut g = Globals::default();
    let mut stack: Vec<Globals> = Vec::new();
    let mut usages: Vec<(u16, u16)> = Vec::new();
    let mut range: (Option<u32>, Option<u32>) = (None, None);
    let mut bits: std::collections::HashMap<u8, u32> = Default::default();
    let mut out = Vec::new();
    let mut i = 0;
    while i < descriptor.len() {
        let prefix = descriptor[i];
        if prefix == 0xFE {
            let len = descriptor.get(i + 1).copied().unwrap_or(0) as usize;
            i += 3 + len;
            continue;
        }
        let size = [0, 1, 2, 4][usize::from(prefix & 3)];
        let Some(bytes) = descriptor.get(i + 1..i + 1 + size) else {
            break;
        };
        let unsigned = bytes
            .iter()
            .rev()
            .fold(0u32, |acc, &b| (acc << 8) | u32::from(b));
        let signed = match size {
            1 => i32::from(bytes[0] as i8),
            2 => i32::from(i16::from_le_bytes([bytes[0], bytes[1]])),
            4 => unsigned as i32,
            _ => 0,
        };
        let usage = |v: u32, page: u16| -> (u16, u16) {
            if size == 4 {
                ((v >> 16) as u16, v as u16)
            } else {
                (page, v as u16)
            }
        };
        match (prefix >> 2) & 3 {
            0 => {
                let tag = prefix >> 4;
                if tag == 0x8 {
                    let at = bits.entry(g.id).or_insert(0);
                    let variable = unsigned & 0x02 != 0;
                    let constant = unsigned & 0x01 != 0;
                    let mut list = usages.clone();
                    if let (Some(lo), Some(hi)) = range {
                        for u in lo..=hi.min(lo + 255) {
                            list.push(usage(u, g.page));
                        }
                    }
                    for n in 0..g.count {
                        if g.id == report_id && variable && !constant {
                            let (page, usage) = list
                                .get(n as usize)
                                .or(list.last())
                                .copied()
                                .unwrap_or((g.page, 0));
                            out.push(Field {
                                page,
                                usage,
                                bit: *at + n * g.size,
                                size: g.size,
                                min: g.min,
                                max: g.max,
                            });
                        }
                    }
                    *at += g.count * g.size;
                }
                if (0x8..=0xB).contains(&tag) {
                    usages.clear();
                    range = (None, None);
                }
            }
            1 => match prefix >> 4 {
                0x0 => g.page = unsigned as u16,
                0x1 => g.min = signed,
                0x2 => {
                    g.max = if g.min >= 0 && signed < g.min {
                        unsigned as i32
                    } else {
                        signed
                    }
                }
                0x7 => g.size = unsigned,
                0x8 => g.id = unsigned as u8,
                0x9 => g.count = unsigned,
                0xA => stack.push(g),
                0xB => g = stack.pop().unwrap_or(g),
                _ => {}
            },
            2 => match prefix >> 4 {
                0x0 => usages.push(usage(unsigned, g.page)),
                0x1 => {
                    range.0 = Some(if size == 4 {
                        unsigned & 0xFFFF
                    } else {
                        unsigned
                    })
                }
                0x2 => {
                    range.1 = Some(if size == 4 {
                        unsigned & 0xFFFF
                    } else {
                        unsigned
                    })
                }
                _ => {}
            },
            _ => {}
        }
        i += 1 + size;
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputLayout {
    pub axes: [Option<Field>; 8],
    pub hat: Option<Field>,
    pub buttons: Vec<Field>,
}

impl InputLayout {
    pub fn from_descriptor(descriptor: &[u8]) -> InputLayout {
        let fields = input_fields(descriptor, INPUT_ID);
        let find = |page: u16, usage: u16| {
            fields
                .iter()
                .find(|f| f.page == page && f.usage == usage)
                .copied()
        };
        let mut buttons: Vec<Field> = fields
            .iter()
            .filter(|f| f.page == PAGE_BUTTON && f.size == 1 && (1..=32).contains(&f.usage))
            .copied()
            .collect();
        buttons.sort_by_key(|f| f.usage);
        InputLayout {
            axes: AXIS_USAGES.map(|u| find(PAGE_DESKTOP, u)),
            hat: find(PAGE_DESKTOP, HAT_USAGE),
            buttons,
        }
    }

    pub fn f2() -> InputLayout {
        InputLayout::from_descriptor(&F2_DESCRIPTOR)
    }

    pub fn button_count(&self) -> usize {
        self.buttons.len()
    }

    pub fn is_usable(&self) -> bool {
        self.axes.iter().take(3).all(Option::is_some) && !self.buttons.is_empty()
    }

    /// `None` unless `report` is a whole input report 1.
    pub fn decode(&self, report: &[u8]) -> Option<StickControls> {
        if report.len() != INPUT_LEN || report[0] != INPUT_ID {
            return None;
        }
        let data = &report[1..];
        let mut c = StickControls::default();
        for (axis, field) in c.axes.iter_mut().zip(&self.axes) {
            if let Some(v) = field.and_then(|f| f.axis(data)) {
                *axis = v;
            }
        }
        for f in &self.buttons {
            if f.raw(data) == Some(1) {
                c.buttons |= 1 << (f.usage - 1);
            }
        }
        Some(c)
    }

    /// 1 to 8 clockwise from up, `None` centred.
    pub fn hat(&self, report: &[u8]) -> Option<u8> {
        let f = self.hat?;
        let v = f.value(report.get(1..)?)?;
        (i64::from(f.min)..=i64::from(f.max))
            .contains(&v)
            .then_some(v as u8)
    }
}

/// What the descriptor says before anything is sent.
#[derive(Clone, Debug, PartialEq)]
pub enum DescriptorVerdict {
    /// 24 buttons: stock firmware. Never write to it.
    Stock,
    /// 32 buttons: necessary for F2, not sufficient.
    Candidate(Box<InputLayout>),
    Unknown(String),
}

pub fn check_descriptor(descriptor: Option<&[u8]>) -> DescriptorVerdict {
    let Some(d) = descriptor.filter(|d| !d.is_empty()) else {
        return DescriptorVerdict::Unknown("descriptor not readable".into());
    };
    let layout = InputLayout::from_descriptor(d);
    match layout.button_count() {
        24 => DescriptorVerdict::Stock,
        32 if layout.is_usable() => DescriptorVerdict::Candidate(Box::new(layout)),
        n => DescriptorVerdict::Unknown(format!("{n} buttons, {} bytes", d.len())),
    }
}

pub mod page {
    pub const INTERFACE_VERSION: u8 = 1;
    pub const KERNEL_VERSION: u8 = 2;
    pub const FLAGS: u8 = 3;
    pub const FRAMES_ACCEPTED: u8 = 5;
    pub const FRAMES_REJECTED: u8 = 9;
    pub const ACK_TOKEN: u8 = 10;
    pub const ACK_RESULT: u8 = 11;
}

pub const FLAG_LED_OVERRIDE: u8 = 0x04;

const STATUS_PAGE_BYTE: usize = 25;
const STATUS_VALUE_BYTE: usize = 26;
const STATUS_MARKER: u8 = 0x40;

/// The status page an input report carries, as `(page, value)`.
pub fn status_page(report: &[u8]) -> Option<(u8, u8)> {
    if report.len() != INPUT_LEN || report[0] != INPUT_ID {
        return None;
    }
    let page = (report[STATUS_PAGE_BYTE] & 0xFC) >> 2;
    let value = report[STATUS_VALUE_BYTE];
    (page != 0 && value & STATUS_MARKER != 0).then_some((page, value & 0x3F))
}

/// The latest value of every status page, and when any last arrived.
#[derive(Clone, Debug)]
pub struct StatusBoard {
    values: [Option<u8>; 64],
    pub last_at: Option<f64>,
}

impl Default for StatusBoard {
    fn default() -> Self {
        Self {
            values: [None; 64],
            last_at: None,
        }
    }
}

impl StatusBoard {
    pub fn feed(&mut self, now: f64, report: &[u8]) -> bool {
        match status_page(report) {
            Some((page, value)) => {
                self.values[usize::from(page)] = Some(value);
                self.last_at = Some(now);
                true
            }
            None => false,
        }
    }

    pub fn get(&self, page: u8) -> Option<u8> {
        self.values.get(usize::from(page)).copied().flatten()
    }

    pub fn clear(&mut self) {
        *self = StatusBoard::default();
    }
}

/// An input report as a kernel 5 stick sends it at rest, carrying one status page.
#[cfg(test)]
pub(crate) fn report_at_rest(page: u8, value: u8) -> [u8; INPUT_LEN] {
    let mut r = [0u8; INPUT_LEN];
    r[..17].copy_from_slice(&[
        0x01, 0xff, 0x7f, 0xc0, 0x7f, 0xff, 0x7f, 0xff, 0x7f, 0xff, 0x7f, 0x80, 0x76, 0x80, 0x27,
        0xff, 0x7f,
    ]);
    r[25] = page << 2 | 0x03;
    r[26] = STATUS_MARKER | value;
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_f2_descriptor_gives_the_documented_offsets() {
        let l = InputLayout::f2();
        let bytes: Vec<u32> = l.axes.iter().map(|f| f.unwrap().bit / 8 + 1).collect();
        assert_eq!(
            bytes,
            [1, 3, 5, 7, 9, 11, 13, 15],
            "8 axes, 16 bits each, from byte 1"
        );
        assert!(
            l.axes
                .iter()
                .all(|f| f.unwrap().size == 16 && f.unwrap().max == 65535)
        );
        assert_eq!(l.hat.unwrap().bit / 8 + 1, 17);
        assert_eq!(l.button_count(), 32);
        assert_eq!(l.buttons[0].bit / 8 + 1, 18, "buttons in bytes 18 to 21");
        assert_eq!(l.buttons[31].bit, l.buttons[0].bit + 31);
        let fields = input_fields(&F2_DESCRIPTOR, INPUT_ID);
        let end = fields.iter().map(|f| f.bit + f.size).max().unwrap();
        assert_eq!(
            end / 8 + 1,
            INPUT_LEN as u32,
            "29 vendor bytes fill the report"
        );
        assert!(matches!(
            check_descriptor(Some(&F2_DESCRIPTOR)),
            DescriptorVerdict::Candidate(_)
        ));
    }

    #[test]
    fn a_24_button_descriptor_is_stock() {
        let mut stock = F2_DESCRIPTOR.to_vec();
        let at = stock
            .windows(4)
            .position(|w| w == [0x19, 0x01, 0x29, 0x20])
            .unwrap();
        stock[at + 3] = 0x18;
        let count = stock
            .windows(4)
            .position(|w| w == [0x75, 0x01, 0x95, 0x20])
            .unwrap();
        stock[count + 3] = 0x18;
        let vendor = stock.windows(2).position(|w| w == [0x95, 0x1d]).unwrap();
        stock[vendor + 1] = 0x1e;
        assert_eq!(check_descriptor(Some(&stock)), DescriptorVerdict::Stock);
        assert!(matches!(
            check_descriptor(None),
            DescriptorVerdict::Unknown(_)
        ));
        assert!(matches!(
            check_descriptor(Some(&[0x05, 0x01])),
            DescriptorVerdict::Unknown(_)
        ));
    }

    #[test]
    fn a_report_at_rest_reads_centred() {
        let l = InputLayout::f2();
        let r = report_at_rest(1, 4);
        let c = l.decode(&r).unwrap();
        assert!(c.axes[0].abs() < 1e-3 && c.axes[1].abs() < 0.01 && c.axes[2].abs() < 1e-3);
        assert_eq!(c.buttons, 0);
        assert_eq!(l.hat(&r), None);
        assert_eq!(l.decode(&r[..50]), None);
    }

    #[test]
    fn axes_and_buttons_decode_by_their_fields() {
        let l = InputLayout::f2();
        let mut r = report_at_rest(0, 0);
        r[1..3].copy_from_slice(&0u16.to_le_bytes());
        r[3..5].copy_from_slice(&65535u16.to_le_bytes());
        r[17] = 3;
        r[18] = 0b0000_0001;
        r[19] = 0b1000_0000;
        r[21] = 0b1000_0000;
        let c = l.decode(&r).unwrap();
        assert_eq!((c.axes[0], c.axes[1]), (-1.0, 1.0));
        assert!(c.pressed(1) && c.pressed(16) && c.pressed(32));
        assert_eq!(c.buttons.count_ones(), 3);
        assert_eq!(l.hat(&r), Some(3));
    }

    #[test]
    fn status_pages_need_the_marker() {
        assert_eq!(status_page(&report_at_rest(1, 4)), Some((1, 4)));
        let mut r = report_at_rest(10, 5);
        assert_eq!(status_page(&r), Some((10, 5)));
        r[26] &= !STATUS_MARKER;
        assert_eq!(status_page(&r), None);
        assert_eq!(status_page(&report_at_rest(0, 3)), None, "page 0 is none");
        assert_eq!(status_page(&[0x01; 20]), None);
        let mut b = StatusBoard::default();
        assert!(b.feed(1.0, &report_at_rest(3, 8)));
        assert_eq!((b.get(3), b.get(1), b.last_at), (Some(8), None, Some(1.0)));
    }
}
