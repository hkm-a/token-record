//! 从内嵌 PNG 解码应用图标（窗口图标 + 托盘图标）。

/// 返回 (RGBA 字节, 宽, 高)
pub fn load_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let bytes: &[u8] = include_bytes!("../../icons/icon.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let data = &buf[..info.buffer_size()];
    let (w, h) = (info.width, info.height);
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for px in data.chunks_exact(3) {
                out.extend_from_slice(px);
                out.push(255);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for &g in data {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for px in data.chunks_exact(2) {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Indexed => return None,
    };
    Some((rgba, w, h))
}

/// 简单均值缩小（仅用于托盘 32px 图标）。
pub fn downscale(rgba: &[u8], w: u32, h: u32, target: u32) -> (Vec<u8>, u32, u32) {
    if w == target && h == target {
        return (rgba.to_vec(), w, h);
    }
    let t = target.max(1);
    let mut out = vec![0u8; (t * t * 4) as usize];
    for ty in 0..t {
        for tx in 0..t {
            let x0 = tx * w / t;
            let x1 = (((tx + 1) * w).div_ceil(t)).min(w).max(x0 + 1);
            let y0 = ty * h / t;
            let y1 = (((ty + 1) * h).div_ceil(t)).min(h).max(y0 + 1);
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    if i + 3 < rgba.len() {
                        acc[0] += rgba[i] as u32;
                        acc[1] += rgba[i + 1] as u32;
                        acc[2] += rgba[i + 2] as u32;
                        acc[3] += rgba[i + 3] as u32;
                        n += 1;
                    }
                }
            }
            let o = ((ty * t + tx) * 4) as usize;
            if n > 0 {
                out[o] = (acc[0] / n) as u8;
                out[o + 1] = (acc[1] / n) as u8;
                out[o + 2] = (acc[2] / n) as u8;
                out[o + 3] = (acc[3] / n) as u8;
            }
        }
    }
    (out, t, t)
}
