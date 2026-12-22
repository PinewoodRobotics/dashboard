use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use once_cell::race::OnceBox;
use serde::{Deserialize, Serialize};
#[cfg(feature = "ts")]
use ts_rs::TS;

pub const LEDS: usize = 24;

/// The LED table. Millimetres in the device frame: origin at the ring centre on the base top,
/// +x the driver's right, +y away from the driver, +z up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Layout {
    pub id: String,
    pub leds: Vec<Led>,
    /// The grip strip as a closed loop, anticlockwise from above.
    pub grip_loop: Vec<u8>,
    /// Clockwise from above.
    pub ring_loop: Vec<u8>,
    /// `mirror[i]` is the light opposite `i` when left and right are swapped.
    pub mirror: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(TS))]
pub struct Led {
    pub index: u8,
    pub part: LedPart,
    pub mm: [f64; 3],
    /// Ring and strip: degrees clockwise from above, 0 = away from the driver, evenly spaced.
    pub bearing: Option<f64>,
    /// Keys: `B1` to `B8`.
    pub button: Option<String>,
    /// False: the place is inferred, not seen lit.
    pub observed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(TS))]
pub enum LedPart {
    Grip,
    Ring,
    LeftKeys,
    RightKeys,
}

pub fn layout() -> &'static Layout {
    static LAYOUT: OnceBox<Layout> = OnceBox::new();
    LAYOUT.get_or_init(|| {
        let layout: Layout = serde_json::from_str(include_str!("../data/layout.json"))
            .expect("data/layout.json is checked by the tests");
        Box::new(layout)
    })
}
