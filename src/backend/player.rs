use image::RgbaImage;

use crate::backend::Result;

/// Width and height of a Minecraft player head face, in skin texels.
pub const MINECRAFT_HEAD_SIZE: u32 = 8;

/// Face and hat overlay origins on a classic / slim 64×64 skin.
const FACE_ORIGIN: (u32, u32) = (8, 8);
const HAT_ORIGIN: (u32, u32) = (40, 8);

/// Structured fields stored on a player page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerMeta {
    pub nation: Option<String>,
    pub discord: Option<String>,
    pub minecraft_username: Option<String>,
    pub minecraft_uuid: Option<String>,
    pub death: Option<i32>,
    /// Minutes into the death day's session. Only meaningful when `death` is set.
    pub death_time: Option<u32>,
}

/// An 8×8 Minecraft skin head (face, optionally with hat overlay), as RGBA pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinecraftHead {
    /// Row-major RGBA, length `MINECRAFT_HEAD_SIZE² × 4`.
    pub pixels: [u8; (MINECRAFT_HEAD_SIZE * MINECRAFT_HEAD_SIZE * 4) as usize],
}

impl MinecraftHead {
    /// Pixel side length (always 8).
    pub const fn side() -> u32 {
        MINECRAFT_HEAD_SIZE
    }

    /// Flat RGBA bytes for uploading to a nearest-neighbor texture.
    pub fn rgba(&self) -> &[u8] {
        &self.pixels
    }
}

/// Crop the 8×8 face (and opaque hat overlay) from a Minecraft skin texture.
///
/// Returns `None` when the image is not a Minecraft skin layout (needs at least
/// 64×32; modern skins are 64×64).
pub fn head_from_skin(skin: &RgbaImage) -> Option<MinecraftHead> {
    let (width, height) = skin.dimensions();
    // Classic skins are 64×32; modern / slim skins are 64×64.
    if width < 64 || height < 32 {
        return None;
    }

    let (face_x, face_y) = FACE_ORIGIN;
    let hat_fits = height >= 64;

    let mut pixels = [0_u8; (MINECRAFT_HEAD_SIZE * MINECRAFT_HEAD_SIZE * 4) as usize];
    for row in 0..MINECRAFT_HEAD_SIZE {
        for col in 0..MINECRAFT_HEAD_SIZE {
            let face = skin.get_pixel(face_x + col, face_y + row).0;
            let rgba = if hat_fits {
                let hat = skin.get_pixel(HAT_ORIGIN.0 + col, HAT_ORIGIN.1 + row).0;
                composite_hat(face, hat)
            } else {
                face
            };
            let offset = ((row * MINECRAFT_HEAD_SIZE + col) * 4) as usize;
            pixels[offset..offset + 4].copy_from_slice(&rgba);
        }
    }
    Some(MinecraftHead { pixels })
}

/// Decode a skin PNG/JPEG and extract the head when possible.
pub fn head_from_skin_bytes(bytes: &[u8]) -> Result<Option<MinecraftHead>> {
    let image = image::load_from_memory(bytes)?.to_rgba8();
    Ok(head_from_skin(&image))
}

/// Resolve a display head for a player when local skin bytes are available.
///
/// Username / UUID are reserved for a future network fetch; for now the head is
/// only produced when `skin_bytes` is provided and decodes to a usable skin.
pub fn player_head(meta: &PlayerMeta, skin_bytes: Option<&[u8]>) -> Result<Option<MinecraftHead>> {
    let _identity = (&meta.minecraft_username, &meta.minecraft_uuid);
    match skin_bytes {
        Some(bytes) => head_from_skin_bytes(bytes),
        None => Ok(None),
    }
}

fn composite_hat(face: [u8; 4], hat: [u8; 4]) -> [u8; 4] {
    let hat_a = u16::from(hat[3]);
    if hat_a == 0 {
        return face;
    }
    if hat_a == 255 {
        return hat;
    }
    let face_a = u16::from(face[3]);
    let out_a = hat_a + face_a * (255 - hat_a) / 255;
    if out_a == 0 {
        return [0, 0, 0, 0];
    }
    let blend = |f: u8, h: u8| -> u8 {
        ((u16::from(h) * hat_a + u16::from(f) * face_a * (255 - hat_a) / 255) / out_a) as u8
    };
    [blend(face[0], hat[0]), blend(face[1], hat[1]), blend(face[2], hat[2]), out_a as u8]
}

#[cfg(test)]
mod tests {
    use super::{head_from_skin, player_head, MinecraftHead, PlayerMeta, MINECRAFT_HEAD_SIZE};
    use image::{Rgba, RgbaImage};

    fn solid_skin(face: [u8; 4], hat: [u8; 4]) -> RgbaImage {
        let mut skin = RgbaImage::new(64, 64);
        for y in 8..16 {
            for x in 8..16 {
                skin.put_pixel(x, y, Rgba(face));
            }
        }
        for y in 8..16 {
            for x in 40..48 {
                skin.put_pixel(x, y, Rgba(hat));
            }
        }
        skin
    }

    #[test]
    fn head_from_skin_composites_opaque_hat() {
        let skin = solid_skin([10, 20, 30, 255], [200, 0, 0, 255]);
        let head = head_from_skin(&skin).expect("head");
        assert_eq!(head.pixels[0..4], [200, 0, 0, 255]);
        assert_eq!(MinecraftHead::side(), MINECRAFT_HEAD_SIZE);
    }

    #[test]
    fn head_from_skin_keeps_face_when_hat_transparent() {
        let skin = solid_skin([10, 20, 30, 255], [0, 0, 0, 0]);
        let head = head_from_skin(&skin).expect("head");
        assert_eq!(head.pixels[0..4], [10, 20, 30, 255]);
    }

    #[test]
    fn tiny_image_has_no_head() {
        let skin = RgbaImage::new(16, 16);
        assert!(head_from_skin(&skin).is_none());
    }

    #[test]
    fn player_head_without_bytes_is_none() {
        let meta = PlayerMeta {
            minecraft_username: Some("Steve".to_owned()),
            minecraft_uuid: Some("00000000-0000-0000-0000-000000000000".to_owned()),
            ..PlayerMeta::default()
        };
        let head = player_head(&meta, None).expect("resolve");
        assert!(head.is_none());
    }

    #[test]
    fn rgba_matches_pixel_buffer() {
        let skin = solid_skin([1, 2, 3, 255], [0, 0, 0, 0]);
        let head = head_from_skin(&skin).expect("head");
        assert_eq!(head.rgba().len(), (MINECRAFT_HEAD_SIZE * MINECRAFT_HEAD_SIZE * 4) as usize);
        assert_eq!(&head.rgba()[0..4], &[1, 2, 3, 255]);
    }
}
