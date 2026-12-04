//! Icône Padeck dessinée en code (barre des tâches + icône d'écran d'accueil iOS).

const TILES: [[u8; 3]; 6] = [
    [0x63, 0x66, 0xf1],
    [0xef, 0x44, 0x44],
    [0x14, 0xb8, 0xa6],
    [0xf5, 0x9e, 0x0b],
    [0x8b, 0x5c, 0xf6],
    [0x0e, 0xa5, 0xe9],
];

fn inside_rounded(x: f32, y: f32, x0: f32, y0: f32, w: f32, h: f32, r: f32) -> bool {
    if x < x0 || y < y0 || x >= x0 + w || y >= y0 + h {
        return false;
    }
    let cx = x.clamp(x0 + r, x0 + w - r);
    let cy = y.clamp(y0 + r, y0 + h - r);
    (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

/// Pixels RGBA (size × size). `opaque` = fond plein carré (iOS arrondit lui-même).
pub fn rgba(size: u32, opaque: bool) -> Vec<u8> {
    let s = size as f32;
    let mut out = vec![0u8; (size * size * 4) as usize];
    let pad = s * 0.16;
    let gap = s * 0.06;
    let tw = (s - 2.0 * pad - 2.0 * gap) / 3.0;
    let th = (s - 2.0 * pad - gap) / 2.0 * 0.82;
    let top = (s - (2.0 * th + gap)) / 2.0;
    for py in 0..size {
        for px in 0..size {
            let (x, y) = (px as f32 + 0.5, py as f32 + 0.5);
            let i = ((py * size + px) * 4) as usize;
            let bg = opaque || inside_rounded(x, y, 0.0, 0.0, s, s, s * 0.22);
            if !bg {
                continue;
            }
            let mut c = [0x11, 0x18, 0x27];
            for (n, col) in TILES.iter().enumerate() {
                let tx = pad + (n % 3) as f32 * (tw + gap);
                let ty = top + (n / 3) as f32 * (th + gap);
                if inside_rounded(x, y, tx, ty, tw, th, tw * 0.18) {
                    c = *col;
                }
            }
            out[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    out
}

pub fn png(size: u32) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("png");
        w.write_image_data(&rgba(size, true)).expect("png");
    }
    buf
}
