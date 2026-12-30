//! Image conversion: bytes in, bytes out. Nothing here touches the Windows interface.

use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};

use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::{gif, ico, png, tga, webp};
use image::metadata::Orientation;
use image::{
    AnimationDecoder, DynamicImage, GenericImageView, ImageBuffer, ImageDecoder, ImageEncoder,
    ImageFormat, Rgba,
};
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};

use crate::lang::tr;
use heifer_tiff as tiff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    Webp,
    Avif,
    Gif,
    Bmp,
    Tiff,
    Ico,
    Pdf,
    Qoi,
    Tga,
    Mp4,
    Mp3,
    M4a,
    Wav,
}

impl Format {
    /// In menu order.
    pub const IMAGES: [Format; 11] = [
        Self::Png,
        Self::Jpeg,
        Self::Webp,
        Self::Avif,
        Self::Gif,
        Self::Bmp,
        Self::Tiff,
        Self::Ico,
        Self::Pdf,
        Self::Qoi,
        Self::Tga,
    ];

    pub const MEDIA: [Format; 4] = [Self::Mp4, Self::Mp3, Self::M4a, Self::Wav];

    pub fn is_media(self) -> bool {
        Self::MEDIA.contains(&self)
    }

    pub fn extension(self) -> &'static str {
        [
            "png", "jpg", "webp", "avif", "gif", "bmp", "tiff", "ico", "pdf", "qoi", "tga", "mp4",
            "mp3", "m4a", "wav",
        ][self as usize]
    }

    pub fn from_extension(extension: &str) -> Option<Format> {
        match extension
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "jpeg" | "jfif" => Some(Self::Jpeg),
            "tif" => Some(Self::Tiff),
            other => Self::IMAGES
                .into_iter()
                .chain(Self::MEDIA)
                .find(|format| format.extension() == other),
        }
    }
}

pub const INPUTS: [&str; 15] = [
    "png", "jpg", "jpeg", "jfif", "webp", "avif", "heic", "heif", "gif", "bmp", "tiff", "tif",
    "ico", "qoi", "tga",
];
// Omit "ts" because it is also the TypeScript extension.
pub const VIDEO_INPUTS: [&str; 12] = [
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "mpg", "mpeg", "mts", "m2ts", "3gp",
];

pub const DEFAULT_QUALITY: u8 = 90;
const MAX_PIXELS: u64 = 300_000_000;

fn not_image() -> String {
    tr(
        "This file is not an image that can be opened.",
        "Este arquivo não é uma imagem que dá para abrir.",
        "Este archivo no es una imagen que se pueda abrir.",
    )
    .into()
}

fn corrupt() -> String {
    tr(
        "Incomplete or corrupted image file.",
        "Arquivo de imagem incompleto ou corrompido.",
        "Archivo de imagen incompleto o dañado.",
    )
    .into()
}

fn too_large() -> String {
    tr(
        "Image too large (more than 300 megapixels).",
        "Imagem grande demais (mais de 300 megapixels).",
        "Imagen demasiado grande (más de 300 megapíxeles).",
    )
    .into()
}

fn guarded<T>(
    operation: impl FnOnce() -> Result<T, String> + std::panic::UnwindSafe,
) -> Result<T, String> {
    std::panic::catch_unwind(operation).unwrap_or_else(|_| Err(corrupt()))
}

fn guess(data: &[u8]) -> Option<ImageFormat> {
    if data.starts_with(b"II+\0") || data.starts_with(b"MM\0+") {
        Some(ImageFormat::Tiff)
    } else {
        image::guess_format(data).ok()
    }
}

fn reader(data: &[u8], format: ImageFormat) -> image::ImageReader<Cursor<&[u8]>> {
    let mut reader = image::ImageReader::with_format(Cursor::new(data), format);
    reader.no_limits();
    reader
}

fn area((width, height): (u32, u32)) -> u64 {
    u64::from(width) * u64::from(height)
}

fn check_size(dimensions: (u32, u32)) -> Result<(), String> {
    match area(dimensions) {
        0 => Err(corrupt()),
        n if n > MAX_PIXELS => Err(too_large()),
        _ => Ok(()),
    }
}

fn dimensions(data: &[u8], format: ImageFormat) -> Option<(u32, u32)> {
    if format == ImageFormat::Tiff {
        let info = tiff::read_info(data).ok()?;
        return Some((info.width, info.height));
    }
    reader(data, format).into_dimensions().ok()
}

fn iso_info(data: &[u8]) -> Option<heifer::ImageInfo> {
    (data.len() >= 8
        && guess(data).is_none_or(|format| format == ImageFormat::Avif)
        && !matches!(heifer::check_file_type(data), heifer::FileTypeResult::No))
    .then(|| heifer::read_info(data).ok())
    .flatten()
}

fn is_avif(info: &heifer::ImageInfo) -> bool {
    matches!(&info.major_brand.0, b"avif" | b"avis") || info.item_type.0 == *b"av01"
}

/// Reads the dimensions without decoding pixels.
pub fn pixels(data: &[u8]) -> Option<u64> {
    std::panic::catch_unwind(|| {
        let size = if let Some(info) = iso_info(data) {
            (info.width, info.height)
        } else {
            dimensions(data, guess(data).unwrap_or(ImageFormat::Tga))?
        };
        Some(area(size)).filter(|&count| count != 0)
    })
    .ok()
    .flatten()
}

/// Identifies supported image contents. HEIC has no output format.
pub fn detect(data: &[u8]) -> Option<Format> {
    guarded(|| {
        if let Some(info) = iso_info(data) {
            return Ok(is_avif(&info).then_some(Format::Avif));
        }
        if let Some(format) = guess(data) {
            return Ok(format
                .extensions_str()
                .first()
                .and_then(|ext| Format::from_extension(ext)));
        }
        let decoder = reader(data, ImageFormat::Tga)
            .into_decoder()
            .map_err(|_| corrupt())?;
        check_size(decoder.dimensions())?;
        DynamicImage::from_decoder(decoder).map_err(|_| corrupt())?;
        Ok(Some(Format::Tga))
    })
    .ok()
    .flatten()
}

struct Frames {
    images: Vec<(DynamicImage, u32)>,
    loops: Option<u16>,
    icc: Option<Vec<u8>>,
}

impl Frames {
    fn still(image: DynamicImage, icc: Option<Vec<u8>>) -> Self {
        Self {
            images: vec![(image, 0)],
            loops: None,
            icc,
        }
    }
}

fn animation<'a>(
    decoder: impl AnimationDecoder<'a>,
    icc: Option<Vec<u8>>,
    orientation: Orientation,
) -> Result<Frames, String> {
    let loops = match decoder.loop_count() {
        image::metadata::LoopCount::Infinite => 0,
        image::metadata::LoopCount::Finite(count) => count.get().min(u16::MAX.into()) as u16,
    };
    let mut result = Frames {
        images: vec![],
        loops: Some(loops),
        icc,
    };
    for frame in decoder.into_frames() {
        let frame = frame.map_err(|_| corrupt())?;
        let (num, den) = frame.delay().numer_denom_ms();
        let delay = (f64::from(num) / f64::from(den)).round_ties_even() as u32;
        let mut image = DynamicImage::from(frame.into_buffer());
        image.apply_orientation(orientation);
        result.images.push((image, delay));
    }
    if result.images.is_empty() {
        return Err(corrupt());
    }
    Ok(result)
}

fn heifer_image(image: heifer::Image) -> DynamicImage {
    let (w, h) = (image.width, image.height);
    if image.has_alpha {
        ImageBuffer::<Rgba<u8>, _>::from_raw(w, h, image.to_rgba8())
            .unwrap()
            .into()
    } else {
        image::RgbImage::from_raw(w, h, image.to_rgb8())
            .unwrap()
            .into()
    }
}

fn read_iso(data: &[u8], info: &heifer::ImageInfo, animated: bool) -> Result<Frames, String> {
    check_size((info.width, info.height))?;
    let icc = heifer::read_metadata(data)
        .ok()
        .and_then(|metadata| metadata.icc_profile)
        .filter(|bytes| ColorProfile::new_from_slice(bytes).is_ok());
    let options = heifer::Options::new().with_max_pixels(MAX_PIXELS);
    if info.has_sequence && (animated || !info.has_primary_image) {
        let sequence = heifer::read_sequence(data)
            .map_err(|_| corrupt())?
            .ok_or_else(corrupt)?;
        check_size((sequence.width, sequence.height))?;
        let count = if animated { sequence.frames.len() } else { 1 };
        let images = heifer::decode_sequence_with_options(data, &options).map_err(|_| corrupt())?;
        let images = images
            .zip(sequence.frames)
            .take(count)
            .map(|(image, frame)| {
                let delay = (frame.duration * 1000.0).round_ties_even() as u32;
                Ok((heifer_image(image.map_err(|_| corrupt())?), delay))
            })
            .collect::<Result<_, String>>()?;
        return Ok(Frames {
            images,
            loops: Some(sequence.loop_count),
            icc,
        });
    }
    let image = if icc.is_some() {
        heifer::decode_with_options(data, &options)
    } else {
        heifer::decode_srgb_with_options(data, &options).or_else(|error| match error {
            heifer::Error::Unsupported(_) => heifer::decode_with_options(data, &options),
            _ => Err(error),
        })
    };
    Ok(Frames::still(
        heifer_image(image.map_err(|_| corrupt())?),
        icc,
    ))
}

fn read(data: &[u8], target: Option<Format>) -> Result<Frames, String> {
    let animated = matches!(target, Some(Format::Gif | Format::Webp));
    if let Some(info) = iso_info(data) {
        return read_iso(data, &info, animated && is_avif(&info));
    }
    let guessed = guess(data);
    let format = guessed.unwrap_or(ImageFormat::Tga);
    let invalid = || {
        if guessed.is_some()
            || (data.len() >= 8
                && !matches!(heifer::check_file_type(data), heifer::FileTypeResult::No))
            || [
                &b"\xff\xd8"[..],
                b"\x89PNG",
                b"GIF8",
                b"RIFF",
                b"II*",
                b"MM\0",
            ]
            .iter()
            .any(|prefix| data.starts_with(prefix))
        {
            corrupt()
        } else {
            not_image()
        }
    };
    if format == ImageFormat::Tiff {
        return read_tiff(data, target);
    }
    let mut decoder = reader(data, format).into_decoder().map_err(|_| invalid())?;
    check_size(decoder.dimensions())?;
    let mut icc = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation().map_err(|_| corrupt())?;
    let cursor = Cursor::new(data);
    if animated {
        match format {
            ImageFormat::Gif => {
                let decoder = gif::GifDecoder::new(cursor).map_err(|_| corrupt())?;
                let mut frames = animation(decoder, None, orientation)?;
                if !data
                    .windows(11)
                    .any(|tag| matches!(tag, b"NETSCAPE2.0" | b"ANIMEXTS1.0"))
                {
                    frames.loops = None;
                }
                return Ok(frames);
            }
            ImageFormat::Png => {
                let decoder = png::PngDecoder::with_limits(cursor, image::Limits::no_limits())
                    .map_err(|_| corrupt())?;
                if decoder.is_apng().unwrap_or(false)
                    && let Ok(apng) = decoder.apng()
                    && let Ok(frames) = animation(apng, icc.clone(), orientation)
                {
                    return Ok(frames);
                }
            }
            ImageFormat::WebP => {
                let decoder = webp::WebPDecoder::new(cursor).map_err(|_| corrupt())?;
                if decoder.has_animation() {
                    return animation(decoder, icc, orientation);
                }
            }
            _ => {}
        }
    }
    let cmyk = if format == ImageFormat::Jpeg {
        jpeg_cmyk(data, &mut icc)
    } else {
        None
    };
    let mut image = match cmyk {
        Some(image) => image,
        None => DynamicImage::from_decoder(decoder).map_err(|_| invalid())?,
    };
    image.apply_orientation(orientation);
    Ok(Frames::still(image, icc))
}

fn jpeg_cmyk(data: &[u8], icc: &mut Option<Vec<u8>>) -> Option<DynamicImage> {
    use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let profile = cmyk_profile(icc.as_deref())?;
    *icc = None;
    let options = DecoderOptions::default()
        .set_max_width(65535)
        .set_max_height(65535)
        .jpeg_set_out_colorspace(ColorSpace::CMYK);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    decoder.decode_headers().ok()?;
    let space = decoder.input_colorspace()?;
    if !matches!(space, ColorSpace::CMYK | ColorSpace::YCCK) {
        return None;
    }
    let mut samples = decoder.decode().ok()?;
    let (w, h) = decoder.dimensions()?;
    // Adobe stores inverted ink. Zune returns YCCK as inverted CMYK too.
    if space == ColorSpace::YCCK
        || data
            .windows(9)
            .any(|marker| marker == b"\xff\xee\0\x0eAdobe")
    {
        for sample in &mut samples {
            *sample = 255 - *sample;
        }
    }
    inks_to_srgb(&profile, &samples, w as u32, h as u32)
}

fn cmyk_profile(icc: Option<&[u8]>) -> Option<ColorProfile> {
    ColorProfile::new_from_slice(icc?)
        .ok()
        .filter(|profile| profile.color_space == DataColorSpace::Cmyk)
}

fn inks_to_srgb(profile: &ColorProfile, inks: &[u8], w: u32, h: u32) -> Option<DynamicImage> {
    let transform = profile
        .create_transform_8bit(
            Layout::Rgba,
            &ColorProfile::new_srgb(),
            Layout::Rgb,
            TransformOptions::default(),
        )
        .ok()?;
    let mut rgb = vec![0; inks.len() / 4 * 3];
    transform.transform(inks, &mut rgb).ok()?;
    Some(image::RgbImage::from_raw(w, h, rgb)?.into())
}

fn color(image: &mut DynamicImage, profile: &ColorProfile, preserve: bool) -> bool {
    use image::ColorType::*;
    let kind = image.color();
    let alpha = kind.has_alpha();
    let source = match profile.color_space {
        DataColorSpace::Gray if matches!(kind, L8 | L16) => Layout::Gray,
        DataColorSpace::Gray if matches!(kind, La8 | La16) => Layout::GrayAlpha,
        DataColorSpace::Rgb if matches!(kind, Rgb8 | Rgb16 | Rgba8 | Rgba16) => {
            if preserve {
                return true;
            }
            Layout::Rgba
        }
        _ => return false,
    };
    let (w, h) = image.dimensions();
    let target = if alpha { Layout::Rgba } else { Layout::Rgb };
    let Ok(transform) = profile.create_transform_16bit(
        source,
        &ColorProfile::new_srgb(),
        target,
        TransformOptions::default(),
    ) else {
        return false;
    };
    let input = match source {
        Layout::Gray => image.to_luma16().into_raw(),
        Layout::GrayAlpha => image.to_luma_alpha16().into_raw(),
        _ => image.to_rgba16().into_raw(),
    };
    let mut output = vec![0; w as usize * h as usize * if alpha { 4 } else { 3 }];
    if transform.transform(&input, &mut output).is_ok() {
        let converted = if alpha {
            DynamicImage::ImageRgba16(ImageBuffer::from_raw(w, h, output).unwrap())
        } else {
            DynamicImage::ImageRgb16(ImageBuffer::from_raw(w, h, output).unwrap())
        };
        *image = if kind.bytes_per_pixel() == kind.channel_count() {
            byte_depth(converted)
        } else {
            converted
        };
    }
    false
}

fn on_white(image: DynamicImage) -> image::RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let rgba = image.into_rgba8();
    ImageBuffer::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, alpha] = rgba.get_pixel(x, y).0;
        let alpha = u16::from(alpha);
        image::Rgb(
            [r, g, b]
                .map(|value| ((u16::from(value) * alpha + 255 * (255 - alpha) + 127) / 255) as u8),
        )
    })
}

fn byte_depth(image: DynamicImage) -> DynamicImage {
    match image {
        DynamicImage::ImageLuma16(gray) => image::GrayImage::from_raw(
            gray.width(),
            gray.height(),
            gray.into_raw()
                .into_iter()
                .map(|v| ((u32::from(v) + 128) / 256).min(255) as u8)
                .collect(),
        )
        .unwrap()
        .into(),
        other if other.color().bytes_per_pixel() > other.color().channel_count() => {
            if other.color().has_alpha() {
                other.into_rgba8().into()
            } else {
                other.into_rgb8().into()
            }
        }
        other => other,
    }
}

fn resize(image: &DynamicImage, side: u32) -> Result<DynamicImage, String> {
    let (width, height) = image.dimensions();
    let scale = f64::from(side) / f64::from(width.max(height));
    let dimension = |n| (f64::from(n) * scale).round_ties_even().max(1.0) as u32;
    let (w, h) = (dimension(width), dimension(height));
    let mut dest = DynamicImage::new(w, h, image.color());
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    Resizer::new()
        .resize(image, &mut dest, &options)
        .map_err(|_| corrupt())?;
    Ok(dest)
}

fn jpeg(image: &image::RgbImage, quality: u8, icc: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let max_side = || {
        tr(
            "JPEG sides cannot exceed 65535 pixels.",
            "Os lados de um JPEG não podem exceder 65535 pixels.",
            "Los lados de un JPEG no pueden superar los 65535 píxeles.",
        )
        .to_string()
    };
    let width = u16::try_from(image.width()).map_err(|_| max_side())?;
    let height = u16::try_from(image.height()).map_err(|_| max_side())?;
    let mut data = vec![];
    let mut encoder = jpeg_encoder::Encoder::new(&mut data, quality.clamp(1, 100));
    encoder.set_optimized_huffman_tables(true);
    encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    if let Some(icc) = icc {
        encoder.add_icc_profile(icc).map_err(|_| corrupt())?;
    }
    encoder
        .encode(image.as_raw(), width, height, jpeg_encoder::ColorType::Rgb)
        .map_err(|_| corrupt())?;
    Ok(data)
}

fn pdf(images: Vec<DynamicImage>, quality: u8) -> Result<Vec<u8>, String> {
    let max_side = images
        .iter()
        .map(|image| image.width().max(image.height()))
        .max()
        .unwrap();
    let dpi = (f64::from(max_side) / 11.69).max(72.0);
    let points = |pixels| f64::from(pixels) * 72.0 / dpi;
    let mut data = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = vec![0];
    let mut object = |data: &mut Vec<u8>, head: &str, stream: Option<&[u8]>| {
        offsets.push(data.len());
        writeln!(data, "{} 0 obj\n{head}", offsets.len() - 1).unwrap();
        if let Some(stream) = stream {
            data.extend_from_slice(b"stream\n");
            data.extend_from_slice(stream);
            data.extend_from_slice(b"\nendstream\n");
        }
        data.extend_from_slice(b"endobj\n");
    };
    object(&mut data, "<< /Type /Catalog /Pages 2 0 R >>", None);
    let kids = (0..images.len())
        .map(|i| format!("{} 0 R", 3 + 3 * i))
        .collect::<Vec<_>>()
        .join(" ");
    object(
        &mut data,
        &format!(
            "<< /Type /Pages /Count {} /Kids [ {kids} ] >>",
            images.len()
        ),
        None,
    );
    for (index, image) in images.into_iter().enumerate() {
        let (width, height) = image.dimensions();
        let (w, h) = (points(width), points(height));
        let id = 3 + 3 * index;
        object(
            &mut data,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [ 0 0 {w:?} {h:?} ] /Resources << /XObject << /Im {} 0 R >> >> /Contents {} 0 R >>",
                id + 1,
                id + 2
            ),
            None,
        );
        let jpeg = jpeg(&on_white(image), quality, None)?;
        object(
            &mut data,
            &format!(
                "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>",
                jpeg.len()
            ),
            Some(&jpeg),
        );
        let commands = format!("q\n{w:.8} 0 0 {h:.8} 0 0 cm\n/Im Do\nQ\n");
        object(
            &mut data,
            &format!("<< /Length {} >>", commands.len()),
            Some(commands.as_bytes()),
        );
    }
    let xref = data.len();
    writeln!(data, "xref\n0 {}\n0000000000 65535 f ", offsets.len()).unwrap();
    for offset in &offsets[1..] {
        writeln!(data, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        data,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF",
        offsets.len()
    )
    .unwrap();
    Ok(data)
}

fn icon(image: DynamicImage) -> Result<Vec<u8>, String> {
    let source = DynamicImage::from(image.into_rgba8());
    let side = source.width().max(source.height()).max(16);
    let pad = |image: &DynamicImage, side: u32| {
        let mut square = image::RgbaImage::new(side, side);
        image::imageops::replace(
            &mut square,
            image.as_rgba8().unwrap(),
            ((side - image.width()) / 2).into(),
            ((side - image.height()) / 2).into(),
        );
        DynamicImage::from(square)
    };
    // Large, narrow images should not require a square allocation at full resolution.
    let square = (side <= 4096).then(|| pad(&source, side));
    let mut icons = vec![];
    for size in [16, 24, 32, 48, 64, 128, 256]
        .into_iter()
        .filter(|&size| size <= side)
    {
        let image = match &square {
            Some(square) => resize(square, size)?,
            None => pad(&resize(&source, size)?, size),
        };
        icons.push(
            ico::IcoFrame::with_encoded(
                encode_png(&image, None)?,
                size,
                size,
                image.color().into(),
            )
            .map_err(|_| corrupt())?,
        );
    }
    let mut data = vec![];
    ico::IcoEncoder::new(&mut data)
        .encode_images(&icons)
        .map_err(|_| corrupt())?;
    Ok(data)
}

fn encode_png(image: &DynamicImage, icc: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let mut bytes = vec![];
    let mut encoder = png::PngEncoder::new_with_quality(
        &mut bytes,
        png::CompressionType::Default,
        png::FilterType::Adaptive,
    );
    if let Some(icc) = icc {
        encoder
            .set_icc_profile(icc.to_vec())
            .map_err(|_| corrupt())?;
    }
    encoder
        .write_image(
            image.as_bytes(),
            image.width(),
            image.height(),
            image.color().into(),
        )
        .map_err(|_| corrupt())?;
    Ok(bytes)
}

fn encode(frames: Frames, format: Format, quality: u8, from_tiff: bool) -> Result<Vec<u8>, String> {
    let Frames { images, loops, icc } = frames;
    let mut output = Cursor::new(Vec::new());
    match format {
        Format::Mp4 | Format::Mp3 | Format::M4a | Format::Wav => return Err(not_image()),
        Format::Pdf => {
            return pdf(
                images.into_iter().map(|(image, _)| image).collect(),
                quality,
            );
        }
        Format::Tiff => {
            return encode_tiff(
                images.into_iter().map(|(image, _)| image).collect(),
                icc,
                from_tiff,
            );
        }
        Format::Gif => {
            let mut encoder = gif::GifEncoder::new(output.get_mut());
            let animated = images.len() > 1;
            if let Some(count) = loops.filter(|_| animated) {
                let repeat = if count == 0 {
                    gif::Repeat::Infinite
                } else {
                    gif::Repeat::Finite(count)
                };
                encoder.set_repeat(repeat).map_err(|_| corrupt())?;
            }
            for (image, duration) in images {
                let mut rgba = image.into_rgba8();
                for pixel in rgba.pixels_mut() {
                    pixel.0[3] = if pixel.0[3] < 128 { 0 } else { 255 };
                }
                let delay =
                    image::Delay::from_numer_denom_ms(if animated { duration } else { 0 }, 1);
                encoder
                    .encode_frame(image::Frame::from_parts(rgba, 0, 0, delay))
                    .map_err(|_| corrupt())?;
            }
        }
        Format::Webp | Format::Avif => {
            let codec = if format == Format::Webp {
                heifer::EncodeCodec::WebP
            } else {
                heifer::EncodeCodec::Av1
            };
            let options = heifer::EncodeOptions::new()
                .with_codec(codec)
                .with_speed(heifer::EncodeSpeed::Fast)
                .with_quality(quality)
                .with_loop_count(loops.unwrap_or(1));
            let mut metadata = heifer::Metadata::new();
            metadata.icc_profile = icc;
            let (images, durations): (Vec<_>, Vec<_>) = images
                .into_iter()
                .map(|(image, ms)| (codec_image(image), f64::from(ms) / 1000.0))
                .unzip();
            return if let [image] = images.as_slice() {
                heifer::encode_with_metadata(image, &metadata, &options)
            } else {
                heifer::encode_sequence_with_metadata(&images, &durations, &metadata, &options)
            }
            .map_err(|_| corrupt());
        }
        _ => {
            let (image, _) = images.into_iter().next().ok_or_else(corrupt)?;
            match format {
                Format::Jpeg => return jpeg(&on_white(image), quality, icc.as_deref()),
                Format::Ico => return icon(image),
                Format::Png => return encode_png(&image, icc.as_deref()),
                Format::Bmp => {
                    DynamicImage::from(on_white(image)).write_to(&mut output, ImageFormat::Bmp)
                }
                Format::Qoi if image.color().has_alpha() => {
                    image.into_rgba8().write_to(&mut output, ImageFormat::Qoi)
                }
                Format::Qoi => image.into_rgb8().write_to(&mut output, ImageFormat::Qoi),
                Format::Tga => {
                    let image = if image.color() == image::ColorType::La8 {
                        image.into_rgba8().into()
                    } else {
                        image
                    };
                    tga::TgaEncoder::new(output.get_mut())
                        .disable_rle()
                        .write_image(
                            image.as_bytes(),
                            image.width(),
                            image.height(),
                            image.color().into(),
                        )
                }
                _ => unreachable!(),
            }
            .map_err(|_| corrupt())?;
        }
    }
    Ok(output.into_inner())
}

fn codec_image(image: DynamicImage) -> heifer::Image {
    let kind = image.color();
    let (w, h) = image.dimensions();
    let (depth, samples) = if kind.bytes_per_pixel() > kind.channel_count() {
        (16, image.into_rgba16().into_raw())
    } else {
        (
            8,
            image
                .into_rgba8()
                .into_raw()
                .into_iter()
                .map(u16::from)
                .collect(),
        )
    };
    heifer::Image::new(w, h, depth, kind.has_alpha(), samples)
}

pub fn convert_image(
    data: &[u8],
    format: Format,
    quality: u8,
    max_side: Option<u32>,
) -> Result<Vec<u8>, String> {
    guarded(|| {
        let mut frames = read(data, Some(format))?;
        if frames.images.is_empty() {
            return Err(corrupt());
        }
        let profile = frames
            .icc
            .as_deref()
            .and_then(|bytes| ColorProfile::new_from_slice(bytes).ok());
        let preserve = matches!(
            format,
            Format::Jpeg | Format::Png | Format::Webp | Format::Avif | Format::Tiff
        );
        let mut keep_icc = profile.is_some();
        for (image, _) in &mut frames.images {
            if let Some(profile) = &profile {
                keep_icc &= color(image, profile, preserve);
            }
            if !matches!(format, Format::Png | Format::Tiff) {
                *image = byte_depth(std::mem::take(image));
            }
            if let Some(side) =
                max_side.filter(|&side| side > 0 && side < image.width().max(image.height()))
            {
                *image = resize(image, side)?;
            }
        }
        if !keep_icc {
            frames.icc = None;
        }
        encode(
            frames,
            format,
            quality,
            guess(data) == Some(ImageFormat::Tiff),
        )
    })
}

/// A JPEG in sRGB of at most `max_bytes`.
pub fn fit_image(data: &[u8], max_bytes: usize) -> Result<Vec<u8>, String> {
    guarded(|| {
        let Frames { images, icc, .. } = read(data, None)?;
        let (mut image, _) = images.into_iter().next().ok_or_else(corrupt)?;
        if let Some(profile) = icc.and_then(|icc| ColorProfile::new_from_slice(&icc).ok()) {
            color(&mut image, &profile, false);
        }
        let original = DynamicImage::from(on_white(byte_depth(image)));
        let mut upper = original.width().max(original.height()) + 1;
        let mut lower = 0;
        let mut fallback = vec![];
        let mut reduced = None;
        let too_small = || {
            tr(
                "The size limit is too small, even for a 32-pixel JPEG.",
                "O limite é pequeno demais, até para um JPEG de 32 pixels.",
                "El límite es demasiado pequeño, incluso para un JPEG de 32 píxeles.",
            )
            .into()
        };
        if max_bytes == 0 {
            return Err(too_small());
        }
        loop {
            let current = reduced.as_ref().unwrap_or(&original);
            let side = current.width().max(current.height());
            let rgb = current.as_rgb8().unwrap();
            let mut best = jpeg(rgb, 60, None)?;
            let length = best.len();
            if length <= max_bytes {
                let limit = if reduced.is_none() && data.starts_with(b"\xff\xd8") {
                    max_bytes.min(data.len().max(best.len()))
                } else {
                    max_bytes
                };
                let (mut low, mut high) = (61, 95);
                while low <= high {
                    let quality = (low + high) / 2;
                    let candidate = jpeg(rgb, quality, None)?;
                    if candidate.len() <= limit {
                        best = candidate;
                        low = quality + 1;
                    } else {
                        high = quality - 1;
                    }
                }
                if reduced.is_none() || best.len() as f64 >= 0.8 * max_bytes as f64 {
                    return Ok(best);
                }
                if best.len() > fallback.len() {
                    fallback = best;
                }
                lower = side;
            } else {
                upper = side;
            }
            let next = if lower > 0 {
                if upper - lower <= 1 {
                    return Ok(fallback);
                }
                (lower + upper) / 2
            } else {
                if side <= 32 {
                    break;
                }
                let estimate = f64::from(side) * (max_bytes as f64 / length as f64).sqrt();
                (estimate as u32).min(side - 1).max(32)
            };
            reduced = Some(resize(&original, next)?);
        }
        Err(too_small())
    })
}

fn save_error(error: io::Error) -> String {
    if error.kind() == io::ErrorKind::PermissionDenied {
        tr(
            "No permission to save in this folder.",
            "Sem permissão para gravar nesta pasta.",
            "Sin permiso para guardar en esta carpeta.",
        )
        .into()
    } else {
        error.to_string()
    }
}

pub fn write_new(
    directory: &Path,
    stem: &OsStr,
    extension: &str,
    data: &[u8],
) -> Result<PathBuf, String> {
    write_new_with(directory, stem, extension, |file| file.write_all(data))
}

pub(crate) fn write_new_with(
    directory: &Path,
    stem: &OsStr,
    extension: &str,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> Result<PathBuf, String> {
    let (mut file, target) = create_new(directory, stem, extension)?;
    let result = write(&mut file);
    drop(file);
    if let Err(error) = result {
        let _ = fs::remove_file(&target);
        return Err(save_error(error));
    }
    Ok(target)
}

pub(crate) fn create_new(
    directory: &Path,
    stem: &OsStr,
    extension: &str,
) -> Result<(fs::File, PathBuf), String> {
    for number in 0u64.. {
        let mut name = stem.to_os_string();
        if number != 0 {
            name.push(format!(" ({number})"));
        }
        name.push(".");
        name.push(extension);
        let target = directory.join(name);
        let file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(file) => file,
            Err(error)
                if error.kind() == io::ErrorKind::AlreadyExists
                    || (error.kind() == io::ErrorKind::PermissionDenied
                        && target.symlink_metadata().is_ok()) =>
            {
                continue;
            }
            Err(error) => return Err(save_error(error)),
        };
        return Ok((file, target));
    }
    unreachable!()
}

pub(crate) fn load(source: &Path) -> Result<Vec<u8>, String> {
    if source
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| {
            VIDEO_INPUTS
                .iter()
                .any(|video| ext.eq_ignore_ascii_case(video))
        })
    {
        return Err(not_image());
    }
    fs::read(source).map_err(|error| error.to_string())
}

pub fn convert_file(
    source: &Path,
    format: Format,
    out_dir: Option<&Path>,
    quality: u8,
    max_side: Option<u32>,
) -> Result<PathBuf, String> {
    let data = load(source)?;
    let data = convert_image(&data, format, quality, max_side)?;
    write_new(
        out_dir
            .or_else(|| source.parent())
            .unwrap_or(Path::new(".")),
        source.file_stem().unwrap_or_default(),
        format.extension(),
        &data,
    )
}

pub fn fit_file(
    source: &Path,
    max_bytes: usize,
    out_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let data = load(source)?;
    let data = fit_image(&data, max_bytes)?;
    let label = if max_bytes.is_multiple_of(1_000_000) {
        format!("{} MB", max_bytes / 1_000_000)
    } else {
        let kb = max_bytes as f64 / 1000.0;
        let scientific = format!("{kb:.5e}");
        let (digits, exponent) = scientific.split_once('e').unwrap();
        let exponent = exponent.parse::<i32>().unwrap();
        let number = if exponent >= 6 {
            format!(
                "{}e{exponent:+03}",
                digits.trim_end_matches('0').trim_end_matches('.')
            )
        } else {
            let digits = format!("{kb:.precision$}", precision = (5 - exponent) as usize);
            match digits.split_once('.') {
                Some(_) => digits
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_owned(),
                None => digits,
            }
        };
        format!("{number} KB")
    };
    let mut name = OsString::from(source.file_stem().unwrap_or_default());
    name.push(format!(" ({} {label})", tr("up to", "até", "hasta")));
    write_new(
        out_dir
            .or_else(|| source.parent())
            .unwrap_or(Path::new(".")),
        &name,
        "jpg",
        &data,
    )
}

pub fn is_fit_result(file_name: &str) -> bool {
    [" (up to ", " (até ", " (hasta "]
        .iter()
        .any(|label| file_name.contains(label))
}

/// The decoder turns CMYK into RGB without the ICC profile, but pages marked as RGB keep the four inks.
fn mark_cmyk_as_rgb(data: &[u8], pages: usize) -> Option<Vec<u8>> {
    const PHOTOMETRIC: usize = 262;
    let little = data.starts_with(b"II*\0");
    if !little && !data.starts_with(b"MM\0*") {
        return None;
    }
    let number = |position: usize, length: usize| {
        let bytes = data.get(position..position.checked_add(length)?)?;
        let add = |total, byte: &u8| total << 8 | usize::from(*byte);
        Some(if little {
            bytes.iter().rev().fold(0, add)
        } else {
            bytes.iter().fold(0, add)
        })
    };
    let mut marked = data.to_vec();
    let mut directory = number(4, 4)?;
    for _ in 0..pages {
        let end = directory + 2 + 12 * number(directory, 2)?;
        for entry in (directory + 2..end).step_by(12) {
            if number(entry, 2)? == PHOTOMETRIC && number(entry + 8, 2)? == 5 {
                marked[entry + 8..entry + 10].copy_from_slice(if little {
                    &[2, 0]
                } else {
                    &[0, 2]
                });
            }
        }
        directory = number(end, 4)?;
        if directory == 0 {
            break;
        }
    }
    Some(marked)
}

fn read_tiff(data: &[u8], target: Option<Format>) -> Result<Frames, String> {
    use tiff::{Orientation::*, SampleData::*};
    let mut options = tiff::Options::new();
    options.max_pixels = MAX_PIXELS;
    let mut decoder =
        tiff::Decoder::with_options(Cursor::new(data), &options).map_err(|_| corrupt())?;
    let count = if matches!(target, Some(Format::Pdf | Format::Tiff)) {
        decoder.info().page_count
    } else {
        1
    };
    let orientation = match decoder.info().orientation {
        TopRight => 2,
        BottomRight => 3,
        BottomLeft => 4,
        LeftTop => 5,
        RightTop => 6,
        RightBottom => 7,
        LeftBottom => 8,
        _ => 1,
    };
    let icc = decoder.metadata().ok().and_then(|metadata| metadata.icc);
    let mut inks = cmyk_profile(icc.as_deref())
        .and_then(|profile| Some((profile, mark_cmyk_as_rgb(data, count)?)))
        .and_then(|(profile, data)| {
            Some((
                profile,
                tiff::Decoder::with_options(Cursor::new(data), &options).ok()?,
            ))
        });
    let orientation = Orientation::from_exif(orientation).unwrap();
    let mut images = Vec::with_capacity(count);
    for page in 0..count {
        decoder.set_page(page).map_err(|_| corrupt())?;
        let info = decoder.info();
        let (w, h) = (info.width, info.height);
        check_size((w, h))?;
        let region = tiff::Region {
            x: 0,
            y: 0,
            width: w,
            height: h,
        };
        if info.photometric == tiff::Photometric::Cmyk
            && let Some((profile, decoder)) = &mut inks
            && decoder.set_page(page).is_ok()
            && let Ok(samples) = decoder.decode_samples(region)
            && samples.channels == 4
            && let Some(bytes) = match samples.data {
                U8(v) => Some(v),
                U16(v) => Some(v.into_iter().map(|v| (v >> 8) as u8).collect()),
                _ => None,
            }
            && let Some(mut image) = inks_to_srgb(profile, &bytes, w, h)
        {
            image.apply_orientation(orientation);
            images.push((image, 0));
            continue;
        }
        let samples = decoder.decode_samples(region).map_err(|_| corrupt())?;
        let mut image = match (
            samples.colours,
            samples.channels,
            samples.alpha,
            samples.data,
        ) {
            (1, 1, _, U8(v)) => image::GrayImage::from_raw(w, h, v).unwrap().into(),
            (1, 1, _, U16(v)) => DynamicImage::ImageLuma16(ImageBuffer::from_raw(w, h, v).unwrap()),
            (1, 2, Some(1), U8(v)) => {
                DynamicImage::ImageLumaA8(ImageBuffer::from_raw(w, h, v).unwrap())
            }
            (1, 2, Some(1), U16(v)) => {
                DynamicImage::ImageLumaA16(ImageBuffer::from_raw(w, h, v).unwrap())
            }
            (3, 3, _, U8(v)) => image::RgbImage::from_raw(w, h, v).unwrap().into(),
            (3, 3, _, U16(v)) => DynamicImage::ImageRgb16(ImageBuffer::from_raw(w, h, v).unwrap()),
            (3, 4, Some(3), U8(v)) => image::RgbaImage::from_raw(w, h, v).unwrap().into(),
            (3, 4, Some(3), U16(v)) => {
                DynamicImage::ImageRgba16(ImageBuffer::from_raw(w, h, v).unwrap())
            }
            (1, 1, _, data) => {
                let values: Vec<f64> = match data {
                    I8(v) => v.into_iter().map(f64::from).collect(),
                    I16(v) => v.into_iter().map(f64::from).collect(),
                    I32(v) => v.into_iter().map(f64::from).collect(),
                    I64(v) => v.into_iter().map(|v| v as f64).collect(),
                    U32(v) => v.into_iter().map(f64::from).collect(),
                    U64(v) => v.into_iter().map(|v| v as f64).collect(),
                    F32(v) => v.into_iter().map(f64::from).collect(),
                    F64(v) => v,
                    _ => return Err(corrupt()),
                };
                let (min, max) = values
                    .iter()
                    .copied()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), v| {
                        (min.min(v), max.max(v))
                    });
                let normalize = info.is_float || min < 0.0 || max > 65535.0;
                let span = if max == min { 1.0 } else { max - min };
                let keep_16 = matches!(target, Some(Format::Png | Format::Tiff));
                let scale = if keep_16 { 65535.0 } else { 255.0 };
                let values = values.into_iter().map(|v| {
                    if normalize {
                        (v - min) * scale / span
                    } else if keep_16 {
                        v
                    } else {
                        v / 256.0
                    }
                });
                if keep_16 {
                    let gray = values.map(|v| v.round() as u16).collect();
                    DynamicImage::ImageLuma16(ImageBuffer::from_raw(w, h, gray).unwrap())
                } else {
                    let gray = values.map(|v| v.round() as u8).collect();
                    image::GrayImage::from_raw(w, h, gray).unwrap().into()
                }
            }
            _ => {
                let rgba = decoder.decode::<u8>(region).map_err(|_| corrupt())?;
                let alpha = rgba.has_alpha;
                let image =
                    DynamicImage::from(image::RgbaImage::from_raw(w, h, rgba.data).unwrap());
                if alpha {
                    image
                } else {
                    image.into_rgb8().into()
                }
            }
        };
        image.apply_orientation(orientation);
        images.push((image, 0));
    }
    Ok(Frames {
        images,
        icc,
        loops: None,
    })
}

fn encode_tiff(
    images: Vec<DynamicImage>,
    icc: Option<Vec<u8>>,
    from_tiff: bool,
) -> Result<Vec<u8>, String> {
    let mut options = tiff::EncodeOptions::default();
    if !from_tiff {
        options.compression = tiff::Compression::None;
    }
    options.metadata.icc = icc;
    // encode_pages accepts RGB(A). Keep the native grayscale layout for single images.
    if let [image] = images.as_slice() {
        let samples = match image {
            DynamicImage::ImageLuma8(v) => Some(tiff::SampleData::U8(v.as_raw().clone())),
            DynamicImage::ImageLuma16(v) => Some(tiff::SampleData::U16(v.as_raw().clone())),
            _ => None,
        };
        if let Some(samples) = samples {
            return tiff::encode_samples(
                &tiff::Samples::new(image.width(), image.height(), 1, samples),
                &options,
            )
            .map_err(|_| corrupt());
        }
    }
    let pages: Vec<_> = images.into_iter().map(codec_image).collect();
    tiff::encode_pages(&pages, &options).map_err(|_| corrupt())
}
