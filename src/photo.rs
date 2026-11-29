//! 사진 디코딩. 핵심은 "필요한 만큼만 읽고, 작게 디코딩"이다.
//! - RAW: 현상하지 않고 내장 JPEG 미리보기를 꺼내 쓴다.
//! - 썸네일: EXIF 내장 썸네일(작은 JPEG)이 있으면 그걸 쓴다.

use image::{DynamicImage, ImageReader};
use std::io::Read;
use std::path::Path;

pub fn read_head(p: &Path, max: usize) -> std::io::Result<Vec<u8>> {
    let f = std::fs::File::open(p)?;
    let mut buf = Vec::with_capacity(max.min(1 << 20));
    f.take(max as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// 버퍼 안의 JPEG 후보(SOI 위치, 가로, 세로)를 찾는다.
pub fn embedded_jpegs(buf: &[u8]) -> Vec<(usize, u32, u32)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 < buf.len() {
        if buf[i] == 0xFF && buf[i + 1] == 0xD8 && buf[i + 2] == 0xFF {
            let r = ImageReader::with_format(std::io::Cursor::new(&buf[i..]), image::ImageFormat::Jpeg);
            if let Ok((w, h)) = r.into_dimensions() {
                if w >= 64 && h >= 64 {
                    out.push((i, w, h));
                }
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    out
}

fn decode_jpeg_at(buf: &[u8], off: usize) -> Option<DynamicImage> {
    image::load_from_memory_with_format(&buf[off..], image::ImageFormat::Jpeg).ok()
}

/// 미리보기용 이미지. `max_side` 보다 크면 줄인다.
pub fn load_preview(p: &Path, raw: bool, max_side: u32) -> Result<DynamicImage, String> {
    let img = if raw {
        // RAW 내장 미리보기는 보통 앞쪽 수 MB 안에 있다. 못 찾으면 전체를 읽는다.
        let mut buf = read_head(p, 16 << 20).map_err(|e| e.to_string())?;
        let mut cands = embedded_jpegs(&buf);
        if cands.is_empty() {
            buf = std::fs::read(p).map_err(|e| e.to_string())?;
            cands = embedded_jpegs(&buf);
        }
        let best = cands
            .iter()
            .max_by_key(|(_, w, h)| (*w as u64) * (*h as u64))
            .ok_or(crate::i18n::tr("RAW 안에서 내장 미리보기를 찾지 못했어요", "No embedded preview found in the RAW file"))?;
        decode_jpeg_at(&buf, best.0).ok_or(crate::i18n::tr("내장 미리보기 디코딩 실패", "Failed to decode the embedded preview"))?
    } else {
        image::open(p).map_err(|e| e.to_string())?
    };
    Ok(orient(p, shrink(img, max_side)))
}

/// EXIF 회전 정보를 적용한다(세로 사진).
fn orient(p: &Path, img: DynamicImage) -> DynamicImage {
    let Ok(head) = read_head(p, 1 << 20) else { return img };
    let o = exif::Reader::new()
        .read_from_container(&mut std::io::Cursor::new(&head))
        .ok()
        .and_then(|e| e.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)));
    match o.and_then(|v| image::metadata::Orientation::from_exif(v as u8)) {
        Some(o) => {
            let mut img = img;
            img.apply_orientation(o);
            img
        }
        None => img,
    }
}

/// 썸네일. 내장 썸네일이 충분히 크면 그걸 쓰고, 아니면 미리보기를 줄인다.
pub fn load_thumb(p: &Path, raw: bool, side: u32) -> Result<DynamicImage, String> {
    if let Ok(head) = read_head(p, 4 << 20) {
        let cands = embedded_jpegs(&head);
        // 가장 작은 것 중 썸네일 크기 이상인 것(JPEG 본체는 offset 0 이라 제외)
        if let Some(c) = cands
            .iter()
            .filter(|(off, w, _)| (*off > 0 || raw) && *w >= side.min(160))
            .min_by_key(|(_, w, h)| (*w as u64) * (*h as u64))
        {
            if let Some(img) = decode_jpeg_at(&head, c.0) {
                return Ok(orient(p, shrink(img, side)));
            }
        }
    }
    load_preview(p, raw, side)
}

pub fn shrink(img: DynamicImage, max_side: u32) -> DynamicImage {
    if img.width().max(img.height()) > max_side {
        // Triangle 은 빠르고 충분히 깨끗하다
        img.resize(max_side, max_side, image::imageops::FilterType::Triangle)
    } else {
        img
    }
}
