//! Neutral, premultiplied glass over the live desktop. Dots expose more of
//! the backdrop along the two waves, with a small highlight on the upper rim.
use super::*;

fn fade(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// One table per texture instead of three exponentials per device pixel.
// Steps of 1/1024 keep the rounding error below a single alpha level.
fn glow_table() -> impl Fn(f32) -> f32 {
    let table: [f32; 4097] = std::array::from_fn(|i| {
        let d = i as f32 / 1024.;
        (-d * d).exp()
    });
    move |d| table[((d.abs() * 1024. + 0.5) as usize).min(4096)]
}

// The full-strength wave is a texture, never the final window opacity.
fn pixels(dpi: i32, start: i32, end: i32) -> Vec<u32> {
    let width = scaled(WIDTH, dpi);
    let height = scaled(BANNER, dpi);
    let scale = 96. / dpi as f32;
    let mut pixels = vec![0; (width * height) as usize];
    let glow = glow_table();
    let rows: Vec<_> = (0..height)
        .map(|j| {
            let y = j as f32 * scale * 104. / BANNER as f32;
            let dy = (j as f32 * scale + 3.).rem_euclid(6.) - 3.;
            (y, dy, fade((104. - y) / 10.))
        })
        .collect();
    let mut seed = 56u32;
    for i in start..end {
        let x = i as f32 * scale;
        let t = (x - 428.) / 100.;
        let edge = 60. - 26. * (t * 1.56 - 1.6).sin() - t * 7.;
        let fold = 37. + 29. * (t * 1.55 + 0.5).sin() + t * 6.;
        let dx = (x + 3.).rem_euclid(6.) - 3.;
        let horizontal = 0.15 + 0.85 * fade((x - 100.) / 210.);
        for (j, &(y, dy, vertical)) in rows.iter().enumerate() {
            let dot = fade((2.05 - (dx * dx + dy * dy).sqrt()) / scale + 0.5);
            let wave = glow((y - fold) / 23.);
            let ridge = glow((y - edge) / 16.);
            let strength = horizontal * vertical;
            // Keep the smoke dense between dots, including across the wave crest.
            let pattern = strength * (0.09 + 0.62 * wave + 0.32 * ridge).min(1.);
            let smoke = 0.92 - 0.035 * strength * ridge;
            let alpha = smoke - 0.81 * pattern * dot;
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = ((seed >> 24) as f32 / 255. - 0.5) * 6.;
            let shine = strength * (5. * ridge + 3. * glow((y - edge) / 4.))
                + pattern * dot * (14. - 4. * dy);
            let gray = ((18. + noise) * alpha + shine).clamp(0., alpha * 255.) as u32;
            pixels[j * width as usize + i as usize] =
                (((alpha * 255.) as u32) << 24) | (gray * 0x10101);
        }
    }
    pixels
}

pub fn header(dpi: i32) -> Vec<u32> {
    let start = scaled(320, dpi);
    let end = scaled(466, dpi);
    let mut texture = pixels(dpi, start, end);
    let width = scaled(WIDTH, dpi) as usize;
    let height = scaled(BANNER, dpi) as f32;
    // Crossfade the premultiplied texture into dark glass. End the wave
    // before even the leftmost action (the file filter at x = 474).
    for (y, row) in texture.chunks_exact_mut(width).enumerate() {
        let smoke = 21.0 - 5.0 * y as f32 / height;
        let flat = (242 << 24) | ((smoke.round() as u32) * 0x10101);
        row[..start as usize].fill(flat);
        row[end as usize..].fill(flat);
        for (i, pixel) in row[start as usize..end as usize].iter_mut().enumerate() {
            let x = (start + i as i32) as f32 * 96.0 / dpi as f32;
            let weight = 0.12 * fade((x - 320.) / 90.) * fade((466. - x) / 36.);
            let blend =
                |base: f32, wave: u32| (base + (wave as f32 - base) * weight).round() as u32;
            let alpha = blend(242., *pixel >> 24);
            let gray = blend(smoke, *pixel & 255);
            *pixel = (alpha << 24) | (gray * 0x10101);
        }
    }
    texture
}

// Antialias the four outer corners in premultiplied space.
pub fn round_corners(pixels: &mut [u32], width: i32, height: i32, radius: i32) {
    for y in 0..radius {
        for x in 0..radius {
            let dx = (radius - x) as f32 - 0.5;
            let dy = (radius - y) as f32 - 0.5;
            let coverage = radius as f32 + 0.5 - (dx * dx + dy * dy).sqrt();
            if coverage >= 1. {
                continue;
            }
            for row in [y, height - 1 - y] {
                for col in [x, width - 1 - x] {
                    let p = &mut pixels[(row * width + col) as usize];
                    *p = u32::from_le_bytes(p.to_le_bytes().map(|v| (v as f32 * coverage) as u8));
                }
            }
        }
    }
}

#[test]
fn corners_preserve_the_center_and_scale_all_channels() {
    let mut pixels = vec![0x80808080; 40 * 30];
    round_corners(&mut pixels, 40, 30, 12);
    for i in [0, 39, 1160, 1199] {
        assert_eq!(pixels[i], 0);
    }
    assert_eq!(pixels[20], 0x80808080);
    assert!(pixels.iter().any(|&p| p > 0 && p < 0x80808080));
    assert!(pixels.iter().all(|&p| p == (p & 255) * 0x1010101));
}

#[test]
fn dots_reveal_the_desktop_but_the_gaps_stay_smoky() {
    for dpi in [96, 120, 144, 192] {
        let pixels = pixels(dpi, 0, scaled(WIDTH, dpi));
        let width = scaled(WIDTH, dpi);
        let alpha = |x| pixels[(scaled(36, dpi) * width + scaled(x, dpi)) as usize] >> 24;
        assert!(alpha(438) < 125);
        assert!(alpha(441) >= 225);
        assert!(alpha(90) >= 205);
    }
}

#[test]
fn glass_is_neutral_and_premultiplied() {
    let pixels = pixels(96, 0, WIDTH);
    assert!(pixels.iter().any(|p| p >> 24 < 95));
    for p in pixels {
        let gray = p & 255;
        assert_eq!(p & 0xffffff, gray * 0x10101);
        assert!(gray <= p >> 24);
    }
}

#[test]
fn bright_desktops_keep_the_header_subtle_and_controls_pattern_free() {
    for dpi in [96, 120, 144, 168, 192, 240] {
        let width = scaled(WIDTH, dpi) as usize;
        let controls = scaled(474, dpi) as usize;
        let glass = header(dpi);
        let mut visible_wave = false;
        for row in glass.chunks_exact(width) {
            assert!(row[controls..].iter().all(|&p| p == row[controls]));
            for &p in row {
                let gray = p & 255;
                let alpha = p >> 24;
                let over_white = gray + 255 - alpha;
                assert_eq!(p & 0xffffff, gray * 0x10101);
                assert!(alpha < 255 && over_white <= 60);
                visible_wave |= alpha < 230;
            }
        }
        assert!(visible_wave);
    }
}
