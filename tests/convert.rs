use std::ffi::OsStr;
use std::fs;
use std::io::Cursor;

use ezconverter::convert::{
    Format, convert_file, convert_image, detect, fit_file, fit_image, is_fit_result, pixels,
    write_new,
};
use ezconverter::lang::{self, Lang};
use image::codecs::{gif, png, webp};
use image::{
    AnimationDecoder, DynamicImage, GenericImageView, ImageDecoder, ImageEncoder, ImageFormat, Rgba,
};

fn load(data: &[u8]) -> DynamicImage {
    if image::guess_format(data).ok() == Some(ImageFormat::Tiff) {
        let samples = heifer_tiff::decode_samples(data).unwrap();
        let (w, h) = (samples.width, samples.height);
        if let (1, heifer_tiff::SampleData::U16(values)) = (samples.channels, samples.data) {
            return DynamicImage::ImageLuma16(image::ImageBuffer::from_raw(w, h, values).unwrap());
        }
        let rgba = heifer_tiff::decode_rgba8(data).unwrap();
        return image::RgbaImage::from_raw(w, h, rgba.data).unwrap().into();
    }
    image::load_from_memory(data).unwrap()
}

fn encoded(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, format).unwrap();
    output.into_inner()
}

fn solid(w: u32, h: u32, color: [u8; 4]) -> DynamicImage {
    image::RgbaImage::from_pixel(w, h, Rgba(color)).into()
}

fn sample() -> Vec<u8> {
    encoded(&solid(40, 30, [255, 0, 0, 255]), ImageFormat::Png)
}

fn convert(data: &[u8], format: Format) -> Vec<u8> {
    convert_image(data, format, 90, None).unwrap_or_else(|error| panic!("{format:?}: {error}"))
}

fn near(actual: &[u8], expected: &[u8], tolerance: u8) {
    assert_eq!(actual.len(), expected.len());
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(&a, &b)| a.abs_diff(b) <= tolerance),
        "{actual:?} differs from {expected:?} by more than {tolerance}"
    );
}

fn contains(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|window| window == needle)
}

fn png_metadata(image: &DynamicImage, icc: Option<Vec<u8>>, exif: Option<Vec<u8>>) -> Vec<u8> {
    let mut output = vec![];
    let mut encoder = png::PngEncoder::new(&mut output);
    if let Some(icc) = icc {
        encoder.set_icc_profile(icc).unwrap();
    }
    if let Some(exif) = exif {
        encoder.set_exif_metadata(exif).unwrap();
    }
    encoder
        .write_image(
            image.as_bytes(),
            image.width(),
            image.height(),
            image.color().into(),
        )
        .unwrap();
    output
}

fn icc(data: &[u8], format: Format) -> Option<Vec<u8>> {
    if format == Format::Tiff {
        return heifer_tiff::read_metadata(data).unwrap().icc;
    }
    if format == Format::Avif {
        return heifer::read_metadata(data).unwrap().icc_profile;
    }
    image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .unwrap()
        .into_decoder()
        .unwrap()
        .icc_profile()
        .unwrap()
}

#[test]
fn gray_depth_and_resize() {
    use heifer_tiff::{ByteOrder, EncodeOptions, SampleData::*, Samples, encode_samples};
    let mut options = EncodeOptions::default();
    let make = |data, options: &EncodeOptions| {
        encode_samples(&Samples::new(3, 1, 1, data), options).unwrap()
    };
    let little = make(U16(vec![0, 32768, 65535]), &options);
    options.byte_order = ByteOrder::Big;
    let big_endian = make(U16(vec![0, 32768, 65535]), &options);
    for data in [
        little,
        big_endian,
        make(U32(vec![0, 100_000, 200_000]), &options),
        make(F64(vec![10.0, 20.0, 30.0]), &options),
        make(I32(vec![-100, 0, 100]), &options),
        make(F32(vec![-100.0, 0.0, 100.0]), &options),
    ] {
        for format in [Format::Png, Format::Tiff, Format::Bmp] {
            let result = load(&convert(&data, format));
            if format == Format::Bmp {
                assert_eq!(result.to_rgb8().get_pixel(1, 0).0, [128; 3]);
            } else {
                assert_eq!(result.as_luma16().unwrap().get_pixel(1, 0).0, [32768]);
            }
            assert_eq!(
                load(&convert_image(&data, format, 90, Some(1)).unwrap()).dimensions(),
                (1, 1)
            );
        }
    }
}

#[test]
fn display_p3_and_invalid_profile() {
    let profile = moxcms::ColorProfile::new_display_p3().encode().unwrap();
    let image = solid(16, 16, [180, 100, 80, 255]);
    let input = png_metadata(&image, Some(profile.clone()), None);
    for format in [
        Format::Jpeg,
        Format::Webp,
        Format::Png,
        Format::Avif,
        Format::Tiff,
    ] {
        assert_eq!(
            icc(&convert(&input, format), format),
            Some(profile.clone()),
            "{format:?}"
        );
    }
    for (result, format) in [
        (convert(&input, Format::Bmp), Format::Bmp),
        (fit_image(&input, 5000).unwrap(), Format::Jpeg),
    ] {
        assert!(icc(&result, format).is_none());
        near(
            &load(&result).to_rgb8().get_pixel(0, 0).0,
            &[192, 95, 74],
            3,
        );
    }
    let invalid = png_metadata(&image, Some(b"broken profile".to_vec()), None);
    assert!(icc(&convert(&invalid, Format::Png), Format::Png).is_none());
}

#[test]
fn lab_profile() {
    let mut options = heifer_tiff::EncodeOptions::default();
    options.metadata.icc = Some(moxcms::ColorProfile::new_lab().encode().unwrap());
    let lab = heifer::Image::filled(2, 2, 8, [128, 0, 0, 255]);
    let mut tiff = heifer_tiff::encode(&lab, &options).unwrap();
    // Change the fixture's photometric tag from RGB (2) to CIELab (8).
    let rgb_tag = [6, 1, 3, 0, 1, 0, 0, 0, 2, 0, 0, 0];
    let offset = tiff
        .windows(rgb_tag.len())
        .position(|tag| tag == rgb_tag)
        .unwrap();
    tiff[offset + 8] = 8;
    let output = convert(&tiff, Format::Png);
    assert!(icc(&output, Format::Png).is_none());
    near(&load(&output).to_rgb8().get_pixel(0, 0).0, &[119; 3], 3);
}

fn png_chunk(output: &mut Vec<u8>, tag: &[u8; 4], bytes: &[u8]) {
    output.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    output.extend_from_slice(tag);
    output.extend_from_slice(bytes);
    let crc = tag.iter().chain(bytes).fold(!0u32, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1))
        })
    });
    output.extend_from_slice(&(!crc).to_be_bytes());
}

fn png_chunks(data: &[u8]) -> impl Iterator<Item = (&[u8; 4], &[u8])> {
    let mut data = &data[8..];
    std::iter::from_fn(move || {
        let len = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
        let chunk = (data.get(4..8)?.try_into().ok()?, data.get(8..8 + len)?);
        data = data.get(12 + len..)?;
        Some(chunk)
    })
}

#[test]
fn icon_and_transparency() {
    let rgba = [200, 90, 40, 128];
    let ico = convert(
        &encoded(&solid(32, 16, rgba), ImageFormat::Png),
        Format::Ico,
    );
    assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 3);
    let result = load(&ico);
    assert_eq!(result.get_pixel(16, 16).0, rgba);
    assert_eq!(result.get_pixel(16, 0).0[3], 0);
    for indexed in [false, true] {
        let color = if indexed { 3 } else { 2 };
        let image = if indexed {
            image::GrayImage::new(4, 4).into()
        } else {
            image::RgbImage::from_pixel(4, 4, image::Rgb([255, 0, 0])).into()
        };
        let data = encoded(&image, ImageFormat::Png);
        let mut input = data[..8].to_vec();
        for (tag, body) in png_chunks(&data) {
            if tag == b"IHDR" {
                let mut header = body.to_vec();
                header[9] = color;
                png_chunk(&mut input, tag, &header);
                if indexed {
                    png_chunk(&mut input, b"PLTE", &[255, 0, 0]);
                }
                png_chunk(
                    &mut input,
                    b"tRNS",
                    if indexed { &[0] } else { &[0, 255, 0, 0, 0, 0] },
                );
            } else {
                png_chunk(&mut input, tag, body);
            }
        }
        for format in [Format::Tiff, Format::Tga] {
            let output = convert(&input, format);
            let result = if format == Format::Tiff {
                load(&output)
            } else {
                image::load_from_memory_with_format(&output, ImageFormat::Tga).unwrap()
            };
            assert_eq!(result.get_pixel(0, 0).0, [255, 0, 0, 0]);
        }
    }
}

fn apng(default_image: bool, broken_animation: bool) -> Vec<u8> {
    let frame = |color| encoded(&solid(16, 16, color), ImageFormat::Png);
    let red = frame([255, 0, 0, 255]);
    let blue = frame([0, 0, 255, 255]);
    let green = frame([0, 255, 0, 255]);
    let mut output = red[..8].to_vec();
    png_chunk(&mut output, b"IHDR", png_chunks(&red).next().unwrap().1);
    png_chunk(&mut output, b"acTL", &[0, 0, 0, 2, 0, 0, 0, 3]);
    let mut sequence = 0u32;
    if default_image {
        for (tag, chunk) in png_chunks(&green).filter(|(tag, _)| *tag == b"IDAT") {
            png_chunk(&mut output, tag, chunk);
        }
    }
    for (index, (data, delay)) in [(&red, 80u16), (&blue, 140)].into_iter().enumerate() {
        let mut control = sequence.to_be_bytes().to_vec();
        sequence += 1;
        for value in [16u32, 16, 0, 0] {
            control.extend_from_slice(&value.to_be_bytes());
        }
        control.extend_from_slice(&delay.to_be_bytes());
        control.extend_from_slice(&1000u16.to_be_bytes());
        control.extend_from_slice(&[0, 0]);
        png_chunk(&mut output, b"fcTL", &control);
        for (tag, chunk) in png_chunks(data).filter(|(tag, _)| *tag == b"IDAT") {
            if index == 0 && !default_image {
                png_chunk(&mut output, tag, chunk);
            } else {
                let mut frame = sequence.to_be_bytes().to_vec();
                sequence += 1;
                frame.extend_from_slice(if broken_animation { b"broken" } else { chunk });
                png_chunk(&mut output, b"fdAT", &frame);
            }
        }
    }
    png_chunk(&mut output, b"IEND", &[]);
    output
}

fn gif_sequence() -> Vec<u8> {
    let mut data = vec![];
    {
        let mut encoder = gif::GifEncoder::new(&mut data);
        encoder.set_repeat(gif::Repeat::Finite(3)).unwrap();
        for (color, delay) in [([255, 0, 0, 255], 80), ([0, 0, 255, 255], 140)] {
            encoder
                .encode_frame(image::Frame::from_parts(
                    solid(16, 16, color).into_rgba8(),
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(delay, 1),
                ))
                .unwrap();
        }
    }
    data
}

fn heifer_options(codec: heifer::EncodeCodec) -> heifer::EncodeOptions {
    heifer::EncodeOptions::new()
        .with_codec(codec)
        .with_speed(heifer::EncodeSpeed::Fast)
        .with_quality(90)
        .with_max_threads(1)
        .with_loop_count(3)
}

fn sequence(codec: heifer::EncodeCodec) -> Vec<u8> {
    heifer::encode_sequence(
        &[
            heifer::Image::filled(16, 16, 8, [255, 0, 0, 255]),
            heifer::Image::filled(16, 16, 8, [0, 0, 255, 255]),
        ],
        &[0.08, 0.14],
        &heifer_options(codec),
    )
    .unwrap()
}

fn assert_animation<'a>(decoder: impl AnimationDecoder<'a>, expected_loop: Option<u32>) {
    if let Some(expected) = expected_loop {
        assert!(
            matches!(decoder.loop_count(), image::metadata::LoopCount::Finite(count) if count.get() == expected)
        );
    }
    let frames = decoder.into_frames().collect_frames().unwrap();
    assert_eq!(frames.len(), 2);
    for (i, frame) in frames.into_iter().enumerate() {
        assert!(frame.buffer().get_pixel(0, 0).0[2 * i] > 245);
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        assert_eq!(numerator / denominator, [80, 140][i]);
    }
}

#[test]
fn animation_and_apng_default_image() {
    let fallback = convert(&apng(true, true), Format::Gif);
    assert_eq!(load(&fallback).get_pixel(0, 0).0, [0, 255, 0, 255]);
    for (data, avif) in [
        (gif_sequence(), false),
        (sequence(heifer::EncodeCodec::WebP), false),
        (apng(false, false), false),
        (apng(true, false), false),
        (sequence(heifer::EncodeCodec::Av1), true),
    ] {
        assert!(contains(&convert(&data, Format::Pdf), b"/Count 1"));
        let gif = convert(&data, Format::Gif);
        let webp = convert(&data, Format::Webp);
        let loops = (!avif).then_some(3);
        assert_animation(gif::GifDecoder::new(Cursor::new(gif)).unwrap(), loops);
        assert_animation(webp::WebPDecoder::new(Cursor::new(webp)).unwrap(), loops);
    }
    assert_eq!(
        load(&convert(&apng(true, false), Format::Png))
            .get_pixel(0, 0)
            .0,
        [0, 255, 0, 255]
    );
}

#[test]
fn tiff_pages_and_mpo() {
    let data = heifer_tiff::encode_pages(
        &[
            heifer::Image::filled(40, 30, 8, [255, 0, 0, 255]),
            heifer::Image::filled(40, 30, 8, [0, 0, 255, 255]),
        ],
        &heifer_tiff::EncodeOptions::default(),
    )
    .unwrap();
    assert!(contains(&convert(&data, Format::Pdf), b"/Count 2"));
    let output = convert(&data, Format::Tiff);
    assert_eq!(heifer_tiff::page_count(&output).unwrap(), 2);
    assert_eq!(
        heifer_tiff::read_info(&output).unwrap().compression,
        heifer_tiff::Compression::Lzw
    );
    let pages = heifer_tiff::decode_all(&output).unwrap();
    near(&pages[0].to_rgb8()[..3], &[255, 0, 0], 0);
    near(&pages[1].to_rgb8()[..3], &[0, 0, 255], 0);
    let mut mpo = convert(&sample(), Format::Jpeg);
    mpo.splice(2..2, b"\xff\xe2\0\x06MPF\0".iter().copied());
    mpo.extend_from_slice(&convert(
        &encoded(&solid(40, 30, [0, 0, 255, 255]), ImageFormat::Png),
        Format::Jpeg,
    ));
    let result = convert(&mpo, Format::Gif);
    let frames = gif::GifDecoder::new(Cursor::new(result))
        .unwrap()
        .into_frames()
        .collect_frames()
        .unwrap();
    assert_eq!(frames.len(), 1);
    assert!(frames[0].buffer().get_pixel(0, 0).0[0] > 250);
}

fn noise(w: u32, h: u32, contrast: f64) -> DynamicImage {
    let mut state = 79u32;
    image::GrayImage::from_fn(w, h, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let u = (f64::from(state) + 1.0) / (f64::from(u32::MAX) + 2.0);
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let angle = f64::from(state) / f64::from(u32::MAX) * std::f64::consts::TAU;
        image::Luma([
            (128.0 + (-2.0 * u.ln()).sqrt() * angle.cos() * contrast).clamp(0.0, 255.0) as u8,
        ])
    })
    .into()
}

#[test]
fn pdf_quality_and_size() {
    let data = encoded(&noise(100, 1169, 60.0), ImageFormat::Png);
    let pdf = convert_image(&data, Format::Pdf, 95, None).unwrap();
    assert!(pdf.len() > convert_image(&data, Format::Pdf, 20, None).unwrap().len());
    assert!(contains(&pdf, b"/MediaBox [ 0 0 72.0 841.68"));
    let tail = std::str::from_utf8(&pdf[pdf.len() - 24..]).unwrap();
    let offset: usize = tail.lines().rev().nth(1).unwrap().parse().unwrap();
    assert_eq!(&pdf[offset..offset + 4], b"xref");
}

#[test]
fn thumbnail_averages_pixels_and_never_upscales() {
    let original = encoded(
        &image::GrayImage::from_raw(2, 1, vec![0, 255])
            .unwrap()
            .into(),
        ImageFormat::Png,
    );
    for indexed in [false, true] {
        // A one-bit scanline containing a black and a white pixel.
        let mut data = original[..8].to_vec();
        let mut header = png_chunks(&original).next().unwrap().1.to_vec();
        header[8] = 1;
        header[9] = if indexed { 3 } else { 0 };
        png_chunk(&mut data, b"IHDR", &header);
        if indexed {
            png_chunk(&mut data, b"PLTE", &[0, 0, 0, 255, 255, 255]);
        }
        let row = encoded(
            &image::GrayImage::from_raw(1, 1, vec![64]).unwrap().into(),
            ImageFormat::Png,
        );
        for (tag, body) in png_chunks(&row).skip(1) {
            png_chunk(&mut data, tag, body);
        }
        let output = convert_image(&data, Format::Png, 90, Some(1)).unwrap();
        near(&load(&output).to_luma8().get_pixel(0, 0).0, &[128], 1);
    }
    for (w, h, expected) in [(400, 200, (100, 50)), (50, 50, (50, 50))] {
        let data = encoded(&solid(w, h, [255, 0, 0, 255]), ImageFormat::Png);
        assert_eq!(
            load(&convert_image(&data, Format::Png, 90, Some(100)).unwrap()).dimensions(),
            expected
        );
    }
    let alpha = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 0, 255, 0]).unwrap();
    let data = encoded(&alpha.into(), ImageFormat::Png);
    near(
        &load(&convert_image(&data, Format::Png, 90, Some(1)).unwrap())
            .get_pixel(0, 0)
            .0,
        &[255, 0, 0, 128],
        1,
    );
}

fn heic() -> Vec<u8> {
    heifer::encode(
        &heifer::Image::filled(40, 30, 8, [240, 32, 16, 255]),
        &heifer_options(heifer::EncodeCodec::Hevc),
    )
    .unwrap()
}

#[test]
fn supported_encodings_and_truncation() {
    lang::set(Lang::Pt);
    let source = sample();
    for format in Format::IMAGES {
        let output = convert(&source, format);
        match format {
            Format::Pdf => assert!(output.starts_with(b"%PDF")),
            _ => assert_eq!(detect(&output), Some(format)),
        }
        if format != Format::Pdf {
            assert!(pixels(&output).is_some(), "{format:?}");
            assert!(
                convert_image(&output[..output.len() / 2], Format::Png, 90, None).is_err(),
                "{format:?}"
            );
        }
    }
    let data = heic();
    assert_eq!(detect(&data), None);
    assert_eq!(pixels(&data), Some(1200));
    near(
        &load(&convert(&data, Format::Png))
            .to_rgb8()
            .get_pixel(0, 0)
            .0,
        &[240, 32, 16],
        4,
    );
    assert!(
        convert_image(&data[..16], Format::Png, 90, None)
            .unwrap_err()
            .contains("incompleto ou corrompido")
    );
}

#[test]
fn read_errors_and_format_aliases() {
    lang::set(Lang::Pt);
    let png = sample();
    let mut oversized = png[..8].to_vec();
    let mut header = png_chunks(&png).next().unwrap().1.to_vec();
    header[..4].copy_from_slice(&30_001u32.to_be_bytes());
    header[4..8].copy_from_slice(&10_000u32.to_be_bytes());
    png_chunk(&mut oversized, b"IHDR", &header);
    oversized.extend_from_slice(&png[33..]);
    assert_eq!(pixels(&oversized), Some(300_010_000));
    assert!(
        convert_image(&oversized, Format::Png, 90, None)
            .unwrap_err()
            .contains("300 megapixels")
    );
    assert!(
        convert_image(&png[..png.len() - 40], Format::Jpeg, 90, None)
            .unwrap_err()
            .contains("incompleto ou corrompido")
    );
    assert!(
        convert_image(&[b'x'; 20], Format::Png, 90, None)
            .unwrap_err()
            .contains("não é uma imagem")
    );
    assert_eq!(Format::from_extension("xyz"), None);
    assert_eq!(Format::from_extension(".JfIf"), Some(Format::Jpeg));
    assert_eq!(Format::from_extension(".TIF"), Some(Format::Tiff));
}

#[test]
fn fit_noise_and_never_grows_jpeg() {
    let data = encoded(&noise(3000, 2000, 80.0), ImageFormat::Bmp);
    for limit in [70_000, 100_000, 500_000, 2_000_000] {
        let size = fit_image(&data, limit).unwrap().len();
        assert!(
            (limit * 4 / 5..=limit).contains(&size),
            "{size} for {limit}"
        );
    }
    let data = convert_image(
        &encoded(&noise(600, 400, 40.0), ImageFormat::Png),
        Format::Jpeg,
        80,
        None,
    )
    .unwrap();
    let result = fit_image(&data, 5_000_000).unwrap();
    assert!(result.len() <= data.len());
    assert_eq!(load(&result).dimensions(), (600, 400));
}

fn exif_orientation() -> Vec<u8> {
    b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec()
}

#[test]
fn fit_small_and_metadata() {
    lang::set(Lang::Pt);
    let data = png_metadata(&solid(30, 20, [0; 4]), None, Some(exif_orientation()));
    let result = fit_image(&data, 100_000).unwrap();
    assert_eq!(load(&result).dimensions(), (20, 30));
    assert_eq!(load(&result).to_rgb8().get_pixel(0, 0).0, [255; 3]);
    assert!(!contains(&result, b"Exif\0\0"));
    let error = fit_image(&data, 10).unwrap_err();
    assert_eq!(
        error,
        "O limite é pequeno demais, até para um JPEG de 32 pixels."
    );
    let mut jpeg = convert(&sample(), Format::Jpeg);
    jpeg.splice(2..2, b"\xff\xfe\0\x08SECRET".iter().copied());
    let mut exif = b"Exif\0\0".to_vec();
    exif.extend_from_slice(&exif_orientation());
    exif.extend_from_slice(b"MARCA-SECRETA");
    let mut segment = vec![0xff, 0xe1];
    segment.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    segment.extend(exif);
    jpeg.splice(2..2, segment);
    for format in Format::IMAGES {
        let output = convert(&jpeg, format);
        assert!(!contains(&output, b"SECRET"), "{format:?}");
        assert!(!contains(&output, b"Exif\0\0"), "{format:?}");
    }
    assert!(!contains(&fit_image(&jpeg, 5000).unwrap(), b"SECRET"));
}

#[test]
fn white_background() {
    let image = image::RgbaImage::from_fn(20, 10, |x, _| {
        Rgba(if x < 10 { [255, 0, 0, 255] } else { [0; 4] })
    });
    let data = encoded(&image.into(), ImageFormat::Png);
    for format in [Format::Jpeg, Format::Bmp] {
        let result = load(&convert_image(&data, format, 100, None).unwrap());
        near(&result.to_rgb8().get_pixel(19, 5).0, &[255; 3], 15);
    }
}

#[test]
fn filenames_and_no_overwrite() {
    lang::set(Lang::Pt);
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("a.png");
    let original = sample();
    fs::write(&source, &original).unwrap();
    let first = fit_file(&source, 100_000, None).unwrap();
    assert_eq!(first.file_name().unwrap(), "a (até 100 KB).jpg");
    fs::write(&first, b"original").unwrap();
    assert_eq!(
        fit_file(&source, 100_000, None)
            .unwrap()
            .file_name()
            .unwrap(),
        "a (até 100 KB) (1).jpg"
    );
    assert_eq!(fs::read(first).unwrap(), b"original");
    assert_eq!(
        fit_file(&source, 2_000_000, None)
            .unwrap()
            .file_name()
            .unwrap(),
        "a (até 2 MB).jpg"
    );
    for name in [
        "a (up to 100 KB).jpg",
        "a (até 100 KB).jpg",
        "a (hasta 100 KB).jpg",
    ] {
        assert!(is_fit_result(name));
    }
    assert!(!is_fit_result("a.jpg"));
    fs::write(directory.path().join("a.jpg"), b"existing").unwrap();
    assert_eq!(
        convert_file(&source, Format::Jpeg, Some(directory.path()), 90, None)
            .unwrap()
            .file_name()
            .unwrap(),
        "a (1).jpg"
    );
    assert_eq!(
        fs::read(directory.path().join("a.jpg")).unwrap(),
        b"existing"
    );
    assert_eq!(fs::read(&source).unwrap(), original);
    assert!(write_new(&source, OsStr::new("a"), "jpg", b"").is_err());
    fs::create_dir(directory.path().join("occupied.jpg")).unwrap();
    let result = write_new(directory.path(), OsStr::new("occupied"), "jpg", b"next").unwrap();
    assert_eq!(result.file_name().unwrap(), "occupied (1).jpg");
}

#[cfg(windows)]
#[test]
fn non_unicode_output_stem() {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let directory = tempfile::tempdir().unwrap();
    let stem = std::ffi::OsString::from_wide(&[u16::from(b'a'), 0xd800]);
    let path = write_new(directory.path(), &stem, "png", &sample()).unwrap();
    assert_eq!(
        path.file_stem().unwrap().encode_wide().collect::<Vec<_>>(),
        [97, 0xd800]
    );
    let output = convert_file(&path, Format::Jpeg, None, 90, None).unwrap();
    assert_eq!(output.file_stem().unwrap(), stem);
}

// Compile the private filesystem seam here to inject write faults after a real create_new.
#[allow(dead_code)]
#[path = "../src/convert.rs"]
mod write_faults;

#[test]
fn partial_write_preserves_existing_file_and_reports_permission() {
    use std::io::{self, Write};

    lang::set(Lang::Pt);
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("a.png");
    let existing = directory.path().join("a.jpg");
    fs::write(&source, sample()).unwrap();
    fs::write(&existing, b"original").unwrap();
    for (kind, message) in [
        (io::ErrorKind::StorageFull, "disk full"),
        (
            io::ErrorKind::PermissionDenied,
            "Sem permissão para gravar nesta pasta.",
        ),
    ] {
        let error =
            write_faults::write_new_with(directory.path(), OsStr::new("a"), "jpg", |file| {
                file.write_all(b"partial")?;
                Err(io::Error::new(kind, "disk full"))
            })
            .unwrap_err();
        assert_eq!(error, message);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
        assert_eq!(fs::read(&existing).unwrap(), b"original");
        assert!(source.exists());
    }
}

#[test]
fn jpeg_dimension_limit_and_wide_icon() {
    lang::set(Lang::Pt);
    let data = encoded(&solid(65_536, 1, [255, 0, 0, 255]), ImageFormat::Png);
    assert_eq!(pixels(&data), Some(65_536));
    assert!(
        convert_image(&data, Format::Jpeg, 90, None)
            .unwrap_err()
            .contains("65535")
    );
    assert_eq!(load(&convert(&data, Format::Ico)).dimensions(), (256, 256));
}

#[test]
fn cmyk_uses_the_embedded_profile() {
    use moxcms::{
        ColorProfile, DataColorSpace, Layout, LutMultidimensionalType, LutStore, LutWarehouse,
        Matrix3d, ToneReprCurve, TransformOptions, Vector3d,
    };

    let mut profile = ColorProfile::new_lab();
    profile.color_space = DataColorSpace::Cmyk;
    let mut grid_points = [0; 16];
    grid_points[..4].fill(2);
    profile.lut_a_to_b_perceptual = Some(LutWarehouse::Multidimensional(LutMultidimensionalType {
        num_input_channels: 4,
        num_output_channels: 3,
        grid_points,
        clut: Some(LutStore::Store8(
            (0..16u8)
                .flat_map(|corner| [175 - (corner & 1) * 60, 128, 128])
                .collect(),
        )),
        a_curves: vec![ToneReprCurve::Lut(vec![]); 4],
        b_curves: vec![ToneReprCurve::Lut(vec![]); 3],
        m_curves: vec![],
        matrix: Matrix3d::IDENTITY,
        bias: Vector3d::default(),
    }));
    let icc_bytes = profile.encode().unwrap();
    let mut expected = [0; 3];
    ColorProfile::new_from_slice(&icc_bytes)
        .unwrap()
        .create_transform_8bit(
            Layout::Rgba,
            &ColorProfile::new_srgb(),
            Layout::Rgb,
            TransformOptions::default(),
        )
        .unwrap()
        .transform(&[0, 0, 0, 96], &mut expected)
        .unwrap();
    use jpeg_encoder::ColorType::{Cmyk, CmykAsYcck};
    for kind in [Cmyk, CmykAsYcck] {
        let mut data = vec![];
        let mut encoder = jpeg_encoder::Encoder::new(&mut data, 100);
        encoder.add_icc_profile(&icc_bytes).unwrap();
        encoder
            .encode(&[0, 0, 0, 96].repeat(64), 8, 8, kind)
            .unwrap();
        let result = convert(&data, Format::Png);
        assert!(icc(&result, Format::Png).is_none());
        near(&load(&result).to_rgb8().get_pixel(0, 0).0, &expected, 1);
    }

    for little in [true, false] {
        let short = |v: u16| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let long = |v: u32| {
            if little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        };
        let mut data = if little { b"II*\0" } else { b"MM\0*" }.to_vec();
        data.extend(long(8));
        data.extend(short(10));
        let end = 8 + 2 + 10 * 12 + 4;
        // 8x8 uncompressed CMYK: the four bit depths, one strip and the ICC profile.
        for (tag, kind, count, value) in [
            (256, 4, 1, 8),
            (257, 4, 1, 8),
            (258, 3, 4, end),
            (259, 3, 1, 1),
            (262, 3, 1, 5),
            (273, 4, 1, end + 8),
            (277, 3, 1, 4),
            (278, 4, 1, 8),
            (279, 4, 1, 256),
            (34675, 7, icc_bytes.len() as u32, end + 8 + 256),
        ] {
            data.extend([short(tag), short(kind)].concat());
            data.extend(long(count));
            if kind == 3 && count == 1 {
                data.extend([short(value as u16), [0; 2]].concat());
            } else {
                data.extend(long(value));
            }
        }
        data.extend(long(0));
        data.extend(short(8).repeat(4));
        data.extend([0, 0, 0, 96].repeat(64));
        data.extend(&icc_bytes);
        let result = convert(&data, Format::Png);
        assert!(icc(&result, Format::Png).is_none());
        near(&load(&result).to_rgb8().get_pixel(0, 0).0, &expected, 1);
    }
}

#[test]
fn tga_is_uncompressed() {
    let output = convert(&sample(), Format::Tga);
    assert_eq!(output[2], 2);
    assert_eq!(
        image::load_from_memory_with_format(&output, ImageFormat::Tga)
            .unwrap()
            .to_rgba8(),
        load(&sample()).to_rgba8()
    );
}

#[test]
fn png_and_icon_use_adaptive_compression() {
    let image = solid(32, 32, [200, 90, 40, 128]);
    let mut expected = vec![];
    png::PngEncoder::new_with_quality(
        &mut expected,
        png::CompressionType::Default,
        png::FilterType::Adaptive,
    )
    .write_image(image.as_bytes(), 32, 32, image.color().into())
    .unwrap();
    let source = encoded(&image, ImageFormat::Png);
    assert_eq!(convert(&source, Format::Png), expected);
    let icon = convert(&source, Format::Ico);
    assert!(contains(&icon, &expected));
}

#[test]
fn gif_alpha_threshold() {
    let source = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 127, 255, 0, 0, 128]).unwrap();
    let output = load(&convert(
        &encoded(&source.into(), ImageFormat::Png),
        Format::Gif,
    ));
    assert_eq!(output.get_pixel(0, 0).0[3], 0);
    assert_eq!(output.get_pixel(1, 0).0, [255, 0, 0, 255]);
}

#[test]
fn single_gif_frame_has_no_delay() {
    let mut input = vec![];
    gif::GifEncoder::new(&mut input)
        .encode_frame(image::Frame::from_parts(
            solid(16, 16, [255, 0, 0, 255]).into_rgba8(),
            0,
            0,
            image::Delay::from_numer_denom_ms(120, 1),
        ))
        .unwrap();
    let output = convert(&input, Format::Gif);
    let frames = gif::GifDecoder::new(Cursor::new(output))
        .unwrap()
        .into_frames()
        .collect_frames()
        .unwrap();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].delay().numer_denom_ms().0, 0);
}
