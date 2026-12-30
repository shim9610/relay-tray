//! 트레이 아이콘. 원본(assets/tray.rgba)을 필요한 크기로 줄이고 상태 점을 그린다.

const SRC: u32 = 64;
static TRAY: &[u8] = include_bytes!("../assets/tray.rgba");
pub static WINDOW_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// `size`×`size` RGBA (알파를 미리 곱하지 않은 값)
pub fn tray(size: u32, dot: [u8; 3]) -> Vec<u8> {
    let size = size.clamp(8, SRC);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    let px = 1.0 / size as f32;
    for y in 0..size {
        for x in 0..size {
            let [mut r, mut g, mut b, mut a] = sample(x, y, size);
            let dist = (((x as f32 + 0.5) * px - 0.76).powi(2) + ((y as f32 + 0.5) * px - 0.76).powi(2)).sqrt();
            // 점 둘레를 투명하게 파내 작은 크기에서도 구분되게 한다.
            a *= 1.0 - cover(dist - 0.30, px);
            let inner = cover(dist - 0.225, px);
            if inner > 0.0 {
                [r, g, b] = dot.map(f32::from);
                a = a.max(inner);
            }
            out.extend([r, g, b, a * 255.0].map(|v| v.round() as u8));
        }
    }
    out
}

fn cover(distance: f32, px: f32) -> f32 {
    (0.5 - distance / px).clamp(0.0, 1.0)
}

/// 면적 평균 축소. 색 0~255, 알파 0~1
fn sample(x: u32, y: u32, size: u32) -> [f32; 4] {
    let scale = SRC as f32 / size as f32;
    let span = |v: u32| (v as f32 * scale, (v + 1) as f32 * scale);
    let ((x0, x1), (y0, y1)) = (span(x), span(y));
    let (mut rgb, mut alpha, mut total) = ([0.0f32; 3], 0.0, 0.0);
    for sy in y0 as u32..(y1.ceil() as u32).min(SRC) {
        for sx in x0 as u32..(x1.ceil() as u32).min(SRC) {
            let w = (x1.min(sx as f32 + 1.0) - x0.max(sx as f32)) * (y1.min(sy as f32 + 1.0) - y0.max(sy as f32));
            let p = &TRAY[((sy * SRC + sx) * 4) as usize..][..4];
            let a = f32::from(p[3]) / 255.0 * w;
            for (c, v) in rgb.iter_mut().zip(p) {
                *c += f32::from(*v) * a;
            }
            alpha += a;
            total += w;
        }
    }
    let n = if alpha > 0.0 { alpha } else { 1.0 };
    [rgb[0] / n, rgb[1] / n, rgb[2] / n, alpha / total]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_every_size() {
        for size in [16, 20, 24, 32, 44, 64] {
            let px = tray(size, [10, 200, 30]);
            assert_eq!(px.len(), (size * size * 4) as usize);
            assert!(px[3] < 16, "모서리는 투명해야 한다");
            let c = (size as f32 * 0.76) as u32;
            let i = ((c * size + c) * 4) as usize;
            assert_eq!(px[i..i + 4], [10, 200, 30, 255]);
        }
    }
}
