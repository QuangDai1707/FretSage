//! A painted guitar head for the tuner. Drawn by code, so there is no picture file to ship.
//!
//! Positions are in drawing units: x from the middle of the neck, y from the top.

use eframe::egui::ColorImage;

pub const HALF_WIDTH: f32 = 200.0;
pub const HEIGHT: f32 = 560.0;
/// Where the strings leave the nut.
pub const NUT_Y: f32 = 484.0;
const POST_X: f32 = 78.0;
const POST_Y: [f32; 3] = [130.0, 225.0, 320.0];
const PIXELS_PER_UNIT: f32 = 2.0;

type Rgba = [f32; 4];

/// The peg's post for a string (0 = high E ... 5 = low E).
pub fn post(string: usize) -> (f32, f32) {
    // Left side, top to bottom: D A E. Right side: G B e.
    if string >= 3 { (-POST_X, POST_Y[string - 3]) } else { (POST_X, POST_Y[2 - string]) }
}

/// The middle of the knob you turn.
pub fn knob(string: usize) -> (f32, f32) {
    let (x, y) = post(string);
    (x.signum() * (half_width(y) + 38.0), y)
}

/// Where a string crosses the nut.
pub fn nut_x(string: usize) -> f32 {
    (2.5 - string as f32) * 16.0
}

/// Half the width of the wood at a height.
fn half_width(y: f32) -> f32 {
    const SHAPE: [(f32, f32); 8] = [
        (30.0, 128.0),
        (70.0, 122.0),
        (130.0, 110.0),
        (320.0, 104.0),
        (370.0, 104.0),
        (440.0, 62.0),
        (480.0, 52.0),
        (560.0, 54.0),
    ];
    let next = SHAPE.iter().position(|p| p.0 > y).unwrap_or(SHAPE.len() - 1).max(1);
    let ((y0, w0), (y1, w1)) = (SHAPE[next - 1], SHAPE[next]);
    let t = ((y - y0) / (y1 - y0)).clamp(0.0, 1.0);
    w0 + (w1 - w0) * t * t * (3.0 - 2.0 * t)
}

/// Distance to the edge of the wood, positive inside.
fn wood_depth(x: f32, y: f32) -> f32 {
    let slope = half_width(y + 1.0) - half_width(y - 1.0);
    let side = (half_width(y) - x.abs()) / (1.0 + slope * slope / 4.0).sqrt();
    let top = y - (42.0 - 20.0 * (x / 96.0 * std::f32::consts::PI).cos());
    side.min(top * 0.85)
}

fn random(x: i32, y: i32) -> f32 {
    let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) as u32;
    let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xffff) as f32 / 65_535.0
}

fn noise(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor() as i32, y.floor() as i32);
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (fx, fy) = (ease(x - x.floor()), ease(y - y.floor()));
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    mix(
        mix(random(ix, iy), random(ix + 1, iy), fx),
        mix(random(ix, iy + 1), random(ix + 1, iy + 1), fx),
        fy,
    )
}

/// Paints a colour over what is there. `cover` is 0 to 1.
fn over(under: &mut Rgba, colour: [f32; 3], cover: f32) {
    let cover = cover.clamp(0.0, 1.0);
    let alpha = cover + under[3] * (1.0 - cover);
    if alpha > 0.0 {
        for i in 0..3 {
            under[i] = (colour[i] * cover + under[i] * under[3] * (1.0 - cover)) / alpha;
        }
    }
    under[3] = alpha;
}

/// Turns a distance in units into smooth edge cover.
fn edge(distance: f32) -> f32 {
    (distance * PIXELS_PER_UNIT + 0.5).clamp(0.0, 1.0)
}

/// Polished metal, as seen on a rounded surface. `nx` and `ny` run from -1 to 1.
fn metal(nx: f32, ny: f32) -> [f32; 3] {
    let up = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
    let light = (-0.4 * nx - 0.65 * ny + 0.64 * up).max(0.0);
    // Chrome mirrors a dark horizon across its middle.
    let horizon = (-((ny - 0.25) * 5.0).powi(2)).exp() * 0.3;
    let v = 0.2 + 0.55 * light + 0.5 * light.powi(14) - horizon;
    [v * 0.97, v, v * 1.05]
}

fn ellipse(x: f32, y: f32, rx: f32, ry: f32) -> (f32, f32, f32) {
    let (nx, ny) = (x / rx, y / ry);
    (nx, ny, (1.0 - (nx * nx + ny * ny).sqrt()) * rx.min(ry))
}

fn wood(x: f32, y: f32, depth: f32) -> [f32; 3] {
    let bend = noise(x * 0.02, y * 0.008) * 5.0;
    let rings = ((x * 0.16 + bend * 2.2).sin() * 0.5 + 0.5) * 0.16;
    let fibre = noise(x * 1.1, y * 0.035) * 0.2 + noise(x * 2.6, y * 0.09) * 0.09;
    // Sunburst: honey in the middle, dark at the edge.
    let burst = (depth / 75.0).clamp(0.0, 1.0).powf(0.8);
    let shade = 0.68 + rings + fibre;
    let mix = |dark: f32, bright: f32| (dark + (bright - dark) * burst) * shade;
    [mix(0.22, 0.86), mix(0.06, 0.40), mix(0.04, 0.11)]
}

fn pixel(x: f32, y: f32) -> Rgba {
    let mut out: Rgba = [0.0; 4];

    // Soft shadow under everything.
    let shadow = wood_depth(x - 3.0, y - 6.0);
    over(&mut out, [0.0; 3], 0.5 * (1.0 + shadow / 14.0).clamp(0.0, 1.0));

    // Pegs sit behind the wood.
    let side = x.signum();
    for py in POST_Y {
        let wide = half_width(py);
        let (ax, dy) = (x.abs(), y - py);
        let shaft = (6.0 - dy.abs()).min(ax - wide + 10.0).min(wide + 22.0 - ax);
        over(&mut out, metal(0.0, dy / 7.0), edge(shaft));
        let collar = (10.0 - dy.abs()).min(ax - wide - 3.0).min(wide + 9.0 - ax);
        over(&mut out, metal(0.0, dy / 11.0), edge(collar));
        let (nx, ny, d) = ellipse(ax - wide - 38.0, dy, 21.0, 29.0);
        over(&mut out, [0.03, 0.03, 0.04], edge(d + 1.2));
        over(&mut out, metal(nx * side, ny), edge(d));
    }

    let depth = wood_depth(x, y);
    if depth > -1.0 {
        over(&mut out, [0.05, 0.03, 0.03], edge(depth));
        over(&mut out, [0.93, 0.87, 0.72], edge(depth - 1.0));
        over(&mut out, [0.08, 0.04, 0.03], edge(depth - 5.0));
        over(&mut out, wood(x, y, depth - 6.5), edge(depth - 6.5));
        // Lacquer shine from the upper left.
        let shine = (-((x * 0.8 + y * 0.45 - 70.0) / 34.0).powi(2)).exp() * 0.1;
        over(&mut out, [1.0, 0.95, 0.85], shine * edge(depth - 6.5));
    }

    // Cover plate above the nut.
    let plate_wide = 17.0 + (y - 400.0) * 0.1;
    let plate = if y < 412.0 {
        18.0 - (x * x + (y - 412.0).powi(2)).sqrt()
    } else {
        (plate_wide - x.abs()).min(472.0 - y)
    };
    over(&mut out, [0.75, 0.72, 0.68], edge(plate) * 0.8);
    over(&mut out, [0.07, 0.07, 0.08], edge(plate - 1.2));
    for sy in [408.0, 462.0] {
        let (nx, ny, d) = ellipse(x, y - sy, 3.2, 3.2);
        over(&mut out, metal(nx, ny), edge(d));
    }

    // Nut, then the fretboard.
    if y > NUT_Y - 2.0 {
        let wide = half_width(y) - x.abs();
        let grain = noise(x * 0.9, y * 0.05) * 0.06;
        over(&mut out, [0.17 + grain, 0.10 + grain * 0.7, 0.07 + grain * 0.5], edge(wide.min(y - NUT_Y)));
        over(&mut out, [0.93, 0.87, 0.72], edge((2.5 - wide).min(wide).min(y - NUT_Y)));
        let fret = 1.8 - (y - 548.0).abs();
        over(&mut out, metal(0.0, (y - 548.0) / 2.0), edge(fret.min(wide)));
    }
    let nut = (6.0 - (y - NUT_Y).abs()).min(half_width(y) + 1.0 - x.abs());
    let bone = 0.96 - (y - NUT_Y + 6.0) * 0.02;
    over(&mut out, [bone, bone * 0.95, bone * 0.84], edge(nut));

    // Washers the posts stand in. The posts themselves are drawn over the strings.
    for py in POST_Y {
        let (nx, ny, d) = ellipse(x.abs() - POST_X, y - py, 15.0, 15.0);
        over(&mut out, [0.0; 3], 0.45 * (1.0 + d / 4.0).clamp(0.0, 1.0));
        over(&mut out, metal(nx * side, ny * 0.8), edge(d));
    }
    out
}

pub fn paint() -> ColorImage {
    let (w, h) = ((HALF_WIDTH * 2.0 * PIXELS_PER_UNIT) as usize, (HEIGHT * PIXELS_PER_UNIT) as usize);
    let mut bytes = Vec::with_capacity(w * h * 4);
    for row in 0..h {
        for column in 0..w {
            let x = (column as f32 + 0.5) / PIXELS_PER_UNIT - HALF_WIDTH;
            let colour = pixel(x, (row as f32 + 0.5) / PIXELS_PER_UNIT);
            bytes.extend(colour.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8));
        }
    }
    ColorImage::from_rgba_unmultiplied([w, h], &bytes)
}
