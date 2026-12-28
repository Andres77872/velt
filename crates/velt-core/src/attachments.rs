use crate::{Error, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage, codecs::jpeg::JpegEncoder,
};
use serde::Serialize;
use std::{
    io::Cursor,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const MAX_ATTACHMENTS: usize = 4;
pub const MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_TURN_BYTES: usize = 6 * 1024 * 1024;
/// Limit of one text file or one paste. Both are sent whole, and again with the questions that follow.
pub(crate) const MAX_TEXT_BYTES: usize = 96 * 1024;
const MAX_PIXELS: u64 = 12_000_000;
const MAX_EDGE: u32 = 4096;
// A 5K screen or two UHD screens fit before reduction. Keep decoding bounded
// independently of the dimensions and byte budget of the prepared attachment.
const MAX_SOURCE_PIXELS: u64 = 20_000_000;
const MAX_SOURCE_EDGE: u32 = 8192;

pub enum Content {
    Text(String),
    Image {
        bytes: Vec<u8>,
        media_type: &'static str,
    },
}

pub struct Attachment {
    pub id: String,
    pub name: String,
    pub content: Content,
    /// Text pasted by the user. It is part of the question, so a `#` command works on it, while a text
    /// file goes next to the question under its name.
    pub pasted: bool,
    preview: Option<String>,
    scaled_to: Option<(u32, u32)>,
}

#[derive(Clone, Serialize)]
pub struct AttachmentView {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub pasted: bool,
    pub bytes: usize,
    pub preview: Option<String>,
    pub scaled_to: Option<(u32, u32)>,
}

impl Attachment {
    pub fn bytes(&self) -> usize {
        match &self.content {
            Content::Text(text) => text.len(),
            Content::Image { bytes, .. } => bytes.len(),
        }
    }

    pub fn image_data(&self) -> Option<(&[u8], &'static str)> {
        match &self.content {
            Content::Image { bytes, media_type } => Some((bytes.as_slice(), *media_type)),
            Content::Text(_) => None,
        }
    }

    pub fn view(&self) -> AttachmentView {
        AttachmentView {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: if matches!(self.content, Content::Image { .. }) {
                "image"
            } else {
                "text"
            },
            pasted: self.pasted,
            bytes: self.bytes(),
            preview: self.preview.clone(),
            scaled_to: self.scaled_to,
        }
    }
}

pub fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>> {
    crate::util::read_bounded(path, limit)
}

pub fn from_file(path: &Path) -> Result<Attachment> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Attachment");
    let bytes = read_bounded(path, MAX_IMPORT_BYTES)?;
    if image::guess_format(&bytes).is_ok() {
        return from_image(name, bytes);
    }
    let text = String::from_utf8(bytes).map_err(|_| Error::message("error.file_format"))?;
    from_text(name, text)
}

pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let parsed = url::Url::parse(uri.trim()).ok()?;
    if parsed.scheme() != "file" {
        return None;
    }
    parsed.to_file_path().ok()
}

pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp"
            )
        })
}

pub fn from_image_file(path: &Path) -> Result<Attachment> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Screenshot");
    let bytes = read_bounded(path, MAX_IMPORT_BYTES)?;
    from_image(name, bytes)
}

pub fn from_text(name: &str, text: String) -> Result<Attachment> {
    if text.trim().is_empty() || text.contains('\0') || text.len() > MAX_TEXT_BYTES {
        return Err(Error::message("error.text_size"));
    }
    Ok(text_attachment(name, text, false))
}

/// Text from the clipboard, including what does not fit in the question field.
pub fn from_pasted_text(name: &str, text: String) -> Result<Attachment> {
    let text = text.replace('\0', "");
    if text.trim().is_empty() {
        return Err(Error::message("error.clipboard_text"));
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(Error::message("error.paste_size"));
    }
    Ok(text_attachment(name, text, true))
}

fn text_attachment(name: &str, text: String, pasted: bool) -> Attachment {
    Attachment {
        id: Uuid::new_v4().to_string(),
        name: short_name(name),
        content: Content::Text(text),
        pasted,
        preview: None,
        scaled_to: None,
    }
}

pub fn from_image(name: &str, bytes: Vec<u8>) -> Result<Attachment> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(Error::message("error.source_image_size"));
    }
    let invalid = || Error::message("error.image_decode");
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| invalid())?;
    let format = reader.format().ok_or_else(invalid)?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(invalid());
    }
    let mut limits = image::Limits::default();
    limits.max_image_height = Some(MAX_SOURCE_EDGE);
    limits.max_image_width = Some(MAX_SOURCE_EDGE);
    limits.max_alloc = Some(MAX_PIXELS * 8);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|error| match error {
        image::ImageError::Limits(_) => Error::message("error.image_dimensions"),
        _ => invalid(),
    })?;
    let (width, height) = decoder.dimensions();
    validate_dimensions(width, height)?;
    let orientation = decoder.orientation().map_err(|_| invalid())?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| invalid())?;
    image.apply_orientation(orientation);
    normalize(name, image, format == ImageFormat::Jpeg)
}

pub fn from_rgba(width: u32, height: u32, bytes: Vec<u8>) -> Result<Attachment> {
    validate_dimensions(width, height)?;
    let image = RgbaImage::from_raw(width, height, bytes)
        .ok_or_else(|| Error::message("error.image_unreadable"))?;
    normalize("Screenshot", DynamicImage::ImageRgba8(image), false)
}

fn validate_dimensions(width: u32, height: u32) -> Result<()> {
    if width == 0
        || height == 0
        || width > MAX_SOURCE_EDGE
        || height > MAX_SOURCE_EDGE
        || u64::from(width) * u64::from(height) > MAX_SOURCE_PIXELS
    {
        return Err(Error::message("error.image_dimensions"));
    }
    Ok(())
}

fn reduced_size(width: u32, height: u32) -> Option<(u32, u32)> {
    let pixels = u64::from(width) * u64::from(height);
    if width.max(height) <= MAX_EDGE && pixels <= MAX_PIXELS {
        return None;
    }
    let scale = (f64::from(MAX_EDGE) / f64::from(width.max(height)))
        .min((MAX_PIXELS as f64 / pixels as f64).sqrt());
    let scaled = |edge: u32| ((f64::from(edge) * scale).floor() as u32).max(1);
    Some((scaled(width), scaled(height)))
}

fn normalize(name: &str, mut image: DynamicImage, jpeg: bool) -> Result<Attachment> {
    let fail = || Error::message("error.image_prepare");
    let scaled_to = reduced_size(image.width(), image.height());
    if let Some((width, height)) = scaled_to {
        image = image.thumbnail_exact(width, height);
    }
    let mut bytes = Cursor::new(Vec::new());
    let media_type = if jpeg {
        let rgb = image.to_rgb8();
        JpegEncoder::new_with_quality(&mut bytes, 90)
            .encode_image(&rgb)
            .map_err(|_| fail())?;
        "image/jpeg"
    } else {
        image
            .write_to(&mut bytes, ImageFormat::Png)
            .map_err(|_| fail())?;
        "image/png"
    };
    let bytes = bytes.into_inner();
    if bytes.len() > MAX_TURN_BYTES {
        return Err(Error::message("error.image_prepared_size"));
    }
    let mut thumb = Cursor::new(Vec::new());
    image
        .thumbnail(192, 144)
        .write_to(&mut thumb, ImageFormat::Png)
        .map_err(|_| fail())?;
    Ok(Attachment {
        id: Uuid::new_v4().to_string(),
        name: short_name(name),
        content: Content::Image { bytes, media_type },
        pasted: false,
        scaled_to,
        preview: Some(format!(
            "data:image/png;base64,{}",
            STANDARD.encode(thumb.into_inner())
        )),
    })
}

fn short_name(name: &str) -> String {
    name.chars()
        .filter(|ch| !ch.is_control())
        .take(100)
        .collect()
}

pub fn prefix(text: &str, bytes: usize) -> &str {
    crate::util::prefix(text, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_k_panel_fits_the_existing_prepared_image_budget() {
        // Dimensions of the Velt desktop capture loaded via Ctrl+O (FASE_4.md).
        assert_eq!(reduced_size(5120, 2880), Some((4096, 2304)));
        assert_eq!(reduced_size(4096, 2304), None);
    }
}
