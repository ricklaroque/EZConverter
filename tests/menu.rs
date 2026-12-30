use std::path::Path;

use ezconverter::{
    convert::Format,
    lang::{self, Lang},
    menu,
};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
use windows_registry::CURRENT_USER;

const ROOT: &str = r"Software\Classes";
const CLASS: &str = "{DA81BB94-70B4-458B-B359-2D99D0AC8715}";
const EXTS: &[&str] = &[".ezctest1", ".ezctest2"];
const MENUS: [&str; 3] = ["EZConverter", "EZConverterFolder", "EZConverterSize"];

fn association(extension: &str) -> String {
    format!(r"{ROOT}\SystemFileAssociations\{extension}")
}

fn missing(path: &str) {
    let error = CURRENT_USER.open(path).unwrap_err();
    assert!(
        [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
            .iter()
            .any(|code| error.code() == code.to_hresult())
    );
}

struct Cleanup;

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = menu::remove(CLASS, EXTS, false);
        for ext in EXTS {
            let _ = CURRENT_USER.remove_tree(association(ext));
        }
    }
}

#[test]
fn installs_localized_cascades_and_removes_only_its_keys() {
    let clsid = format!(r"{ROOT}\CLSID\{CLASS}");
    missing(&clsid);
    for ext in EXTS {
        missing(&association(ext));
    }
    let _cleanup = Cleanup;
    let neighbor = format!(r"{}\shell\Other", association(EXTS[0]));
    CURRENT_USER
        .create(&neighbor)
        .unwrap()
        .set_string("MUIVerb", "Neighbor")
        .unwrap();
    let exe = Path::new(r"D:\EZ Converter\Conversión.exe");
    let value = |path: &str, name: &str| CURRENT_USER.open(path).unwrap().get_string(name).unwrap();

    for (language, labels, other) in [
        (
            Lang::En,
            [
                "Convert to",
                "Convert and save to another folder",
                "Shrink to",
            ],
            "Other size...",
        ),
        (
            Lang::Pt,
            [
                "Converter para",
                "Converter e salvar em outra pasta",
                "Fazer caber em",
            ],
            "Outro tamanho...",
        ),
        (
            Lang::Es,
            [
                "Convertir a",
                "Convertir y guardar en otra carpeta",
                "Reducir a",
            ],
            "Otro tamaño...",
        ),
    ] {
        lang::set(language);
        menu::install(exe, CLASS, EXTS, false).unwrap();
        assert_eq!(
            value(&format!(r"{clsid}\LocalServer32"), ""),
            format!(
                "\"{}\" --lang={} --com={CLASS}",
                exe.display(),
                language.code()
            )
        );
        for ext in EXTS {
            for (kind, (menu, label)) in MENUS.into_iter().zip(labels).enumerate() {
                let path = format!(r"{}\shell\{menu}", association(ext));
                assert_eq!(value(&path, "MUIVerb"), label);
                assert_eq!(value(&path, "SubCommands"), "");
                assert_eq!(value(&path, "Icon"), format!("{},0", exe.display()));
                assert_eq!(value(&path, "MultiSelectModel"), "Player");
                assert_eq!(value(&format!(r"{path}\command"), "DelegateExecute"), CLASS);
                let shell = format!(r"{path}\shell");
                let mut keys: Vec<_> = CURRENT_USER.open(&shell).unwrap().keys().unwrap().collect();
                keys.sort();
                assert!(keys.len() <= 16);
                let expected: Vec<_> = if kind == 2 {
                    [
                        "100kb", "200kb", "500kb", "1000kb", "2000kb", "5000kb", "10000kb", "other",
                    ]
                    .into_iter()
                    .zip([
                        "100 KB", "200 KB", "500 KB", "1 MB", "2 MB", "5 MB", "10 MB", other,
                    ])
                    .map(|(id, label)| (id.to_owned(), label.to_owned()))
                    .collect()
                } else {
                    Format::IMAGES
                        .into_iter()
                        .map(|format| {
                            let extension = format.extension();
                            let suffix = if kind == 1 { "-pick" } else { "" };
                            (
                                format!("{extension}{suffix}"),
                                extension.to_ascii_uppercase(),
                            )
                        })
                        .collect()
                };
                assert_eq!(keys.len(), expected.len());
                for (order, (key, (id, label))) in keys.into_iter().zip(expected).enumerate() {
                    assert_eq!(key, format!("{order:02}{id}"));
                    let verb = format!(r"{shell}\{key}");
                    assert_eq!(value(&verb, "MUIVerb"), label);
                    assert_eq!(value(&verb, "MultiSelectModel"), "Player");
                    assert_eq!(value(&format!(r"{verb}\command"), "DelegateExecute"), CLASS);
                }
            }
        }
    }

    menu::remove(CLASS, EXTS, false).unwrap();
    menu::remove(CLASS, EXTS, false).unwrap();
    missing(&clsid);
    for ext in EXTS {
        for menu in MENUS {
            missing(&format!(r"{}\shell\{menu}", association(ext)));
        }
    }
    assert_eq!(value(&neighbor, "MUIVerb"), "Neighbor");
}
