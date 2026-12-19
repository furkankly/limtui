//! Limrun's device frames around the picture, as its console draws them. The
//! frames and where the screen sits in each are @limrun/ui's (MIT), taken out
//! by scripts/extract-frames.ts into assets/frames and built in here.
//!
//! A frame is laid out once for each size it is shown at: the device without
//! its picture, and, row by row, where the picture shows through. Each
//! picture is then copied in, and only the pixels at an edge are blended.

use std::sync::OnceLock;

use image::{ImageFormat, imageops::FilterType};
use serde_json::Value;

use crate::lim::Kind;

/// A rectangle in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A frame, and how a picture sits in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub file: String,
    /// The iPhone's frame is the phone's body, under the picture. The others
    /// go over it, their opening clear.
    under: bool,
    fit: Fit,
}

#[derive(Clone, Debug, PartialEq)]
enum Fit {
    /// The screen's share of the frame, upright and on its side, and its
    /// corners' rounding as a share of the frame's width.
    Phone {
        radius: f64,
        portrait: Side,
        landscape: Side,
    },
    /// The opening in a monitor or laptop, as shares of the frame. Under a
    /// notch the picture starts at the opening's top.
    Desktop {
        left: f64,
        top: f64,
        width: f64,
        height: f64,
        notch: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Side {
    width: Option<f64>,
    height: Option<f64>,
}

fn frames() -> &'static Value {
    static FRAMES: OnceLock<Value> = OnceLock::new();
    FRAMES.get_or_init(|| {
        serde_json::from_str(include_str!("../assets/frames/frames.json")).unwrap_or(Value::Null)
    })
}

fn image_of(file: &str) -> Option<&'static [u8]> {
    Some(match file {
        "ios.webp" => include_bytes!("../assets/frames/ios.webp"),
        "ios-landscape.webp" => include_bytes!("../assets/frames/ios-landscape.webp"),
        "iphone-se.webp" => include_bytes!("../assets/frames/iphone-se.webp"),
        "iphone-se-landscape.webp" => include_bytes!("../assets/frames/iphone-se-landscape.webp"),
        "android.webp" => include_bytes!("../assets/frames/android.webp"),
        "android-landscape.webp" => include_bytes!("../assets/frames/android-landscape.webp"),
        "android-tablet.webp" => include_bytes!("../assets/frames/android-tablet.webp"),
        "android-tablet-landscape.webp" => {
            include_bytes!("../assets/frames/android-tablet-landscape.webp")
        }
        "macos.webp" => include_bytes!("../assets/frames/macos.webp"),
        "windows.webp" => include_bytes!("../assets/frames/windows.webp"),
        _ => return None,
    })
}

fn layout(v: &Value) -> Option<Fit> {
    let side = |v: &Value| Side {
        width: v.get("width").and_then(Value::as_f64),
        height: v.get("height").and_then(Value::as_f64),
    };
    Some(Fit::Phone {
        radius: v.get("radius")?.as_f64()?,
        portrait: side(v.get("portrait")?),
        landscape: side(v.get("landscape")?),
    })
}

/// The frame Limrun's console draws for this machine and a picture of this
/// size, if it is one limview has: the iPad's and the Watch's are drawings
/// (SVG), so they stream without one. No kind, the test screen, is taken as
/// an iPhone.
pub fn placement(kind: Option<Kind>, (width, height): (u32, u32)) -> Option<Placement> {
    let f = frames();
    let landscape = width > height;
    let pick = |v: &Value, upright: &str, side: &str| {
        let key = if landscape { side } else { upright };
        v.get(key).and_then(Value::as_str).map(str::to_owned)
    };
    let (file, under, fit) = match kind {
        None | Some(Kind::Iphone) => {
            // As the console tells iPhone models apart: by the screen's shape.
            let ratio = f64::from(width.min(height)) / f64::from(width.max(height).max(1));
            let (model, under) = if ratio < 0.5 {
                (&f["ios"], true)
            } else if ratio < 0.6 {
                (&f["ios"]["models"]["iphone-se"], false)
            } else {
                return None;
            };
            (
                pick(model, "frame", "frameLandscape")?,
                under,
                layout(&model["layout"])?,
            )
        }
        Some(Kind::Android) => {
            let a = &f["android"];
            if (width.max(height), width.min(height)) == (1920, 1200) {
                let file = pick(a, "tabletFrame", "tabletFrameLandscape")?;
                (file, false, layout(&a["tabletLayout"])?)
            } else {
                (
                    pick(a, "frame", "frameLandscape")?,
                    false,
                    layout(&a["layout"])?,
                )
            }
        }
        Some(kind @ (Kind::Macos | Kind::Windows)) => {
            let d = &f[kind.lim()];
            let s = &d["screen"];
            let n = |key: &str| s.get(key).and_then(Value::as_f64);
            let fit = Fit::Desktop {
                left: n("left")?,
                top: n("top")?,
                width: n("width")?,
                height: n("height")?,
                notch: n("notch").unwrap_or(0.0),
            };
            (d.get("frame")?.as_str()?.to_owned(), false, fit)
        }
    };
    image_of(&file)?;
    Some(Placement { file, under, fit })
}

/// Where the picture goes in a frame `frame` pixels big: the screen, the
/// opening behind it, and the rounding of the screen's corners.
fn screen_in(p: &Placement, frame: (f64, f64), picture: (u32, u32)) -> ([f64; 4], [f64; 4], f64) {
    let aspect = f64::from(picture.0) / f64::from(picture.1.max(1));
    match p.fit {
        Fit::Desktop {
            left,
            top,
            width,
            height,
            notch,
        } => {
            let opening = [
                left * frame.0,
                top * frame.1,
                width * frame.0,
                height * frame.1,
            ];
            let w = opening[2].min(opening[3] * aspect);
            let h = w / aspect;
            // Under a notch the picture starts at the top, and the notch
            // covers its menu bar, as on a MacBook.
            let y = if notch > 0.0 {
                opening[1]
            } else {
                opening[1] + (opening[3] - h) / 2.0
            };
            ([opening[0] + (opening[2] - w) / 2.0, y, w, h], opening, 0.0)
        }
        Fit::Phone {
            radius,
            portrait,
            landscape,
        } => {
            let on_side = picture.0 > picture.1;
            let side = if on_side { landscape } else { portrait };
            let (mut w, mut h) = (
                side.width.map_or(0.0, |s| s * frame.0),
                side.height.map_or(0.0, |s| s * frame.1),
            );
            if w > 0.0 && h > 0.0 {
                w = w.min(h * aspect);
                h = w / aspect;
            } else if h > 0.0 {
                w = h * aspect;
            } else {
                h = w / aspect;
            }
            let screen = [(frame.0 - w) / 2.0, (frame.1 - h) / 2.0, w, h];
            let across = if on_side { frame.1 } else { frame.0 };
            (screen, screen, across * radius)
        }
    }
}

/// How much of a pixel lies inside a `width` by `height` rectangle whose
/// corners are rounded by `radius`.
fn cover(x: u32, y: u32, width: u32, height: u32, radius: f64) -> f64 {
    let (w, h) = (f64::from(width), f64::from(height));
    let r = radius.min(w / 2.0).min(h / 2.0);
    if r < 1.0 {
        return 1.0;
    }
    let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
    let cx = px.clamp(r, w - r);
    let cy = py.clamp(r, h - r);
    if cx == px || cy == py {
        return 1.0;
    }
    (r - (px - cx).hypot(py - cy) + 0.5).clamp(0.0, 1.0)
}

/// Where the picture shows through, for one row of the screen: stretches
/// copied whole, and edge pixels with their weight out of 256.
#[derive(Default)]
struct Row {
    spans: Vec<(usize, usize)>,
    edges: Vec<(usize, u32)>,
}

/// What a picture of one size looks like on screen: the device's size, and
/// where its screen is in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub device: (u32, u32),
    pub screen: Rect,
}

struct Laid {
    key: ((u32, u32), (u32, u32)),
    look: Look,
    /// The device without its picture.
    base: Vec<u8>,
    rows: Vec<Row>,
}

/// A frame decoded once, and laid out once for each size it is shown at.
pub struct Framer {
    placement: Option<Placement>,
    natural: Option<image::RgbaImage>,
    laid: Option<Laid>,
}

impl Framer {
    pub fn new(placement: Option<Placement>) -> Self {
        let natural = placement
            .as_ref()
            .and_then(|p| image_of(&p.file))
            .and_then(|bytes| image::load_from_memory_with_format(bytes, ImageFormat::WebP).ok())
            .map(|i| i.to_rgba8());
        let placement = placement.filter(|_| natural.is_some());
        Self {
            placement,
            natural,
            laid: None,
        }
    }

    pub fn placement(&self) -> Option<&Placement> {
        self.placement.as_ref()
    }

    /// The frame's own size: the shape the device is drawn in.
    pub fn shape(&self) -> Option<(u32, u32)> {
        self.natural.as_ref().map(image::RgbaImage::dimensions)
    }

    /// The device as large as fits in `room`, with a picture of the shape of
    /// `picture` on its screen. The screen's sides are even: the video's
    /// colours come in pairs of pixels.
    pub fn look(&mut self, picture: (u32, u32), room: (u32, u32)) -> Look {
        let (Some(placement), Some(natural)) = (&self.placement, &self.natural) else {
            let (width, height) = fitted(picture, room);
            return Look {
                device: (width, height),
                screen: Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
            };
        };
        let device = fitted(natural.dimensions(), room);
        let key = (device, picture);
        if let Some(laid) = self.laid.as_ref().filter(|l| l.key == key) {
            return laid.look;
        }
        let scale = f64::from(device.0) / f64::from(natural.width());
        let (screen, opening, radius) = screen_in(
            placement,
            (f64::from(natural.width()), f64::from(natural.height())),
            picture,
        );
        let to = |v: f64| (v * scale).round().max(0.0) as u32;
        let screen = Rect {
            x: to(screen[0]),
            y: to(screen[1]),
            width: (to(screen[2]) & !1).clamp(2, device.0 & !1),
            height: (to(screen[3]) & !1).clamp(2, device.1 & !1),
        };
        let opening = Rect {
            x: to(opening[0]),
            y: to(opening[1]),
            width: to(opening[2]),
            height: to(opening[3]),
        };
        let frame = image::imageops::resize(natural, device.0, device.1, FilterType::Triangle);
        let frame = frame.as_raw();
        let at = |x: u32, y: u32| ((y * device.0 + x) * 4) as usize;

        // The device without its picture. The others' frames go over black
        // where the screen shows through, and are clear around it.
        let mut base = frame.clone();
        if !placement.under {
            for y in opening.y..(opening.y + opening.height).min(device.1) {
                for x in opening.x..(opening.x + opening.width).min(device.0) {
                    let i = at(x, y);
                    let a = u32::from(frame[i + 3]);
                    for c in 0..3 {
                        base[i + c] = (u32::from(frame[i + c]) * a / 255) as u8;
                    }
                    base[i + 3] = 255;
                }
            }
        }

        // How much of the picture shows at each of its pixels, out of 256.
        let mut rows = Vec::with_capacity(screen.height as usize);
        for y in 0..screen.height {
            let mut row = Row::default();
            let mut start = None;
            for x in 0..=screen.width {
                // The screen's own rounding, whatever the frame does: a frame
                // over the picture is clear outside the phone too, where a
                // square corner would show.
                let rounded =
                    (cover(x, y, screen.width, screen.height, radius * scale) * 256.0) as u32;
                let weight = if x == screen.width {
                    0
                } else if placement.under {
                    rounded
                } else {
                    let (dx, dy) = (screen.x + x, screen.y + y);
                    if dx >= device.0 || dy >= device.1 {
                        0
                    } else {
                        (256 - u32::from(frame[at(dx, dy) + 3]) * 256 / 255).min(rounded)
                    }
                };
                if weight >= 256 {
                    start.get_or_insert(x as usize);
                    continue;
                }
                if let Some(s) = start.take() {
                    row.spans.push((s, x as usize));
                }
                if weight > 0 {
                    row.edges.push((x as usize, weight));
                }
            }
            rows.push(row);
        }
        let look = Look { device, screen };
        self.laid = Some(Laid {
            key,
            look,
            base,
            rows,
        });
        look
    }

    /// The device with `picture` on its screen, as RGBA. `picture` has the
    /// screen's size from the last `look`. Without a frame, the picture.
    pub fn compose(&self, picture: &[u8]) -> Vec<u8> {
        let (Some(laid), Some(placement)) = (&self.laid, &self.placement) else {
            return picture.to_vec();
        };
        let Look { device, screen } = laid.look;
        let mut out = laid.base.clone();
        let width = screen.width as usize;
        for (y, row) in laid.rows.iter().enumerate() {
            let dy = screen.y as usize + y;
            if dy >= device.1 as usize {
                break;
            }
            let into = (dy * device.0 as usize + screen.x as usize) * 4;
            let from = y * width * 4;
            for &(a, b) in &row.spans {
                out[into + a * 4..into + b * 4]
                    .copy_from_slice(&picture[from + a * 4..from + b * 4]);
            }
            for &(x, w) in &row.edges {
                let (o, p) = (into + x * 4, from + x * 4);
                if placement.under {
                    // The screen's rounded corner over the phone's body.
                    for c in 0..4 {
                        let theirs = if c == 3 {
                            255
                        } else {
                            u32::from(picture[p + c])
                        };
                        out[o + c] = ((theirs * w + u32::from(out[o + c]) * (256 - w)) >> 8) as u8;
                    }
                } else {
                    // The frame over black, and the picture through it.
                    for c in 0..3 {
                        let lit = u32::from(out[o + c]) + ((u32::from(picture[p + c]) * w) >> 8);
                        out[o + c] = lit.min(255) as u8;
                    }
                }
            }
        }
        out
    }
}

/// The largest size of `picture`'s shape in `room`, at least 2 by 2.
fn fitted(picture: (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let (w, h) = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
    let scale = (f64::from(room.0) / w).min(f64::from(room.1) / h);
    let even = |n: f64| ((n as u32) & !1).max(2);
    (even(w * scale), even(h * scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(kind: Option<Kind>, size: (u32, u32)) -> Option<String> {
        placement(kind, size).map(|p| p.file)
    }

    #[test]
    fn each_machine_gets_the_consoles_frame_for_its_shape() {
        let f = |kind, size| file(kind, size).unwrap_or_default();
        assert_eq!(f(Some(Kind::Iphone), (1206, 2622)), "ios.webp");
        assert_eq!(f(Some(Kind::Iphone), (2622, 1206)), "ios-landscape.webp");
        assert_eq!(f(Some(Kind::Iphone), (750, 1334)), "iphone-se.webp");
        assert_eq!(f(None, (1206, 2622)), "ios.webp");
        // An iPad's frame is a drawing: none.
        assert_eq!(file(Some(Kind::Iphone), (1668, 2420)), None);
        assert_eq!(f(Some(Kind::Android), (1080, 2400)), "android.webp");
        assert_eq!(
            f(Some(Kind::Android), (1920, 1200)),
            "android-tablet-landscape.webp"
        );
        assert_eq!(f(Some(Kind::Macos), (1920, 1080)), "macos.webp");
        assert_eq!(f(Some(Kind::Windows), (1920, 1080)), "windows.webp");
    }

    #[test]
    fn the_screen_sits_where_the_console_puts_it() {
        let phone = placement(Some(Kind::Iphone), (1170, 2532)).unwrap();
        let (screen, _, radius) = screen_in(&phone, (1308.0, 2710.0), (1170, 2532));
        assert!((screen[3] - 2710.0 * 0.9678).abs() < 0.01);
        assert!((screen[0] - (1308.0 - screen[2]) / 2.0).abs() < 0.01);
        assert!((radius - 1308.0 * 0.15).abs() < 0.01);
        let mac = placement(Some(Kind::Macos), (1920, 1080)).unwrap();
        let (screen, opening, _) = screen_in(&mac, (2095.0, 1477.0), (1920, 1080));
        // Under the notch: the picture starts at the opening's top.
        assert!((screen[1] - opening[1]).abs() < 0.01);
    }

    #[test]
    fn a_rounded_corner_is_clear_and_its_middle_whole() {
        assert_eq!(cover(0, 0, 20, 20, 6.0), 0.0);
        assert_eq!(cover(10, 10, 20, 20, 6.0), 1.0);
        assert_eq!(cover(0, 10, 20, 20, 6.0), 1.0);
        let edge = cover(1, 2, 20, 20, 6.0);
        assert!(edge > 0.0 && edge < 1.0);
    }

    #[test]
    fn a_picture_is_drawn_in_its_frame() {
        for (kind, size) in [
            (Some(Kind::Iphone), (1206, 2622)),
            (Some(Kind::Android), (1080, 2400)),
            (Some(Kind::Windows), (1920, 1080)),
            (Some(Kind::Macos), (1920, 1080)),
        ] {
            let mut framer = Framer::new(placement(kind, size));
            let look = framer.look(size, (700, 700));
            assert!(look.device.0.max(look.device.1) <= 700, "{kind:?}");
            let Rect { width, height, .. } = look.screen;
            assert_eq!((width % 2, height % 2), (0, 0));
            let picture: Vec<u8> = (0..width * height)
                .flat_map(|_| [10, 120, 200, 255])
                .collect();
            let mut picture = picture;
            // A light band across the top, to see the notch and the corners by.
            picture[..(width * height / 12 * 4) as usize].fill(235);
            let device = framer.compose(&picture);
            assert_eq!(device.len(), (look.device.0 * look.device.1 * 4) as usize);
            // The middle of the screen is the picture's.
            let mid = (((look.screen.y + height * 2 / 3) * look.device.0
                + look.screen.x
                + width / 2)
                * 4) as usize;
            assert_eq!(device[mid..mid + 4], [10, 120, 200, 255], "{kind:?}");
            // The frame's corner is not, nor the screen's own corner.
            assert_ne!(device[..4], [10, 120, 200, 255], "{kind:?}");
            let corner = ((look.screen.y * look.device.0 + look.screen.x) * 4) as usize;
            if kind.is_some_and(|k| matches!(k, Kind::Iphone | Kind::Android)) {
                assert!(
                    device[corner..corner + 3] != [235; 3],
                    "{kind:?} shows a square corner"
                );
            }
            // LIMVIEW_FRAME_PREVIEW=<folder> writes each as a PNG to look at.
            if let Some(folder) = std::env::var_os("LIMVIEW_FRAME_PREVIEW") {
                let path = std::path::Path::new(&folder)
                    .join(format!("{}.png", kind.map_or("demo", Kind::lim)));
                let (w, h) = look.device;
                image::save_buffer(path, &device, w, h, image::ExtendedColorType::Rgba8).unwrap();
            }
        }
    }

    #[test]
    fn without_a_frame_the_picture_fills_the_room() {
        let mut framer = Framer::new(None);
        let look = framer.look((1668, 2420), (700, 700));
        assert_eq!(look.screen.width, look.device.0);
        assert_eq!(look.device.1, 700);
    }
}
