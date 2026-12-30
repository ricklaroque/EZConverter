use std::path::Path;
use std::process::{Command, Output};

use image::{Rgb, RgbImage};

fn cli(directory: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ezc"))
        .current_dir(directory)
        .args(arguments)
        .output()
        .unwrap()
}

fn create_png(directory: &Path, name: &str) {
    RgbImage::from_pixel(8, 4, Rgb([0, 0, 255]))
        .save(directory.join(name))
        .unwrap();
}

#[test]
fn converts_case_insensitive_glob_to_output_directory() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    create_png(path, "a.png");
    create_png(path, "b.PNG");
    let result = cli(
        path,
        &[
            "*.png", "-t", "jpg", "-o", "out", "--max", "4", "--lang", "en",
        ],
    );
    let stdout = String::from_utf8(result.stdout).unwrap();
    assert_eq!(result.status.code(), Some(0), "{:?}", result.stderr);
    for (source, destination) in [("a.png", "a.jpg"), ("b.PNG", "b.jpg")] {
        let target = Path::new("out").join(destination);
        assert!(
            stdout
                .lines()
                .any(|line| line == format!("ok  {source} -> {}", target.display()))
        );
        assert_eq!(image::image_dimensions(path.join(target)).unwrap(), (4, 2));
    }
    assert!(result.stderr.is_empty());
}

#[test]
fn accepts_target_spellings_and_treats_existing_brackets_literally() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    create_png(path, "a[1].png");
    create_png(path, "a1.png");
    for (index, target) in [&["--to", "jpg"][..], &["--to=jpg"][..], &["-tjpg"][..]]
        .into_iter()
        .enumerate()
    {
        let out = index.to_string();
        let mut args = vec![
            "a[1].png",
            "--out",
            &out,
            "--quality",
            "100",
            "--lang",
            "en",
        ];
        args.extend_from_slice(target);
        let result = cli(path, &args);
        assert_eq!(result.status.code(), Some(0), "{:?}", result.stderr);
        assert!(path.join(&out).join("a[1].jpg").is_file());
        assert_eq!(path.join(&out).read_dir().unwrap().count(), 1);
    }
}

#[test]
fn reports_failures_and_keeps_converting() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    create_png(path, "good.png");
    std::fs::write(path.join("bad.png"), b"not an image").unwrap();
    let result = cli(
        path,
        &[
            "missing.png",
            "bad.png",
            "good.png",
            "-tjpg",
            "--lang",
            "pt",
        ],
    );
    assert_eq!(result.status.code(), Some(1));
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert!(
        stderr
            .lines()
            .any(|line| line == "erro  missing.png: arquivo não encontrado")
    );
    assert!(
        stderr
            .lines()
            .any(|line| line.starts_with("erro  bad.png: "))
    );
    assert_eq!(
        String::from_utf8(result.stdout).unwrap().trim_end(),
        "ok  good.png -> good.jpg"
    );
    assert!(path.join("good.jpg").is_file());

    let result = cli(path, &["missing.png", "-tjpg", "--lang", "en"]);
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(result.stderr).unwrap().trim_end(),
        "error  missing.png: file not found"
    );
}

#[test]
fn returns_two_for_unmatched_glob_and_invalid_usage() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let result = cli(path, &["*.png", "-tjpg", "--lang", "es"]);
    assert_eq!(result.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(result.stderr).unwrap().trim_end(),
        "error  no se encontraron archivos"
    );
    let result = cli(path, &["a.png", "-tjpg", "-q", "101", "--lang", "es"]);
    assert_eq!(result.status.code(), Some(2));
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("la calidad debe estar entre 1 y 100")
    );
    assert_eq!(cli(path, &["a.png", "--lang", "en"]).status.code(), Some(2));
}

#[test]
fn displays_formats_version_and_localized_menu_help() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    for (args, expected) in [
        (
            &["formats", "--lang", "en"][..],
            "png\njpg\nwebp\navif\ngif\nbmp\ntiff\nico\npdf\nqoi\ntga\nmp4\nmp3\nm4a\nwav",
        ),
        (
            &["--version", "--lang", "en"][..],
            concat!("ezc ", env!("CARGO_PKG_VERSION")),
        ),
    ] {
        let result = cli(path, args);
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout).unwrap().trim_end(),
            expected
        );
    }
    for (args, expected) in [
        (
            &["--help", "--lang", "en"][..],
            "Converts images and videos between formats.",
        ),
        (
            &["menu", "--help", "--lang", "pt"][..],
            "Configura o menu de conversão do Explorer.",
        ),
    ] {
        let result = cli(path, args);
        assert!(result.status.success());
        assert!(String::from_utf8(result.stdout).unwrap().contains(expected));
    }
}

#[cfg(windows)]
#[test]
fn preserves_non_unicode_paths() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let mut source = OsString::from("source");
    source.push(OsString::from_wide(&[0xd800]));
    source.push(".png");
    RgbImage::from_pixel(8, 4, Rgb([0, 0, 255]))
        .save(path.join(&source))
        .unwrap();
    let mut out = OsString::from("out");
    out.push(OsString::from_wide(&[0xd800]));
    let mut option = OsString::from("--out=");
    option.push(&out);
    let result = Command::new(env!("CARGO_BIN_EXE_ezc"))
        .current_dir(path)
        .arg(&source)
        .arg(option)
        .args(["-tjpg", "--lang", "en"])
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(0), "{:?}", result.stderr);
    assert!(path.join(out).join(source).with_extension("jpg").is_file());
}
