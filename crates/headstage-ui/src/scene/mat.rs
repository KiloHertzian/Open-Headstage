//! Material numbers. `looks.rs` gives each one a colour; the shaders decide what to do with it.

/// Solid wood, and wood with holes.
pub const WOOD: u8 = 0;
pub const PERF: u8 = 1;
/// The dark band along the lower walls, solid and with holes.
pub const BAND: u8 = 2;
pub const BAND_PERF: u8 = 3;
/// Dark joints between panels.
pub const JOINT: u8 = 4;
/// Ceiling, solid and with holes. Turns to dark fabric as the room gets softer.
pub const CEIL: u8 = 5;
pub const CEIL_PERF: u8 = 6;
/// Window timber, the dark lining behind it and the slot above it.
pub const TIMBER: u8 = 7;
pub const LINING: u8 = 8;
pub const SLOT: u8 = 9;
/// The recording hall behind the glass.
pub const HALL: u8 = 10;
pub const FLOOR: u8 = 11;
/// Black painted steel: stands, trays and rails.
pub const STEEL: u8 = 12;
/// Console: the photographed face, and the dark body under it.
pub const DESK: u8 = 13;
pub const DESK_BODY: u8 = 14;

pub const SLAB: u8 = 16;
pub const WALNUT: u8 = 17;
pub const GAP: u8 = 18;
pub const FLANGE: u8 = 19;
pub const ROLL: u8 = 20;
pub const CONE: u8 = 21;
pub const CAP: u8 = 22;
pub const GUIDE: u8 = 23;
pub const DOME: u8 = 24;
/// Bright ring round a woofer, and the screws that hold it.
pub const RIM: u8 = 25;
pub const SCREW: u8 = 26;

pub const COUNT: usize = 32;
