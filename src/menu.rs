//! Registers the Explorer menus for the current user.

use std::{ffi::OsString, path::Path};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows_core::{HSTRING, Result};
use windows_registry::{CURRENT_USER, Key};

use crate::{
    convert::Format,
    lang::{current, tr},
};

pub const CLASS_ID: &str = "{8B1D7C52-3E0B-4C4E-9A53-6E1F5B7C2D90}";
const ROOT: &str = r"Software\Classes";
const MENUS: [&str; 3] = ["EZConverter", "EZConverterFolder", "EZConverterSize"];
pub(crate) const SIZES: [usize; 7] = [100, 200, 500, 1000, 2000, 5000, 10000];

fn locations(
    extensions: &[&str],
    folders: bool,
) -> impl Iterator<Item = (String, Option<Format>, bool)> {
    extensions
        .iter()
        .map(|ext| {
            let ext = ext.trim_start_matches('.');
            (
                format!(r"{ROOT}\SystemFileAssociations\.{ext}\shell"),
                Format::from_extension(ext),
                false,
            )
        })
        .chain(folders.then(|| (format!(r"{ROOT}\Directory\shell"), None, true)))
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
    for (base, _, _) in locations(extensions, folders) {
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

    for (base, input, folder) in locations(extensions, folders) {
        let labels = if folder {
            [
                tr(
                    "Convert images to",
                    "Converter imagens para",
                    "Convertir imágenes a",
                ),
                tr(
                    "Convert images and save to another folder",
                    "Converter imagens e salvar em outra pasta",
                    "Convertir imágenes y guardar en otra carpeta",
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
            let path = format!(r"{base}\{name}");
            let key = verb(&path, label, class_id)?;
            key.set_string("SubCommands", "")?;
            key.set_hstring("Icon", &icon)?;
            let items: Vec<_> = if kind == 2 {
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
                Format::ALL
                    .into_iter()
                    .filter(|format| Some(*format) != input)
                    .map(|format| {
                        let ext = format.extension();
                        let suffix = if kind == 1 { "-pick" } else { "" };
                        (format!("{ext}{suffix}"), ext.to_ascii_uppercase())
                    })
                    .collect()
            };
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
