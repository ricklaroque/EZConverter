#![windows_subsystem = "windows"]

use ezconverter::{
    batch, com,
    lang::{self, Lang, tr},
    menu, ui,
};
use windows::Win32::System::Com::CLSIDFromString;
use windows_core::{HSTRING, PCWSTR};

fn main() -> std::process::ExitCode {
    let result = std::panic::catch_unwind(start).unwrap_or_else(|panic| {
        Err(panic
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| {
                tr("Unexpected error.", "Erro inesperado.", "Error inesperado.").into()
            }))
    });
    match result {
        Ok(code) => std::process::ExitCode::from(code as u8),
        Err(error) => {
            ui::message(&error, true);
            std::process::ExitCode::FAILURE
        }
    }
}

fn start() -> Result<i32, String> {
    let mut args = std::env::args_os().skip(1).peekable();
    let mut menu_mode = false;
    let mut remove = false;
    let mut class = None;
    while let Some(arg) = args.next() {
        let arg = arg.to_string_lossy();
        match arg.as_ref() {
            "-Embedding" => {}
            "menu" => menu_mode = true,
            "--remove" => remove = true,
            "--lang" => set_language(&args.next().unwrap_or_default().to_string_lossy())?,
            arg if arg.starts_with("--lang=") => set_language(&arg[7..])?,
            arg if arg.starts_with("--com=") => class = Some(HSTRING::from(&arg[6..])),
            arg => return Err(bad_argument(arg)),
        }
    }
    if menu_mode {
        if let Some(class) = class {
            return Err(bad_argument(&class.to_string_lossy()));
        }
        if remove {
            menu::remove(menu::CLASS_ID, &menu::extensions(), true)
        } else {
            let exe = std::env::current_exe().map_err(|error| error.to_string())?;
            menu::install(&exe, menu::CLASS_ID, &menu::extensions(), true)
        }
        .map_err(|error| error.to_string())?;
    } else if remove {
        return Err(bad_argument("--remove"));
    } else if let Some(class) = class {
        let class = unsafe { CLSIDFromString(PCWSTR(class.as_ptr())) }
            .map_err(|error| error.to_string())?;
        if let Some(request) = com::serve(&class).map_err(|error| error.to_string())? {
            let (target, pick) =
                batch::parse_verb(&request.verb).ok_or_else(|| bad_argument(&request.verb))?;
            return Ok(batch::run(target, pick, request.paths));
        }
    } else {
        ui::message(
            tr(
                "EZConverter works from the right-click menu.\n\nRight-click an image, video or folder and choose \"Convert to\" or \"Shrink to\".\nOn Windows 11, look under \"Show more options\".",
                "O EZConverter funciona pelo botão direito.\n\nClique com o botão direito em uma imagem, vídeo ou pasta e escolha \"Converter para\" ou \"Fazer caber em\".\nNo Windows 11, fica em \"Mostrar mais opções\".",
                "EZConverter funciona con el botón derecho.\n\nHaz clic derecho en una imagen, video o carpeta y elige \"Convertir a\" o \"Reducir a\".\nEn Windows 11, está en \"Mostrar más opciones\".",
            ),
            false,
        );
    }
    Ok(0)
}

fn set_language(code: &str) -> Result<(), String> {
    lang::set(Lang::parse(code).ok_or_else(|| bad_argument(code))?);
    Ok(())
}

fn bad_argument(value: &str) -> String {
    format!(
        "{}: {value}",
        tr(
            "Invalid argument",
            "Argumento inválido",
            "Argumento no válido"
        )
    )
}
