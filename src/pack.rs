use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};

use png::{ColorType, Decoder, Limits, Transformations};

pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_DECODE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_DIMENSION: u32 = 512;
pub const MAX_SPRITES: usize = 256;

#[derive(Debug, Clone)]
pub struct Sprite {
    pub width: u32,
    pub height: u32,
    /// Premultiplied ARGB8888 stored as little-endian `[b, g, r, a]` bytes
    /// matching `wl_shm::Format::Argb8888`.
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnimKind {
    Stand,
    Walk,
    Run,
    Dash,
    Sit,
    Pet,
    Spin,
    Sprawl,
    ClimbWall,
    GrabWall,
    ClimbCeiling,
    GrabCeiling,
    Fall,
    Bounce,
    Dragged,
}

#[derive(Debug, Clone)]
pub struct CoatPack {
    pub anims: HashMap<AnimKind, Vec<Sprite>>,
    pub max_w: u32,
    pub max_h: u32,
}

impl CoatPack {
    pub fn frame(&self, anim: AnimKind, index: usize) -> &Sprite {
        let frames = self
            .anims
            .get(&anim)
            .or_else(|| self.anims.get(&AnimKind::Stand))
            .expect("coat pack always has at least one Stand frame");
        &frames[index % frames.len()]
    }
}

#[derive(Debug, Clone)]
pub struct PackCatalog {
    root: PathBuf,
    coats: Vec<(String, PathBuf)>,
}

impl PackCatalog {
    pub fn discover(pack_path: &Path) -> Result<Self, String> {
        let root = fs::canonicalize(pack_path)
            .map_err(|e| format!("failed to access pack directory '{}': {e}", pack_path.display()))?;
        if !root.is_dir() {
            return Err(format!("pack path '{}' is not a directory", pack_path.display()));
        }

        let mut coats = Vec::new();
        let img_dir = root.join("img");

        if img_dir.is_dir() {
            let mut subdirs = Vec::new();
            let entries = fs::read_dir(&img_dir)
                .map_err(|e| format!("failed to read '{}': {e}", img_dir.display()))?;
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && path.join("shime1.png").is_file() {
                    if let Ok(canon) = fs::canonicalize(&path) {
                        if canon.starts_with(&root) {
                            let name = entry.file_name().to_string_lossy().into_owned();
                            subdirs.push((name, canon));
                        }
                    }
                }
            }
            subdirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
            if !subdirs.is_empty() {
                coats = subdirs;
            } else if img_dir.join("shime1.png").is_file() {
                let canon = fs::canonicalize(&img_dir)
                    .map_err(|e| format!("failed to resolve '{}': {e}", img_dir.display()))?;
                if !canon.starts_with(&root) {
                    return Err("pack img directory escapes pack root".to_string());
                }
                coats.push(("default".to_string(), canon));
            }
        }

        if coats.is_empty() && root.join("shime1.png").is_file() {
            coats.push(("default".to_string(), root.clone()));
        }

        if coats.is_empty() {
            return Err(format!(
                "no valid Shimeji sprites (shime1.png) found under '{}'",
                pack_path.display()
            ));
        }

        Ok(Self { root, coats })
    }

    pub fn coat_names(&self) -> Vec<&str> {
        self.coats.iter().map(|(name, _)| name.as_str()).collect()
    }

    pub fn len(&self) -> usize {
        self.coats.len()
    }

    pub fn find_coat_index(&self, name: &str) -> Option<usize> {
        let needle = name.to_lowercase();
        self.coats.iter().position(|(n, _)| n.to_lowercase() == needle)
    }

    pub fn load_coat(&self, index: usize, scale: f32) -> Result<CoatPack, String> {
        let (name, dir) = self
            .coats
            .get(index)
            .ok_or_else(|| format!("coat index {index} out of range"))?;

        let mut cache: HashMap<String, Sprite> = HashMap::new();
        let mut try_load = |filename: &str| -> Option<Sprite> {
            if let Some(existing) = cache.get(filename) {
                return Some(existing.clone());
            }
            if cache.len() >= MAX_SPRITES {
                return None;
            }
            let path = dir.join(filename);
            if !path.exists() {
                return None;
            }
            match load_png_bounded(&self.root, &path, scale) {
                Ok(sprite) => {
                    cache.insert(filename.to_string(), sprite.clone());
                    Some(sprite)
                }
                Err(err) => {
                    eprintln!("wl-pet: skipping sprite '{filename}' in coat '{name}': {err}");
                    None
                }
            }
        };

        let stand_fallback = try_load("shime1.png")
            .ok_or_else(|| format!("coat '{name}' missing valid shime1.png"))?;

        let load_seq = |try_load: &mut dyn FnMut(&str) -> Option<Sprite>,
                        candidates: &[&[&str]],
                        fallback: &Sprite|
         -> Vec<Sprite> {
            for seq in candidates {
                let mut frames = Vec::new();
                for fname in *seq {
                    if let Some(sprite) = try_load(fname) {
                        frames.push(sprite);
                    }
                }
                if !frames.is_empty() {
                    return frames;
                }
            }
            vec![fallback.clone()]
        };

        let mut anims: HashMap<AnimKind, Vec<Sprite>> = HashMap::new();
        let stand = load_seq(
            &mut try_load,
            &[
                &["shime1.png", "shime1b.png", "shime1.png", "shime1a.png"],
                &["shime1.png"],
            ],
            &stand_fallback,
        );
        let walk = load_seq(
            &mut try_load,
            &[
                &["shime2b.png", "shime2.png", "shime2c.png", "shime2.png"],
                &["shime1.png", "shime2.png", "shime1.png", "shime3.png"],
            ],
            &stand_fallback,
        );
        let run = load_seq(
            &mut try_load,
            &[
                &["shime3.png", "shime3b.png", "shime3c.png", "shime3d.png"],
                &["shime2.png", "shime3.png"],
            ],
            &walk[0],
        );
        let dash = load_seq(
            &mut try_load,
            &[&["dash1.png", "dash2.png", "dash3.png", "dash4.png"]],
            &run[0],
        );
        let dash = if dash.len() == 1 && !dir.join("dash1.png").exists() {
            run.clone()
        } else {
            dash
        };
        let sit = load_seq(
            &mut try_load,
            &[
                &[
                    "shime11.png",
                    "shime11a.png",
                    "shime11b.png",
                    "shime11c.png",
                    "shime11b.png",
                    "shime11a.png",
                ],
                &["shime11.png"],
            ],
            &stand_fallback,
        );
        let pet = if dir.join("pettingSit1.png").exists() {
            load_seq(
                &mut try_load,
                &[&[
                    "pettingSit1.png",
                    "pettingSit2.png",
                    "pettingSit3.png",
                    "pettingSit2.png",
                    "pettingSit1.png",
                ]],
                &sit[0],
            )
        } else {
            sit.clone()
        };
        let spin = if dir.join("spin1.png").exists() {
            load_seq(
                &mut try_load,
                &[&[
                    "spin1.png",
                    "spin2.png",
                    "spin3.png",
                    "spin4.png",
                    "spin5.png",
                    "spin6.png",
                ]],
                &stand[0],
            )
        } else {
            stand.clone()
        };
        let sprawl = load_seq(
            &mut try_load,
            &[
                &["shime20.png", "shime20a.png", "shime20b.png", "shime20a.png"],
                &["shime20.png"],
            ],
            &sit[0],
        );
        let climb_wall = load_seq(
            &mut try_load,
            &[
                &["shime13.png", "shime12c.png", "shime14.png", "shime12c.png"],
                &["shime12.png", "shime13.png", "shime14.png"],
            ],
            &stand_fallback,
        );
        let grab_wall = load_seq(
            &mut try_load,
            &[&["shime12.png", "shime12a.png"], &["shime12.png"]],
            &climb_wall[0],
        );
        let climb_ceiling = load_seq(
            &mut try_load,
            &[
                &["shime24.png", "shime23c.png", "shime25.png", "shime23c.png"],
                &["shime23.png", "shime24.png", "shime25.png"],
            ],
            &stand_fallback,
        );
        let grab_ceiling = load_seq(
            &mut try_load,
            &[&["shime23.png", "shime23a.png"], &["shime23.png"]],
            &climb_ceiling[0],
        );
        let fall = load_seq(&mut try_load, &[&["shime4.png"]], &stand_fallback);
        let bounce = load_seq(
            &mut try_load,
            &[&["shime18.png", "shime19.png"]],
            &stand_fallback,
        );
        let dragged = load_seq(
            &mut try_load,
            &[
                &[
                    "shime9.png",
                    "shime7.png",
                    "shime5.png",
                    "shimeX.png",
                    "shime6.png",
                    "shime8.png",
                    "shime10.png",
                ],
                &[
                    "shime5.png",
                    "shime6.png",
                    "shime7.png",
                    "shime8.png",
                    "shime9.png",
                    "shime10.png",
                ],
                &["shime1.png"],
            ],
            &stand_fallback,
        );

        anims.insert(AnimKind::Stand, stand);
        anims.insert(AnimKind::Walk, walk);
        anims.insert(AnimKind::Run, run);
        anims.insert(AnimKind::Dash, dash);
        anims.insert(AnimKind::Sit, sit);
        anims.insert(AnimKind::Pet, pet);
        anims.insert(AnimKind::Spin, spin);
        anims.insert(AnimKind::Sprawl, sprawl);
        anims.insert(AnimKind::ClimbWall, climb_wall);
        anims.insert(AnimKind::GrabWall, grab_wall);
        anims.insert(AnimKind::ClimbCeiling, climb_ceiling);
        anims.insert(AnimKind::GrabCeiling, grab_ceiling);
        anims.insert(AnimKind::Fall, fall);
        anims.insert(AnimKind::Bounce, bounce);
        anims.insert(AnimKind::Dragged, dragged);

        let mut max_w = 1u32;
        let mut max_h = 1u32;
        for sprite in cache.values() {
            max_w = max_w.max(sprite.width);
            max_h = max_h.max(sprite.height);
        }

        Ok(CoatPack {
            anims,
            max_w,
            max_h,
        })
    }
}

pub fn load_png_bounded(root: &Path, path: &Path, scale: f32) -> Result<Sprite, String> {
    let canon_root = fs::canonicalize(root)
        .map_err(|e| format!("failed to canonicalize root '{}': {e}", root.display()))?;
    let canon_path = fs::canonicalize(path)
        .map_err(|e| format!("failed to canonicalize '{}': {e}", path.display()))?;

    if !canon_path.starts_with(&canon_root) {
        return Err("refusing to load symlink escaping pack root".to_string());
    }

    let meta = fs::metadata(&canon_path)
        .map_err(|e| format!("failed to stat '{}': {e}", canon_path.display()))?;
    if !meta.is_file() {
        return Err("path is not a regular file".to_string());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "file too large ({} bytes > {MAX_FILE_BYTES})",
            meta.len()
        ));
    }

    let file = File::open(&canon_path)
        .map_err(|e| format!("failed to open '{}': {e}", canon_path.display()))?;
    let mut decoder = Decoder::new_with_limits(
        BufReader::new(file),
        Limits {
            bytes: MAX_DECODE_BYTES,
        },
    );
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);

    let mut reader = decoder.read_info().map_err(|e| format!("invalid png: {e}"))?;
    let info = reader.info();
    let width = info.width;
    let height = info.height;
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(format!(
            "image dimensions {width}x{height} out of allowed bounds (1..={MAX_DIMENSION})"
        ));
    }

    let buf_size = reader.output_buffer_size();
    if buf_size > MAX_DECODE_BYTES {
        return Err(format!("decoded buffer too large ({buf_size} bytes)"));
    }

    let mut raw = vec![0u8; buf_size];
    let frame_info = reader
        .next_frame(&mut raw)
        .map_err(|e| format!("failed to decode png frame: {e}"))?;
    let bytes = &raw[..frame_info.buffer_size()];
    let mut pixels = to_premultiplied_bgra(bytes, width, height, frame_info.color_type)?;

    let (out_w, out_h) = if (scale - 1.0).abs() > 0.001 {
        let tw = ((width as f32 * scale).round() as u32).clamp(1, MAX_DIMENSION * 3);
        let th = ((height as f32 * scale).round() as u32).clamp(1, MAX_DIMENSION * 3);
        pixels = resize_bilinear_premul(&pixels, width, height, tw, th);
        (tw, th)
    } else {
        (width, height)
    };

    Ok(Sprite {
        width: out_w,
        height: out_h,
        pixels,
    })
}

fn to_premultiplied_bgra(
    src: &[u8],
    width: u32,
    height: u32,
    color_type: ColorType,
) -> Result<Vec<u8>, String> {
    let count = (width as usize) * (height as usize);
    let mut out = vec![0u8; count * 4];
    match color_type {
        ColorType::Rgba => {
            if src.len() < count * 4 {
                return Err("truncated rgba buffer".to_string());
            }
            for i in 0..count {
                let r = src[i * 4] as u32;
                let g = src[i * 4 + 1] as u32;
                let b = src[i * 4 + 2] as u32;
                let a = src[i * 4 + 3] as u32;
                out[i * 4] = ((b * a + 127) / 255) as u8;
                out[i * 4 + 1] = ((g * a + 127) / 255) as u8;
                out[i * 4 + 2] = ((r * a + 127) / 255) as u8;
                out[i * 4 + 3] = a as u8;
            }
        }
        ColorType::Rgb => {
            if src.len() < count * 3 {
                return Err("truncated rgb buffer".to_string());
            }
            for i in 0..count {
                out[i * 4] = src[i * 3 + 2];
                out[i * 4 + 1] = src[i * 3 + 1];
                out[i * 4 + 2] = src[i * 3];
                out[i * 4 + 3] = 255;
            }
        }
        ColorType::GrayscaleAlpha => {
            if src.len() < count * 2 {
                return Err("truncated gray-alpha buffer".to_string());
            }
            for i in 0..count {
                let g = src[i * 2] as u32;
                let a = src[i * 2 + 1] as u32;
                let pg = ((g * a + 127) / 255) as u8;
                out[i * 4] = pg;
                out[i * 4 + 1] = pg;
                out[i * 4 + 2] = pg;
                out[i * 4 + 3] = a as u8;
            }
        }
        ColorType::Grayscale => {
            if src.len() < count {
                return Err("truncated grayscale buffer".to_string());
            }
            for i in 0..count {
                let g = src[i];
                out[i * 4] = g;
                out[i * 4 + 1] = g;
                out[i * 4 + 2] = g;
                out[i * 4 + 3] = 255;
            }
        }
        ColorType::Indexed => {
            return Err("unexpected unexpanded indexed png".to_string());
        }
    }
    Ok(out)
}

fn resize_bilinear_premul(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let mut dst = vec![0u8; (dw as usize) * (dh as usize) * 4];
    let sx_ratio = if dw > 1 {
        (sw - 1) as f32 / (dw - 1) as f32
    } else {
        0.0
    };
    let sy_ratio = if dh > 1 {
        (sh - 1) as f32 / (dh - 1) as f32
    } else {
        0.0
    };

    for dy in 0..dh {
        let sy = dy as f32 * sy_ratio;
        let y0 = sy.floor() as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = sy - y0 as f32;

        for dx in 0..dw {
            let sx = dx as f32 * sx_ratio;
            let x0 = sx.floor() as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = sx - x0 as f32;

            let i00 = ((y0 * sw + x0) * 4) as usize;
            let i10 = ((y0 * sw + x1) * 4) as usize;
            let i01 = ((y1 * sw + x0) * 4) as usize;
            let i11 = ((y1 * sw + x1) * 4) as usize;
            let out_i = ((dy * dw + dx) * 4) as usize;

            for c in 0..4 {
                let top = src[i00 + c] as f32 * (1.0 - wx) + src[i10 + c] as f32 * wx;
                let bot = src[i01 + c] as f32 * (1.0 - wx) + src[i11 + c] as f32 * wx;
                dst[out_i + c] = (top * (1.0 - wy) + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    dst
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("wl-pet-test-{label}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_test_png(path: &Path, width: u32, height: u32, rgba: &[u8]) {
        let file = File::create(path).unwrap();
        let mut encoder = png::Encoder::new(file, width, height);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(rgba).unwrap();
    }

    #[test]
    fn loads_premultiplied_bgra_and_falls_back() {
        let root = make_temp_dir("valid");
        let img = root.join("img");
        fs::create_dir_all(&img).unwrap();
        // 1x1 semi-transparent pure red: RGBA(255, 0, 0, 128) -> BGRA premul(0, 0, 128, 128)
        write_test_png(&img.join("shime1.png"), 1, 1, &[255, 0, 0, 128]);

        let catalog = PackCatalog::discover(&root).unwrap();
        assert_eq!(catalog.coat_names(), vec!["default"]);
        let pack = catalog.load_coat(0, 1.0).unwrap();
        let stand = pack.frame(AnimKind::Stand, 0);
        assert_eq!(stand.width, 1);
        assert_eq!(stand.height, 1);
        assert_eq!(stand.pixels, vec![0, 0, 128, 128]);
        // Missing optional animation gracefully falls back to shime1.png
        let dragged = pack.frame(AnimKind::Dragged, 0);
        assert_eq!(dragged.pixels, vec![0, 0, 128, 128]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn discovers_multiple_coats_sorted() {
        let root = make_temp_dir("coats");
        for coat in ["White", "Black", "Red"] {
            let dir = root.join("img").join(coat);
            fs::create_dir_all(&dir).unwrap();
            write_test_png(&dir.join("shime1.png"), 2, 2, &[10, 20, 30, 255].repeat(4));
        }
        let catalog = PackCatalog::discover(&root).unwrap();
        assert_eq!(catalog.coat_names(), vec!["Black", "Red", "White"]);
        assert_eq!(catalog.find_coat_index("red"), Some(1));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_oversized_png() {
        let root = make_temp_dir("oversized");
        let big = root.join("big.png");
        let rgba = vec![0u8; 513 * 4];
        write_test_png(&big, 513, 1, &rgba);
        let err = load_png_bounded(&root, &big, 1.0).unwrap_err();
        assert!(err.contains("out of allowed bounds"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_symlink_outside_pack_root() {
        let root = make_temp_dir("sym-root");
        let outside = make_temp_dir("sym-out");
        let secret_png = outside.join("secret.png");
        write_test_png(&secret_png, 1, 1, &[255, 255, 255, 255]);
        let link = root.join("shime1.png");
        symlink(&secret_png, &link).unwrap();

        let err = load_png_bounded(&root, &link, 1.0).unwrap_err();
        assert!(err.contains("escaping pack root"));

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}
