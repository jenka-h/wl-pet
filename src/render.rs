use crate::mascot::Rect;
use crate::pack::Sprite;

pub fn clear_rect(canvas: &mut [u8], canvas_w: u32, canvas_h: u32, rect: Rect) {
    let Some(clipped) = rect.clamp_to(canvas_w as i32, canvas_h as i32) else {
        return;
    };
    let stride = canvas_w as usize * 4;
    let row_bytes = clipped.w as usize * 4;
    for y in clipped.y..(clipped.y + clipped.h) {
        let start = y as usize * stride + clipped.x as usize * 4;
        canvas[start..start + row_bytes].fill(0);
    }
}

/// Blits a premultiplied BGRA sprite onto a premultiplied BGRA canvas using
/// Porter-Duff `source-over`, clipping safely to canvas bounds.
pub fn blit_sprite(
    canvas: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    sprite: &Sprite,
    dst_x: i32,
    dst_y: i32,
    flip_x: bool,
) {
    let cw = canvas_w as i32;
    let ch = canvas_h as i32;
    let sw = sprite.width as i32;
    let sh = sprite.height as i32;

    let x0 = dst_x.max(0);
    let y0 = dst_y.max(0);
    let x1 = (dst_x + sw).min(cw);
    let y1 = (dst_y + sh).min(ch);
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let c_stride = canvas_w as usize * 4;
    let s_stride = sprite.width as usize * 4;

    for y in y0..y1 {
        let sy = (y - dst_y) as usize;
        let d_row = y as usize * c_stride;
        let s_row = sy * s_stride;
        for x in x0..x1 {
            let sx = if flip_x {
                (sw - 1 - (x - dst_x)) as usize
            } else {
                (x - dst_x) as usize
            };
            let si = s_row + sx * 4;
            let sa = sprite.pixels[si + 3] as u32;
            if sa == 0 {
                continue;
            }
            let di = d_row + x as usize * 4;
            if sa == 255 {
                canvas[di..di + 4].copy_from_slice(&sprite.pixels[si..si + 4]);
            } else {
                let inv_a = 255 - sa;
                for c in 0..4 {
                    let src_c = sprite.pixels[si + c] as u32;
                    let dst_c = canvas[di + c] as u32;
                    canvas[di + c] = (src_c + (dst_c * inv_a + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blit_normal_and_flipped() {
        let sprite = Sprite {
            width: 2,
            height: 1,
            pixels: vec![
                // Left: opaque blue
                255, 0, 0, 255,
                // Right: opaque red
                0, 0, 255, 255,
            ],
        };
        let mut canvas = vec![0u8; 4 * 2 * 4];
        blit_sprite(&mut canvas, 4, 2, &sprite, 1, 0, false);
        assert_eq!(&canvas[4..8], &[255, 0, 0, 255]);
        assert_eq!(&canvas[8..12], &[0, 0, 255, 255]);

        let mut flipped = vec![0u8; 4 * 2 * 4];
        blit_sprite(&mut flipped, 4, 2, &sprite, 1, 0, true);
        assert_eq!(&flipped[4..8], &[0, 0, 255, 255]);
        assert_eq!(&flipped[8..12], &[255, 0, 0, 255]);
    }

    #[test]
    fn blit_and_clear_clip_safely_out_of_bounds() {
        let sprite = Sprite {
            width: 2,
            height: 2,
            pixels: [10, 20, 30, 255].repeat(4),
        };
        let mut canvas = vec![0u8; 4 * 4 * 4];
        // Partially off top-left corner: only pixel (0,0) written.
        blit_sprite(&mut canvas, 4, 4, &sprite, -1, -1, false);
        assert_eq!(&canvas[0..4], &[10, 20, 30, 255]);
        assert_eq!(&canvas[4..8], &[0, 0, 0, 0]);

        clear_rect(
            &mut canvas,
            4,
            4,
            Rect {
                x: -5,
                y: -5,
                w: 6,
                h: 6,
            },
        );
        assert_eq!(&canvas[0..4], &[0, 0, 0, 0]);
    }
}
