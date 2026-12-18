//! Photo personnalisée d'une playlist : préparation de l'image avant envoi.
//!
//! YouTube recadre la photo en carré ; on le fait nous-mêmes (centre de l'image) pour que
//! l'aperçu corresponde au résultat, et on ré-encode en JPEG raisonnablement léger.

use anyhow::{bail, Context, Result};
use image::{imageops::FilterType, DynamicImage, ImageFormat};

/// Côté maximal envoyé (YouTube affiche les pochettes en ≤ 1200 px).
const MAX_SIDE: u32 = 1200;
/// Côté minimal accepté : en dessous, la photo serait floue.
const MIN_SIDE: u32 = 200;
/// Taille maximale d'un fichier source (protège la mémoire du téléphone).
const MAX_INPUT: usize = 30 * 1024 * 1024;

/// Recadre `bytes` (PNG, JPEG ou WebP) au carré centré, réduit à `MAX_SIDE` et encode en JPEG.
pub fn prepare_cover(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() > MAX_INPUT {
        bail!("image trop lourde (30 Mo maximum)");
    }
    let img = image::load_from_memory(bytes).context("format d'image non reconnu (PNG, JPEG ou WebP)")?;
    let side = img.width().min(img.height());
    if side < MIN_SIDE {
        bail!("image trop petite ({MIN_SIDE} px minimum de côté)");
    }
    let x = (img.width() - side) / 2;
    let y = (img.height() - side) / 2;
    let mut square = img.crop_imm(x, y, side, side);
    if side > MAX_SIDE {
        square = square.resize_exact(MAX_SIDE, MAX_SIDE, FilterType::Lanczos3);
    }
    let rgb = DynamicImage::ImageRgb8(square.to_rgb8());
    let mut out = std::io::Cursor::new(Vec::new());
    rgb.write_to(&mut out, ImageFormat::Jpeg).context("encodage JPEG")?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, h, image::Rgb([200, 40, 40])));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn wide_image_is_cropped_to_a_square_jpeg() {
        let jpg = prepare_cover(&png(1600, 900)).unwrap();
        let back = image::load_from_memory(&jpg).unwrap();
        assert_eq!((back.width(), back.height()), (900, 900));
        assert_eq!(image::guess_format(&jpg).unwrap(), ImageFormat::Jpeg);
    }

    #[test]
    fn huge_image_is_downscaled() {
        let back = image::load_from_memory(&prepare_cover(&png(2400, 3000)).unwrap()).unwrap();
        assert_eq!((back.width(), back.height()), (MAX_SIDE, MAX_SIDE));
    }

    #[test]
    fn tiny_or_invalid_images_are_refused() {
        assert!(prepare_cover(&png(120, 120)).is_err());
        assert!(prepare_cover(b"pas une image").is_err());
    }
}
