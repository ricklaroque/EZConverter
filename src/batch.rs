//! Expands a shell selection and converts it on a bounded pool.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    convert::{self, Format},
    lang::tr,
    menu::SIZES,
    ui, video,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Format(Format),
    Size(usize),
    AskSize,
}

pub fn parse_verb(verb: &str) -> Option<(Target, bool)> {
    let (order, target) = verb.split_at_checked(2)?;
    if !order.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (target, pick) = target
        .strip_suffix("-pick")
        .map_or((target, false), |target| (target, true));
    let target = if target == "other" {
        Target::AskSize
    } else if let Some(kb) = target.strip_suffix("kb") {
        let size = SIZES.into_iter().find(|size| size.to_string() == kb)?;
        Target::Size(size * 1000)
    } else {
        Target::Format(
            Format::IMAGES
                .into_iter()
                .chain(Format::MEDIA)
                .find(|format| format.extension() == target)?,
        )
    };
    Some((target, pick))
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn inputs(path: &Path, target: Target, out: Option<&Path>) -> std::io::Result<Vec<PathBuf>> {
    let mut files = vec![];
    if path.is_dir() {
        let allowed: &[&str] = if matches!(target, Target::Format(format) if format.is_media()) {
            &convert::VIDEO_INPUTS
        } else {
            &convert::INPUTS
        };
        for entry in path.read_dir()? {
            let file = entry?.path();
            if allowed.contains(&extension(&file).as_str())
                && file.is_file()
                && !(matches!(target, Target::Size(_))
                    && file
                        .file_name()
                        .is_some_and(|name| convert::is_fit_result(&name.to_string_lossy())))
            {
                files.push(file);
            }
        }
        files.sort();
    } else {
        files.push(path.to_owned());
    }
    if let Target::Format(format) = target
        && out.is_none()
    {
        files.retain(|file| Format::from_extension(&extension(file)) != Some(format));
    }
    Ok(files)
}

fn convert_one(
    source: &Path,
    target: Target,
    out: Option<&Path>,
    large: &Mutex<()>,
    cancelled: &AtomicBool,
    running: &AtomicUsize,
) -> Result<bool, String> {
    if let Target::Format(format) = target
        && format.is_media()
    {
        let _guard = (format == Format::Mp4)
            .then(|| large.lock().unwrap_or_else(|poison| poison.into_inner()));
        if cancelled.load(Relaxed) {
            return Ok(false);
        }
        let mut previous = 0;
        let result = video::convert_file(source, format, out, |percent| {
            let percent = percent as usize;
            if percent >= previous {
                running.fetch_add(percent - previous, Relaxed);
            } else {
                running.fetch_sub(previous - percent, Relaxed);
            }
            previous = percent;
            cancelled.load(Relaxed)
        });
        running.fetch_sub(previous, Relaxed);
        return result.map(|path| path.is_some());
    }
    let data = convert::load(source)?;
    let pixels = convert::pixels(&data);
    let _guard = pixels
        .filter(|&pixels| pixels > 24_000_000)
        .map(|_| large.lock().unwrap_or_else(|poison| poison.into_inner()));
    if cancelled.load(Relaxed) {
        return Ok(false);
    }
    match target {
        Target::Size(bytes) => convert::fit_file(source, bytes, out)?,
        Target::Format(format) if pixels.is_some() && convert::detect(&data) == Some(format) => {
            let directory =
                out.unwrap_or_else(|| source.parent().unwrap_or_else(|| Path::new(".")));
            convert::write_new(
                directory,
                source.file_stem().unwrap_or_default(),
                format.extension(),
                &data,
            )?
        }
        Target::Format(format) => {
            convert::convert_file(source, format, out, convert::DEFAULT_QUALITY, None)?
        }
        Target::AskSize => unreachable!("resolve the size before starting workers"),
    };
    Ok(true)
}

#[derive(Default)]
pub struct Outcome {
    pub written: usize,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

fn file_error(path: &Path, error: impl std::fmt::Display) -> String {
    format!(
        "{}: {error}",
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
    )
}

/// Processes a selection without windows. The callback runs on the calling
/// thread, including while workers are busy. Return true to cancel pending work.
pub fn process(
    target: Target,
    paths: &[PathBuf],
    out: Option<&Path>,
    mut progress: impl FnMut(usize, usize, usize) -> bool,
) -> Outcome {
    assert!(
        target != Target::AskSize,
        "resolve the size before processing"
    );
    let mut outcome = Outcome::default();
    let mut files = Vec::new();
    for path in paths {
        match inputs(path, target, out) {
            Ok(inputs) => files.extend(inputs),
            Err(error) => outcome.errors.push(file_error(path, error)),
        }
    }
    let total = files.len();
    if total == 0 {
        return outcome;
    }
    if progress(0, total, 0) {
        outcome.cancelled = true;
        return outcome;
    }

    let running = AtomicUsize::new(0);
    let next = AtomicUsize::new(0);
    let cancel = AtomicBool::new(false);
    let large = Mutex::new(());
    thread::scope(|scope| {
        let (send, receive) = mpsc::channel();
        for _ in 0..4 {
            let send = send.clone();
            let (next, cancel, large, files, running) = (&next, &cancel, &large, &files, &running);
            scope.spawn(move || {
                while !cancel.load(Relaxed) {
                    let Some(file) = files.get(next.fetch_add(1, Relaxed)) else {
                        break;
                    };
                    if cancel.load(Relaxed) {
                        break;
                    }
                    let result = convert_one(file, target, out, large, cancel, running)
                        .map_err(|error| file_error(file, error));
                    if send.send(result).is_err() {
                        break;
                    }
                }
            });
        }
        drop(send);

        let mut done = 0;
        loop {
            match receive.recv_timeout(Duration::from_millis(40)) {
                Ok(Ok(true)) => {
                    done += 1;
                    outcome.written += 1;
                }
                Ok(Err(error)) => {
                    done += 1;
                    outcome.errors.push(error);
                }
                Ok(Ok(false)) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if !outcome.cancelled && progress(done, total, running.load(Relaxed)) {
                cancel.store(true, Relaxed);
                outcome.cancelled = true;
            }
        }
    });
    outcome
}

pub fn run(target: Target, pick: bool, paths: Vec<PathBuf>) -> i32 {
    let target = match target {
        Target::AskSize => match ui::pick_size() {
            Ok(Some(kb)) => Target::Size(kb as usize * 1000),
            Ok(None) => return 0,
            Err(error) => return show_error(error),
        },
        target => target,
    };
    let out = if pick {
        let initial = paths
            .first()
            .and_then(|path| {
                if path.is_dir() {
                    Some(path.as_path())
                } else {
                    path.parent()
                }
            })
            .unwrap_or_else(|| Path::new("."));
        match ui::pick_folder(initial) {
            Ok(Some(path)) => Some(path),
            Ok(None) => return 0,
            Err(error) => return show_error(error),
        }
    } else {
        None
    };

    let mut progress = None;
    let mut progress_error = None;
    let started = Instant::now();
    let mut outcome = process(target, &paths, out.as_deref(), |done, total, running| {
        if done == total || started.elapsed() < Duration::from_secs(1) {
            return false;
        }
        let updated = (|| {
            if progress.is_none() {
                progress = Some(ui::Progress::new()?);
            }
            progress.as_mut().unwrap().update(done, total, running)
        })();
        match updated {
            Ok(false) => false,
            Ok(true) => {
                progress = None;
                true
            }
            Err(error) => {
                progress_error = Some(error);
                true
            }
        }
    });
    drop(progress);

    if let Some(error) = progress_error {
        outcome.errors.push(error.to_string());
    }
    if outcome.written > 0
        && let Some(out) = out
        && let Err(error) = ui::open_folder(&out)
    {
        outcome.errors.push(error.to_string());
    }
    if !outcome.errors.is_empty() {
        let more = outcome.errors.len().saturating_sub(15);
        outcome.errors.truncate(15);
        if more > 0 {
            outcome.errors.push(
                tr("... and {n} more", "... e mais {n}", "... y {n} más")
                    .replace("{n}", &more.to_string()),
            );
        }
        ui::message(&outcome.errors.join("\n"), true);
        return 1;
    }
    if outcome.written == 0 && !outcome.cancelled {
        ui::message(
            tr(
                "No files to convert here.",
                "Nenhum arquivo para converter aqui.",
                "No hay archivos para convertir aquí.",
            ),
            false,
        );
    }
    0
}

fn show_error(error: windows_core::Error) -> i32 {
    ui::message(&error.to_string(), true);
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use std::fs;

    #[test]
    fn parses_ordered_verbs() {
        assert_eq!(
            parse_verb("00jpg"),
            Some((Target::Format(Format::Jpeg), false))
        );
        assert_eq!(
            parse_verb("00jpg-pick"),
            Some((Target::Format(Format::Jpeg), true))
        );
        assert_eq!(parse_verb("03500kb"), Some((Target::Size(500_000), false)));
        assert_eq!(parse_verb("07other"), Some((Target::AskSize, false)));
        for invalid in [
            "jpg", "0", "ájpg", "abjpg", "01x", "00-1kb", "00999kb", "01JPG",
        ] {
            assert_eq!(parse_verb(invalid), None, "{invalid}");
        }
    }

    fn image(path: &Path) {
        RgbImage::from_pixel(40, 30, Rgb([200, 25, 50]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn expands_only_first_level_and_reports_bad_inputs() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("nested");
        fs::create_dir(&nested).unwrap();
        image(&nested.join("child.png"));
        let source = root.path().join("ação [n] % &.PNG");
        image(&source);
        let original = fs::read(&source).unwrap();
        let jpeg = root.path().join("existing.jpg");
        image(&jpeg);
        let jpeg_bytes = fs::read(&jpeg).unwrap();
        fs::write(root.path().join("bad.png"), b"!").unwrap();
        fs::write(root.path().join("ignore.txt"), b"!").unwrap();
        let mut updates = vec![];
        let outcome = process(
            Target::Format(Format::Jpeg),
            &[root.path().into()],
            None,
            |done, total, running| {
                updates.push((done, total, running));
                false
            },
        );
        assert_eq!(outcome.written, 1);
        assert_eq!(outcome.errors.len(), 1);
        assert!(outcome.errors[0].starts_with("bad.png: "));
        assert_eq!(updates.first(), Some(&(0, 2, 0)));
        assert_eq!(updates.last(), Some(&(2, 2, 0)));
        assert!(source.with_extension("jpg").is_file());
        assert!(!nested.join("child.jpg").exists());
        assert_eq!(fs::read(source).unwrap(), original);
        assert_eq!(fs::read(jpeg).unwrap(), jpeg_bytes);
    }

    #[test]
    fn copies_matching_content_and_resolves_collisions() {
        let root = tempfile::tempdir().unwrap();
        let out = root.path().join("out");
        fs::create_dir(&out).unwrap();
        let jpeg = root.path().join("same.jpg");
        image(&jpeg);
        let bytes = fs::read(&jpeg).unwrap();
        fs::write(root.path().join("same.jfif"), &bytes).unwrap();
        let outcome = process(
            Target::Format(Format::Jpeg),
            &[root.path().into()],
            Some(&out),
            |_, _, _| false,
        );
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(outcome.written, 2);
        for name in ["same.jpg", "same (1).jpg"] {
            assert_eq!(fs::read(out.join(name)).unwrap(), bytes);
        }
        assert_eq!(fs::read(jpeg).unwrap(), bytes);
    }

    #[test]
    fn shrinking_skips_previous_results_in_folders_and_accepts_direct_selection() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("photo.png");
        image(&source);
        let previous: Vec<_> = ["up to", "até", "hasta"]
            .map(|label| {
                let path = root.path().join(format!("old ({label} 70 KB).jpg"));
                image(&path);
                path
            })
            .into();
        let target = Target::Size(70_000);
        assert_eq!(inputs(root.path(), target, None).unwrap(), [source]);
        assert_eq!(
            inputs(&previous[0], target, None).unwrap(),
            [previous[0].clone()]
        );
        let outcome = process(target, &[root.path().into()], None, |_, _, _| false);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        assert_eq!(outcome.written, 1);
        let output = fs::read_dir(root.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| extension(path) == "jpg" && !previous.contains(path))
            .unwrap();
        assert!(output.metadata().unwrap().len() <= 70_000);
    }

    #[test]
    fn supports_empty_selections_and_cancels_before_new_work() {
        let root = tempfile::tempdir().unwrap();
        let selection = [root.path().into()];
        let target = Target::Format(Format::Jpeg);
        let empty = process(target, &selection, None, |_, _, _| panic!("empty batch"));
        assert_eq!(empty.written, 0);
        assert!(empty.errors.is_empty());
        let source = root.path().join("photo.png");
        image(&source);
        let cancelled = process(target, &selection, None, |done, total, running| {
            assert_eq!((done, total, running), (0, 1, 0));
            true
        });
        assert!(cancelled.cancelled);
        assert_eq!(cancelled.written, 0);
        assert!(!source.with_extension("jpg").exists());
    }
}
