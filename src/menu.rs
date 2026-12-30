//! Registers the Explorer menus for the current user.

use std::{ffi::OsString, path::Path};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows_core::{HSTRING, Result};
use windows_registry::{CURRENT_USER, Key};

use crate::{
    convert::{Format, INPUTS, VIDEO_INPUTS},
    lang::{current, tr},
};

pub const CLASS_ID: &str = "{8B1D7C52-3E0B-4C4E-9A53-6E1F5B7C2D90}";
const ROOT: &str = r"Software\Classes";
const MENUS: [&str; 3] = ["EZConverter", "EZConverterFolder", "EZConverterSize"];
pub(crate) const SIZES: [usize; 7] = [100, 200, 500, 1000, 2000, 5000, 10000];

pub fn extensions() -> Vec<&'static str> {
    INPUTS.into_iter().chain(VIDEO_INPUTS).collect()
}

fn locations<'a>(
    extensions: &'a [&'a str],
    folders: bool,
) -> impl Iterator<Item = (String, Option<&'a str>)> {
    extensions
        .iter()
        .map(|ext| {
            let ext = ext.trim_start_matches('.');
            (
                format!(r"{ROOT}\SystemFileAssociations\.{ext}\shell"),
                Some(ext),
            )
        })
        .chain(folders.then(|| (format!(r"{ROOT}\Directory\shell"), None)))
}

fn delete(path: &str) -> Result<()> {
    match CURRENT_USER.remove_tree(path) {
        Err(error)
            if [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
                .iter()
                .any(|code| error.code() == code.to_hresult()) =>
        {
            Ok(())
        }
        result => result,
    }
}

pub fn remove(class_id: &str, extensions: &[&str], folders: bool) -> Result<()> {
    for (base, _) in locations(extensions, folders) {
        for name in MENUS {
            delete(&format!(r"{base}\{name}"))?;
        }
    }
    delete(&format!(r"{ROOT}\CLSID\{class_id}"))
}

fn verb(path: &str, label: &str, class_id: &str) -> Result<Key> {
    let key = CURRENT_USER.create(path)?;
    key.set_string("MUIVerb", label)?;
    key.set_string("MultiSelectModel", "Player")?;
    // DelegateExecute receives the selection as a shell item array, bypassing the
    // 100-file limit Explorer applies to command-line Player verbs.
    key.create("command")?
        .set_string("DelegateExecute", class_id)?;
    Ok(key)
}

pub fn install(exe: &Path, class_id: &str, extensions: &[&str], folders: bool) -> Result<()> {
    remove(class_id, extensions, folders)?;
    let mut command = OsString::from("\"");
    command.push(exe);
    command.push(format!("\" --lang={} --com={class_id}", current().code()));
    CURRENT_USER
        .create(format!(r"{ROOT}\CLSID\{class_id}\LocalServer32"))?
        .set_hstring("", &HSTRING::from(command.as_os_str()))?;
    let mut icon = exe.as_os_str().to_owned();
    icon.push(",0");
    let icon = HSTRING::from(icon.as_os_str());

    for (base, input) in locations(extensions, folders) {
        let labels = if input.is_none() {
            [
                tr(
                    "Convert files to",
                    "Converter arquivos para",
                    "Convertir archivos a",
                ),
                tr(
                    "Convert files and save to another folder",
                    "Converter arquivos e salvar em outra pasta",
                    "Convertir archivos y guardar en otra carpeta",
                ),
                tr(
                    "Shrink images to",
                    "Fazer imagens caberem em",
                    "Reducir imágenes a",
                ),
            ]
        } else {
            [
                tr("Convert to", "Converter para", "Convertir a"),
                tr(
                    "Convert and save to another folder",
                    "Converter e salvar em outra pasta",
                    "Convertir y guardar en otra carpeta",
                ),
                tr("Shrink to", "Fazer caber em", "Reducir a"),
            ]
        };
        for (kind, (name, label)) in MENUS.into_iter().zip(labels).enumerate() {
            let items = items(kind, input);
            if items.is_empty() {
                continue;
            }
            let path = format!(r"{base}\{name}");
            let key = verb(&path, label, class_id)?;
            key.set_string("SubCommands", "")?;
            key.set_hstring("Icon", &icon)?;
            // Explorer silently drops items after the sixteenth; the tests check the count.
            for (order, (target, label)) in items.into_iter().enumerate() {
                verb(
                    &format!(r"{path}\shell\{order:02}{target}"),
                    &label,
                    class_id,
                )?;
            }
        }
    }
    Ok(())
}

fn items(kind: usize, input: Option<&str>) -> Vec<(String, String)> {
    let video = input.is_some_and(|ext| VIDEO_INPUTS.contains(&ext));
    let source = input.and_then(Format::from_extension);
    if kind == 2 {
        if video {
            return Vec::new();
        }
        SIZES
            .into_iter()
            .zip([
                "100 KB", "200 KB", "500 KB", "1 MB", "2 MB", "5 MB", "10 MB",
            ])
            .map(|(size, label)| (format!("{size}kb"), label.to_owned()))
            .chain(std::iter::once((
                "other".into(),
                tr("Other size...", "Outro tamanho...", "Otro tamaño...").into(),
            )))
            .collect()
    } else {
        Format::IMAGES
            .into_iter()
            .chain(Format::MEDIA)
            .filter(|format| input.is_none() || format.is_media() == video)
            .filter(|format| Some(*format) != source)
            .map(|format| {
                let ext = format.extension();
                let suffix = if kind == 1 { "-pick" } else { "" };
                (format!("{ext}{suffix}"), ext.to_ascii_uppercase())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_items_by_input_type() {
        let targets = |input| {
            items(0, input)
                .into_iter()
                .map(|(target, _)| target)
                .collect::<Vec<_>>()
        };
        assert_eq!(targets(Some("mp4")), ["mp3", "m4a", "wav"]);
        assert_eq!(targets(Some("mov")), Format::MEDIA.map(Format::extension));
        assert!(items(2, Some("mov")).is_empty());
        assert_eq!(
            targets(Some("png")),
            Format::IMAGES[1..]
                .iter()
                .map(|format| format.extension())
                .collect::<Vec<_>>()
        );
        assert_eq!(targets(Some("heic")), Format::IMAGES.map(Format::extension));
        let folder = targets(None);
        assert_eq!(folder.len(), 15);
        assert!(folder.len() <= 16);
        assert!(
            folder.iter().map(String::as_str).eq(Format::IMAGES
                .into_iter()
                .chain(Format::MEDIA)
                .map(Format::extension))
        );
    }
}
