//! The three looks: surface colours, how bright the room is, and how the pictures are graded.

use crate::scene::mat::*;
use crate::scene::room::Look;

pub struct Palette {
    /// Linear colour, then how strongly the wood grain shows.
    pub base: [[f32; 4]; COUNT],
    /// Daylight colour on the walls, then how much of it replaces the evening light.
    pub day: [f32; 4],
    /// Colour factor for the console picture, then a power that opens up its shadows.
    pub desk: [f32; 4],
    pub hall: [f32; 4],
    /// Strength of the light on the monitors: soft lamp above, then fill from the room.
    pub key: [f32; 3],
    pub fill: [f32; 3],
}

pub fn palette(look: Look) -> Palette {
    let mut base = [[0.02, 0.02, 0.02, 0.0]; COUNT];
    let mut c = |m: u8, r: f32, g: f32, b: f32, grain: f32| base[m as usize] = [r, g, b, grain];
    c(WOOD, 0.132, 0.0580, 0.0212, 0.6);
    c(PERF, 0.158, 0.0700, 0.0246, 0.35);
    c(BAND, 0.0350, 0.0325, 0.0280, 0.0);
    c(BAND_PERF, 0.0385, 0.0357, 0.0308, 0.0);
    c(JOINT, 0.0050, 0.0036, 0.0026, 0.0);
    c(CEIL, 0.132, 0.0580, 0.0210, 0.6);
    c(CEIL_PERF, 0.170, 0.0725, 0.0252, 0.35);
    c(TIMBER, 0.086, 0.0320, 0.0130, 0.9);
    c(LINING, 0.0050, 0.0040, 0.0032, 0.0);
    c(SLOT, 0.0024, 0.0027, 0.0029, 0.0);
    c(FLOOR, 0.0120, 0.0070, 0.0042, 0.8);
    c(STEEL, 0.0022, 0.0022, 0.0023, 0.0);
    c(DESK_BODY, 0.0400, 0.0175, 0.0075, 0.9);

    c(SLAB, 0.0375, 0.0372, 0.0345, 0.0);
    c(WALNUT, 0.112, 0.0475, 0.0262, 0.6);
    c(GAP, 0.0040, 0.0038, 0.0036, 0.0);
    c(FLANGE, 0.0600, 0.0590, 0.0560, 0.0);
    c(ROLL, 0.0190, 0.0185, 0.0180, 0.0);
    c(CONE, 0.0830, 0.0770, 0.0720, 0.0);
    c(CAP, 0.0480, 0.0455, 0.0425, 0.0);
    c(GUIDE, 0.0950, 0.0895, 0.0840, 0.0);
    c(DOME, 0.0260, 0.0255, 0.0240, 0.0);
    c(RIM, 0.0700, 0.0690, 0.0660, 0.0);
    c(SCREW, 0.0030, 0.0030, 0.0030, 0.0);

    let mut p = Palette {
        base,
        day: [0.0; 4],
        desk: [1.0, 1.0, 1.0, 1.0],
        hall: [1.0, 1.0, 1.0, 1.0],
        key: [0.62, 0.60, 0.56],
        fill: [0.46, 0.44, 0.40],
    };
    let mut c = |m: u8, r: f32, g: f32, b: f32| {
        for (k, v) in [r, g, b].into_iter().enumerate() {
            p.base[m as usize][k] = v;
        }
    };
    match look {
        Look::Graphite => {}
        Look::Green => {
            for m in [BAND, BAND_PERF] {
                c(m, 0.0150, 0.0400, 0.0300);
            }
            c(SLAB, 0.0210, 0.0480, 0.0375);
            c(FLANGE, 0.0190, 0.0430, 0.0340);
            c(GUIDE, 0.0220, 0.0490, 0.0385);
            c(SLOT, 0.0016, 0.0034, 0.0028);
            p.desk = [0.82, 1.02, 0.92, 1.0];
        }
        Look::Paper => {
            for m in [WOOD, PERF, CEIL, CEIL_PERF] {
                c(m, 0.560, 0.290, 0.115);
            }
            for m in [BAND, BAND_PERF] {
                c(m, 0.330, 0.300, 0.250);
            }
            c(JOINT, 0.0600, 0.0300, 0.0130);
            c(TIMBER, 0.430, 0.205, 0.080);
            c(LINING, 0.0420, 0.0400, 0.0340);
            c(SLOT, 0.0500, 0.0460, 0.0390);
            c(FLOOR, 0.170, 0.110, 0.0650);
            c(STEEL, 0.0110, 0.0110, 0.0115);
            c(DESK_BODY, 0.300, 0.140, 0.0540);
            c(WALNUT, 0.250, 0.098, 0.0370);
            for m in [WOOD, PERF, CEIL, CEIL_PERF] {
                p.base[m as usize][3] = 0.4;
            }
            p.day = [0.92, 0.92, 0.90, 0.88];
            p.desk = [1.55, 1.50, 1.42, 0.66];
            p.hall = [1.75, 1.62, 1.40, 0.86];
            p.key = [1.05, 1.05, 1.03];
            p.fill = [0.80, 0.78, 0.74];
        }
    }
    p
}
