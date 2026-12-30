use std::{fs, path::Path};

use ezconverter::{
    batch::{self, Target},
    convert::{self, Format},
    lang::{self, Lang},
    video,
};
use tempfile::TempDir;
use windows::{Media::MediaProperties::MediaEncodingProfile, Storage::StorageFile};
use windows_core::HSTRING;

const SOUND: &[u8] = include_bytes!("sound.mkv");
const MUTE: &[u8] = include_bytes!("mute.mp4");
const STEM: &str = "ação [n] % & 'x'";

fn directory() -> TempDir {
    lang::set(Lang::En);
    tempfile::tempdir().unwrap()
}

fn sound(directory: &Path) -> std::path::PathBuf {
    let path = directory.join(format!("{STEM}.mkv"));
    fs::write(&path, SOUND).unwrap();
    path
}

#[test]
fn converts_video_and_extracts_audio() {
    let root = directory();
    let source = sound(root.path());
    for format in Format::MEDIA {
        let output = video::convert_file(&source, format, None, |percent| {
            assert!((0.0..=100.0).contains(&percent));
            false
        })
        .unwrap()
        .unwrap();
        assert_eq!(output, source.with_extension(format.extension()));
        let data = fs::read(&output).unwrap();
        match format {
            Format::Mp3 => assert!(data.starts_with(b"ID3") || data.starts_with(&[0xff])),
            Format::Wav => assert!(data.starts_with(b"RIFF")),
            Format::Mp4 | Format::M4a => assert_eq!(&data[4..8], b"ftyp"),
            _ => unreachable!(),
        }
        if format == Format::Mp4 {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(output.as_os_str()))
                .unwrap()
                .join()
                .unwrap();
            let video = MediaEncodingProfile::CreateFromFileAsync(&file)
                .unwrap()
                .join()
                .unwrap()
                .Video()
                .unwrap();
            assert_eq!(
                (video.Width().unwrap(), video.Height().unwrap()),
                (320, 240)
            );
            let rate = video.FrameRate().unwrap();
            let fps = f64::from(rate.Numerator().unwrap()) / f64::from(rate.Denominator().unwrap());
            assert!((fps - 30.0).abs() <= 0.1, "{fps} fps");
        }
        assert_eq!(fs::read(&source).unwrap(), SOUND);
    }
}

#[test]
fn reserves_a_new_name_on_collision() {
    let root = directory();
    let source = sound(root.path());
    let first = video::convert_file(&source, Format::Mp3, None, |_| false)
        .unwrap()
        .unwrap();
    let original = fs::read(&first).unwrap();
    let second = video::convert_file(&source, Format::Mp3, None, |_| false)
        .unwrap()
        .unwrap();
    assert_eq!(second, root.path().join(format!("{STEM} (1).mp3")));
    assert!(second.is_file());
    assert_eq!(fs::read(first).unwrap(), original);
}

#[test]
fn reports_silent_and_corrupt_inputs_without_outputs() {
    let root = directory();
    let mute = root.path().join("mute.mp4");
    let corrupt = root.path().join("corrupt.mp4");
    fs::write(&mute, MUTE).unwrap();
    fs::write(&corrupt, b"not a video").unwrap();
    assert_eq!(
        video::convert_file(&mute, Format::Mp3, None, |_| false).unwrap_err(),
        "This video has no sound."
    );
    assert_eq!(
        video::convert_file(&corrupt, Format::Mp3, None, |_| false).unwrap_err(),
        "This video is corrupted or in a format Windows cannot open."
    );
    assert_eq!(root.path().read_dir().unwrap().count(), 2);
}

#[test]
fn cancelling_removes_the_reserved_destination() {
    let root = directory();
    let source = sound(root.path());
    assert_eq!(
        video::convert_file(&source, Format::Mp3, None, |_| true).unwrap(),
        None
    );
    assert_eq!(root.path().read_dir().unwrap().count(), 1);
    assert_eq!(fs::read(source).unwrap(), SOUND);
}

#[test]
fn batch_selects_only_inputs_for_the_target() {
    let root = directory();
    let source = sound(root.path());
    let photo = root.path().join("photo.png");
    image::RgbImage::new(10, 10).save(&photo).unwrap();
    for (format, expected) in [
        (Format::Mp3, source.with_extension("mp3")),
        (Format::Jpeg, photo.with_extension("jpg")),
    ] {
        let outcome = batch::process(
            Target::Format(format),
            &[root.path().into()],
            None,
            |_, total, _| {
                assert_eq!(total, 1);
                false
            },
        );
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(outcome.written, 1);
        assert!(expected.is_file());
    }
    assert_eq!(root.path().read_dir().unwrap().count(), 4);
}

#[test]
fn image_conversion_rejects_video() {
    let root = directory();
    let source = sound(root.path());
    let expected = "This file is not an image that can be opened.";
    assert_eq!(
        convert::convert_file(&source, Format::Jpeg, None, 90, None).unwrap_err(),
        expected
    );
    assert_eq!(
        convert::fit_file(&source, 1000, None).unwrap_err(),
        expected
    );
    let outcome = batch::process(Target::Format(Format::Jpeg), &[source], None, |_, _, _| {
        false
    });
    assert_eq!(outcome.written, 0);
    assert_eq!(outcome.errors, [format!("{STEM}.mkv: {expected}")]);
}
