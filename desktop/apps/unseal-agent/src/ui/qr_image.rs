//! Draws the pairing QR code. `setup.slint` puts the logo on its centre.
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// Width of the logo's dark tile relative to the whole code. The tile is 824/1024 of `logo.png`, so the
/// picture is 0.2361 of the code wide: that number is in `setup.slint`.
const QR_LOGO: f32 = 0.19;

/// Signed distance from `(x, y)` to a rounded square centred at the origin (negative inside).
fn rounded_square(x: f32, y: f32, half: f32, radius: f32) -> f32 {
    let (qx, qy) = (x.abs() - half + radius, y.abs() - half + radius);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

/// Pairing QR drawn with round dots and soft corner markers on a white rounded card. The centre is left
/// empty for the logo: it hides about 5 % of the modules, error correction M restores up to 15 %.
pub(super) fn qr_image(data: &str) -> Image {
    let code = qrcode::QrCode::with_error_correction_level(data.as_bytes(), qrcode::EcLevel::M).expect("qr");
    let w = code.width() as i32;
    let colors = code.to_colors();
    let (scale, quiet) = (12i32, 3i32);
    let full = w + 2 * quiet;
    let size = full * scale;
    let mid = w as f32 / 2.0;
    let clear = full as f32 * QR_LOGO / 2.0 + 0.8;
    let in_finder = |x: i32, y: i32| (x < 7 && y < 7) || (x >= w - 7 && y < 7) || (x < 7 && y >= w - 7);

    // distance to the nearest dark shape, in modules
    let distance = |px: f32, py: f32| -> f32 {
        let (x, y) = (px.floor() as i32, py.floor() as i32);
        if x < 0 || y < 0 || x >= w || y >= w {
            return 1.0;
        }
        if in_finder(x, y) {
            let centre = |v: i32| if v < 7 { 3.5 } else { w as f32 - 3.5 };
            let (dx, dy) = (px - centre(x), py - centre(y));
            let ring = rounded_square(dx, dy, 3.5, 2.3).max(-rounded_square(dx, dy, 2.5, 1.5));
            return ring.min(rounded_square(dx, dy, 1.5, 1.0));
        }
        let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
        if colors[(y * w + x) as usize] != qrcode::Color::Dark || rounded_square(cx - mid, cy - mid, clear, 2.0) < 0.0 {
            return 1.0;
        }
        (px - cx).hypot(py - cy) - 0.44
    };
    let coverage = |modules: f32| (0.5 - modules * scale as f32).clamp(0.0, 1.0);

    let mut img = SharedPixelBuffer::<Rgba8Pixel>::new(size as u32, size as u32);
    let mut out = img.make_mut_slice().iter_mut();
    for py in 0..size {
        for px in 0..size {
            let (x, y) = ((px as f32 + 0.5) / scale as f32, (py as f32 + 0.5) / scale as f32);
            let card = rounded_square(x - full as f32 / 2.0, y - full as f32 / 2.0, full as f32 / 2.0, 3.0);
            let dark = coverage(distance(x - quiet as f32, y - quiet as f32));
            let grey = (255.0 - 245.0 * dark).round() as u8;
            *out.next().unwrap() = Rgba8Pixel { r: grey, g: grey, b: grey, a: (255.0 * coverage(card)).round() as u8 };
        }
    }
    drop(out);
    Image::from_rgba8(img)
}
