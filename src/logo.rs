//! The NX2 Station mark, drawn by code at any size: a station mast
//! sending waves to both sides, on a rounded badge. The same drawing gives
//! the window icon and the two notification-area icons, so nothing has
//! to be shipped or decoded as an image.
//!
//! While the services run the waves are lit in the interface's green;
//! stopped, the mark turns gray and the waves fade to a trace, so the
//! state reads from the shape as well as from the colour.

/// One picture: `size` × `size` straight-alpha RGBA bytes.
pub struct Picture {
    pub rgba: Vec<u8>,
    pub size: u32,
}

/// The mark at `size` pixels, lit (`running`) or at rest.
pub fn render(size: u32, running: bool) -> Picture {
    // Supersampled 4×4: smooth edges down to the 16 px tray size.
    const SUB: u32 = 4;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0_f32; 4];
            for sy in 0..SUB {
                for sx in 0..SUB {
                    // Sample position in the unit square.
                    let u = (x as f32 + (sx as f32 + 0.5) / SUB as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / SUB as f32) / size as f32;
                    let [r, g, b, a] = sample(u, v, running);
                    // Accumulate premultiplied, so edges do not darken.
                    sum[0] += r * a;
                    sum[1] += g * a;
                    sum[2] += b * a;
                    sum[3] += a;
                }
            }
            let samples = (SUB * SUB) as f32;
            let alpha = sum[3] / samples;
            for channel in &sum[..3] {
                let value = if alpha > 0.0 {
                    channel / samples / alpha
                } else {
                    0.0
                };
                rgba.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            rgba.push((alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    Picture { rgba, size }
}

/// The colour of the mark at one point of the unit square.
fn sample(u: f32, v: f32, running: bool) -> [f32; 4] {
    let rgb = |r: u8, g: u8, b: u8| {
        [
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
        ]
    };
    let (badge, mark, trace) = if running {
        (rgb(0x0E, 0x2A, 0x22), rgb(0x48, 0xD3, 0xA8), None)
    } else {
        // At rest the arcs stay as a faint trace of where the signal
        // would be.
        (
            rgb(0x2A, 0x2A, 0x2A),
            rgb(0xA8, 0xA8, 0xA8),
            Some(rgb(0x4A, 0x4A, 0x4A)),
        )
    };
    // Centre the square on the origin, one unit from centre to edge.
    let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
    // The badge: a rounded square filling the picture.
    let (half, radius) = (0.94_f32, 0.30_f32);
    let (dx, dy) = (
        (x.abs() - (half - radius)).max(0.0),
        (y.abs() - (half - radius)).max(0.0),
    );
    if (dx * dx + dy * dy).sqrt() > radius {
        return [0.0, 0.0, 0.0, 0.0];
    }
    // The station: a mast standing on two legs, its head sending
    // waves to both sides.
    let (px, py) = (x, y + 0.14);
    let distance = (px * px + py * py).sqrt();
    let leg = |foot_x: f32| {
        // Distance from the point to the segment head → foot.
        let (fx, fy) = (foot_x, 0.84_f32);
        let t = ((px * fx + py * fy) / (fx * fx + fy * fy)).clamp(0.0, 1.0);
        ((px - fx * t).powi(2) + (py - fy * t).powi(2)).sqrt()
    };
    if distance <= 0.17 || leg(-0.30) <= 0.065 || leg(0.30) <= 0.065 {
        return [mark[0], mark[1], mark[2], 1.0];
    }
    // The waves: within 38° of the horizontal, on either side.
    let in_sector = px.abs() >= distance * 38.0_f32.to_radians().cos();
    let on_arc = [0.44_f32, 0.72]
        .iter()
        .any(|ring| (distance - ring).abs() <= 0.075);
    if in_sector && on_arc {
        let colour = trace.unwrap_or(mark);
        return [colour[0], colour[1], colour[2], 1.0];
    }
    [badge[0], badge[1], badge[2], 1.0]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(picture: &Picture, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * picture.size + x) * 4) as usize;
        picture.rgba[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn the_mark_has_transparent_corners_and_a_solid_centre() {
        for size in [16, 32, 256] {
            let picture = render(size, true);
            assert_eq!(picture.rgba.len(), (size * size * 4) as usize);
            assert_eq!(pixel(&picture, 0, 0)[3], 0, "corner at {size}");
            assert_eq!(
                pixel(&picture, size / 2, size / 2)[3],
                255,
                "centre at {size}"
            );
        }
    }

    #[test]
    fn the_two_states_differ_in_shape_not_only_in_colour() {
        let (on, off) = (render(64, true), render(64, false));
        // The mast head is green when lit, gray at rest.
        let head = (32, 27);
        let lit = pixel(&on, head.0, head.1);
        let rest = pixel(&off, head.0, head.1);
        assert!(lit[1] > lit[0] + 60, "lit head is green: {lit:?}");
        assert_eq!(rest[0], rest[1], "resting head is gray: {rest:?}");
        // The outer wave, level with the head: bright when lit, a
        // faint trace at rest.
        let wave = (55, 27);
        assert!(pixel(&on, wave.0, wave.1)[1] > 180);
        assert!(pixel(&off, wave.0, wave.1)[1] < 100);
    }
}
