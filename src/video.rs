//! Video conversion by the media engine built into Windows.

use std::{
    fs,
    path::{self, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::Duration,
};

use windows::{
    Media::{
        MediaProperties::{
            AudioEncodingQuality, MediaEncodingProfile, VideoEncodingProperties,
            VideoEncodingQuality,
        },
        Transcoding::MediaTranscoder,
    },
    Storage::StorageFile,
};
use windows_core::{Error, HSTRING};
use windows_future::{AsyncActionProgressHandler, AsyncStatus};

use crate::{
    convert::{self, Format},
    lang::tr,
};

fn unreadable() -> String {
    tr(
        "This video is corrupted or in a format Windows cannot open.",
        "Este vídeo está corrompido ou em um formato que o Windows não abre.",
        "Este video está dañado o en un formato que Windows no puede abrir.",
    )
    .into()
}

fn storage_file(path: &Path) -> Result<StorageFile, String> {
    let absolute = path::absolute(path).map_err(|error| error.to_string())?;
    StorageFile::GetFileFromPathAsync(&HSTRING::from(absolute.as_os_str()))
        .and_then(|operation| operation.join())
        .map_err(windows_error)
}

fn windows_error(error: Error) -> String {
    error.to_string()
}

fn mp4_profile(
    source: &Path,
    file: &StorageFile,
    video: &VideoEncodingProperties,
) -> Result<MediaEncodingProfile, String> {
    let profile =
        MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD1080p).map_err(windows_error)?;
    let output = profile.Video().map_err(windows_error)?;
    let width = video.Width().map_err(windows_error)? & !1;
    let height = video.Height().map_err(windows_error)? & !1;
    output.SetWidth(width).map_err(windows_error)?;
    output.SetHeight(height).map_err(windows_error)?;

    let rate = video.FrameRate().map_err(windows_error)?;
    let mut numerator = rate.Numerator().map_err(windows_error)?;
    let mut denominator = rate.Denominator().map_err(windows_error)?;
    if numerator == 0 || denominator == 0 {
        (numerator, denominator) = (30, 1);
    } else if source
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ["mkv", "webm"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
    {
        // The Windows Matroska reader reports half the actual frame rate.
        if denominator.is_multiple_of(2) {
            denominator /= 2;
        } else if let Some(doubled) = numerator.checked_mul(2) {
            numerator = doubled;
        } else {
            denominator = (denominator / 2).max(1);
        }
    }
    let rate = output.FrameRate().map_err(windows_error)?;
    rate.SetNumerator(numerator).map_err(windows_error)?;
    rate.SetDenominator(denominator).map_err(windows_error)?;

    let fps = f64::from(numerator) / f64::from(denominator);
    let mut bitrate = f64::from(width) * f64::from(height) * fps / 8.0;
    let duration = file
        .Properties()
        .and_then(|properties| properties.GetVideoPropertiesAsync())
        .and_then(|operation| operation.join())
        .and_then(|properties| properties.Duration())
        .map_or(0, |duration| duration.Duration);
    if duration > 0 {
        let bytes = fs::metadata(source)
            .map_err(|error| error.to_string())?
            .len();
        bitrate = bitrate.min(2.0 * bytes as f64 * 8.0 / (duration as f64 / 10_000_000.0));
    }
    output.SetBitrate(bitrate as u32).map_err(windows_error)?;
    Ok(profile)
}

pub fn convert_file(
    source: &Path,
    format: Format,
    out_dir: Option<&Path>,
    mut progress: impl FnMut(f64) -> bool,
) -> Result<Option<PathBuf>, String> {
    let file = storage_file(source)?;
    let info = MediaEncodingProfile::CreateFromFileAsync(&file)
        .and_then(|operation| operation.join())
        .map_err(|_| unreadable())?;
    let (profile, video, codec) = if format == Format::Mp4 {
        let video = info.Video().map_err(|_| unreadable())?;
        let codec = video.Subtype().map_err(windows_error)?;
        (
            MediaEncodingProfile::CreateMp4(VideoEncodingQuality::Auto),
            Some(video),
            codec,
        )
    } else {
        let high = AudioEncodingQuality::High;
        let profile = match format {
            Format::Mp3 => MediaEncodingProfile::CreateMp3(high),
            Format::M4a => MediaEncodingProfile::CreateM4a(high),
            Format::Wav => MediaEncodingProfile::CreateWav(high),
            _ => return Err(unreadable()),
        };
        let audio = info.Audio().map_err(|_| {
            tr(
                "This video has no sound.",
                "Este vídeo não tem som.",
                "Este video no tiene sonido.",
            )
            .to_owned()
        })?;
        (profile, None, audio.Subtype().map_err(windows_error)?)
    };
    let profile = profile.map_err(windows_error)?;

    let directory = out_dir
        .or_else(|| source.parent())
        .unwrap_or(Path::new("."));
    let (reserved, destination) = convert::create_new(
        directory,
        source.file_stem().unwrap_or_default(),
        format.extension(),
    )?;
    drop(reserved);

    let result = (|| {
        let dest = storage_file(&destination)?;
        let transcoder = MediaTranscoder::new().map_err(windows_error)?;
        let prepare = |profile: &MediaEncodingProfile| {
            transcoder
                .PrepareFileTranscodeAsync(&file, &dest, profile)
                .and_then(|operation| operation.join())
                .map_err(windows_error)
        };
        let mut prepared = prepare(&profile)?;
        if !prepared.CanTranscode().map_err(windows_error)?
            && let Some(video) = video
        {
            prepared = prepare(&mp4_profile(source, &file, &video)?)?;
        }
        if !prepared.CanTranscode().map_err(windows_error)? {
            return Err(tr(
                "Windows has no codec to convert this video ({codec}). Look for it in the Microsoft Store.",
                "O Windows não tem o codec para converter este vídeo ({codec}). Procure na Microsoft Store.",
                "Windows no tiene el códec para convertir este video ({codec}). Búscalo en Microsoft Store.",
            ).replace("{codec}", &codec.to_string_lossy()));
        }

        let action = prepared.TranscodeAsync().map_err(windows_error)?;
        let latest = Arc::new(AtomicU64::new(0));
        let shared = Arc::clone(&latest);
        action
            .SetProgress(&AsyncActionProgressHandler::<f64>::new(
                move |_, percent| {
                    shared.store(percent.clamp(0.0, 100.0).to_bits(), Relaxed);
                    Ok(())
                },
            ))
            .map_err(windows_error)?;

        let mut cancelled = false;
        while action.Status().map_err(windows_error)? == AsyncStatus::Started {
            thread::sleep(Duration::from_millis(50));
            if !cancelled && progress(f64::from_bits(latest.load(Relaxed))) {
                action.Cancel().map_err(windows_error)?;
                cancelled = true;
            }
        }
        if action.Status().map_err(windows_error)? == AsyncStatus::Canceled {
            return Ok(false);
        }
        action.GetResults().map_err(windows_error)?;
        Ok(!cancelled)
    })();

    if !matches!(result, Ok(true)) {
        let _ = fs::remove_file(&destination);
    }
    result.map(|written| written.then_some(destination))
}
