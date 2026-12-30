use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ezconverter::convert::{DEFAULT_QUALITY, Format, convert_file};
use ezconverter::lang::{self, Lang, tr};
use ezconverter::{menu, video};
use glob::{MatchOptions, glob_with};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Convert,
    Formats,
    Menu,
}

fn help(mode: Mode) {
    match mode {
        Mode::Convert => {
            let files = tr("files", "arquivos", "archivos");
            println!(
                "ezc <{files}...> -t/--to FMT [-o/--out DIR] [-q/--quality N] [--max N] [--lang en|pt|es]"
            );
            println!(
                "ezc formats\nezc menu [--lang en|pt|es] [--remove]\nezc --help\nezc --version\n"
            );
            println!(
                "{}",
                tr(
                    "Converts images and videos between formats.",
                    "Converte imagens e vídeos entre formatos.",
                    "Convierte imágenes y videos entre formatos."
                )
            );
            for (option, description) in [
                (
                    files,
                    tr(
                        "files or glob patterns",
                        "arquivos ou padrões glob",
                        "archivos o patrones glob",
                    ),
                ),
                (
                    "-t, --to FMT",
                    tr("output format", "formato de saída", "formato de salida"),
                ),
                (
                    "-o, --out DIR",
                    tr(
                        "output directory",
                        "diretório de saída",
                        "directorio de salida",
                    ),
                ),
                (
                    "-q, --quality N",
                    tr(
                        "quality from 1 to 100 (default: 90, images only)",
                        "qualidade de 1 a 100 (padrão: 90, só imagens)",
                        "calidad de 1 a 100 (predeterminado: 90, solo imágenes)",
                    ),
                ),
                (
                    "--max N",
                    tr(
                        "longest side in pixels (images only)",
                        "maior lado em pixels (só imagens)",
                        "lado mayor en píxeles (solo imágenes)",
                    ),
                ),
            ] {
                println!("  {option:<18} {description}");
            }
        }
        Mode::Menu => {
            println!("ezc menu [--lang en|pt|es] [--remove]\n");
            println!(
                "{}",
                tr(
                    "Configures the Explorer conversion menu.",
                    "Configura o menu de conversão do Explorer.",
                    "Configura el menú de conversión del Explorador."
                )
            );
            println!(
                "  --remove           {}",
                tr(
                    "removes the submenu",
                    "remove o submenu",
                    "elimina el submenú"
                )
            );
            println!(
                "  --lang en|pt|es     {}",
                tr("menu language", "idioma do menu", "idioma del menú")
            );
        }
        Mode::Formats => println!("ezc formats"),
    }
}

fn configure_menu(remove: bool) -> Result<(), String> {
    if remove {
        menu::remove(menu::CLASS_ID, &menu::extensions(), true)
            .map_err(|error| error.to_string())?;
        println!(
            "{}",
            tr(
                "Conversion menu removed from Explorer.",
                "Menu de conversão removido do Explorer.",
                "Menú de conversión eliminado del Explorador."
            )
        );
    } else {
        let exe = std::env::current_exe()
            .map_err(|error| error.to_string())?
            .with_file_name("EZConverter.exe");
        if !exe.is_file() {
            return Err(format!(
                "{}: {}",
                exe.display(),
                tr(
                    "file not found",
                    "arquivo não encontrado",
                    "archivo no encontrado"
                )
            ));
        }
        menu::install(&exe, menu::CLASS_ID, &menu::extensions(), true)
            .map_err(|error| error.to_string())?;
        println!(
            "{}",
            tr(
                "Conversion menu installed in Explorer.",
                "Menu de conversão instalado no Explorer.",
                "Menú de conversión instalado en el Explorador."
            )
        );
    }
    Ok(())
}

fn convert(
    patterns: Vec<OsString>,
    target: &str,
    out: Option<&Path>,
    quality: u8,
    max_side: Option<u32>,
) -> Result<u8, (u8, String)> {
    let prefix = tr("error", "erro", "error");
    let not_found = tr(
        "file not found",
        "arquivo não encontrado",
        "archivo no encontrado",
    );
    if let Some(out) = out {
        std::fs::create_dir_all(out).map_err(|error| (1, format!("{}: {error}", out.display())))?;
    }

    let mut files = Vec::new();
    let mut failed = false;
    for pattern in patterns {
        let path = PathBuf::from(pattern);
        if path.is_file() {
            files.push(path);
        } else if let Some(pattern) = path.to_str().filter(|name| name.contains(['*', '?', '['])) {
            let options = MatchOptions {
                case_sensitive: false,
                require_literal_separator: true,
                require_literal_leading_dot: true,
            };
            if let Ok(matches) = glob_with(pattern, options) {
                files.extend(matches.filter_map(Result::ok));
            }
        } else {
            eprintln!("{prefix}  {}: {not_found}", path.display());
            failed = true;
        }
    }
    if files.is_empty() && !failed {
        return Err((
            2,
            tr(
                "no files found",
                "nenhum arquivo encontrado",
                "no se encontraron archivos",
            )
            .into(),
        ));
    }

    let format = Format::from_extension(target);
    for source in files {
        let result = match format {
            Some(format) if format.is_media() => {
                video::convert_file(&source, format, out, |_| false)
            }
            Some(format) => convert_file(&source, format, out, quality, max_side).map(Some),
            None => Err(tr(
                "unknown format: {fmt}",
                "formato desconhecido: {fmt}",
                "formato desconocido: {fmt}",
            )
            .replace("{fmt}", target)),
        };
        match result {
            Ok(None) => {}
            Ok(Some(destination)) => {
                println!("ok  {} -> {}", source.display(), destination.display())
            }
            Err(error) => {
                eprintln!("{prefix}  {}: {error}", source.display());
                failed = true;
            }
        }
    }
    Ok(u8::from(failed))
}

fn run() -> Result<u8, (u8, String)> {
    let mut args = std::env::args_os().skip(1).peekable();
    let mode = match args.peek().and_then(|arg| arg.to_str()) {
        Some("formats") => Mode::Formats,
        Some("menu") => Mode::Menu,
        _ => Mode::Convert,
    };
    if mode != Mode::Convert {
        args.next();
    }

    let (mut show_help, mut version, mut remove, mut positional) = (false, false, false, false);
    let (mut target, mut out, mut quality, mut max_side) = (None, None, None, None);
    let mut files = Vec::new();
    while let Some(arg) = args.next() {
        let bytes = arg.as_encoded_bytes();
        if positional || bytes == b"-" || !bytes.starts_with(b"-") {
            if mode != Mode::Convert {
                return Err(usage(&arg));
            }
            files.push(arg);
            continue;
        }

        match arg.to_str() {
            Some("--") if mode == Mode::Convert => positional = true,
            Some("-h" | "--help") => show_help = true,
            Some("--version") if mode == Mode::Convert => version = true,
            Some("--remove") if mode == Mode::Menu => remove = true,
            _ => {
                let (option, attached) = if bytes.starts_with(b"--") {
                    bytes
                        .iter()
                        .position(|&byte| byte == b'=')
                        .map_or((bytes, None), |end| (&bytes[..end], Some(end + 1)))
                } else if bytes.len() > 2 && matches!(&bytes[..2], b"-t" | b"-o" | b"-q") {
                    (&bytes[..2], Some(if bytes[2] == b'=' { 3 } else { 2 }))
                } else {
                    (bytes, None)
                };
                let value = |args: &mut std::iter::Peekable<_>| {
                    attached
                        .map(|start| {
                            OsString::from_wide(&arg.encode_wide().skip(start).collect::<Vec<_>>())
                        })
                        .or_else(|| {
                            args.next_if(|value: &OsString| {
                                !value.as_encoded_bytes().starts_with(b"-")
                                    || value
                                        .to_str()
                                        .is_some_and(|value| value.parse::<i64>().is_ok())
                            })
                        })
                        .ok_or_else(|| usage(&arg))
                };
                match option {
                    b"--lang" => {
                        let language = value(&mut args)?;
                        lang::set(
                            language
                                .to_str()
                                .and_then(Lang::parse)
                                .ok_or_else(|| usage(&language))?,
                        );
                    }
                    b"-t" | b"--to" if mode == Mode::Convert => target = Some(value(&mut args)?),
                    b"-o" | b"--out" if mode == Mode::Convert => {
                        out = Some(PathBuf::from(value(&mut args)?))
                    }
                    b"-q" | b"--quality" if mode == Mode::Convert => {
                        quality = Some(value(&mut args)?)
                    }
                    b"--max" if mode == Mode::Convert => max_side = Some(value(&mut args)?),
                    _ => return Err(usage(&arg)),
                }
            }
        }
    }

    if show_help {
        help(mode);
    } else if version {
        println!("ezc {}", env!("CARGO_PKG_VERSION"));
    } else {
        match mode {
            Mode::Formats => {
                for format in Format::IMAGES.into_iter().chain(Format::MEDIA) {
                    println!("{}", format.extension());
                }
            }
            Mode::Menu => configure_menu(remove).map_err(|error| (1, error))?,
            Mode::Convert => {
                let Some(target) = target.as_deref().and_then(|target| target.to_str()) else {
                    return Err(usage("--to FMT"));
                };
                if files.is_empty() {
                    return Err(usage(tr("files", "arquivos", "archivos")));
                }
                let quality = quality.map_or(Ok(DEFAULT_QUALITY), |value| {
                    value
                        .to_str()
                        .and_then(|value| value.parse::<u8>().ok())
                        .filter(|value| (1..=100).contains(value))
                        .ok_or_else(|| {
                            (
                                2,
                                tr(
                                    "quality must be between 1 and 100",
                                    "a qualidade deve estar entre 1 e 100",
                                    "la calidad debe estar entre 1 y 100",
                                )
                                .into(),
                            )
                        })
                })?;
                let max_side = max_side
                    .map(|value| {
                        value
                            .to_str()
                            .and_then(|value| value.parse::<i64>().ok())
                            .and_then(|value| u32::try_from(value.max(0)).ok())
                            .ok_or_else(|| usage("--max N"))
                    })
                    .transpose()?
                    .filter(|&value| value > 0);
                return convert(
                    files,
                    target,
                    out.as_deref().filter(|path| !path.as_os_str().is_empty()),
                    quality,
                    max_side,
                );
            }
        }
    }
    Ok(0)
}

fn usage(argument: impl AsRef<std::ffi::OsStr>) -> (u8, String) {
    (
        2,
        format!("{} (ezc --help)", argument.as_ref().to_string_lossy()),
    )
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err((code, error)) => {
            eprintln!("{}  {error}", tr("error", "erro", "error"));
            ExitCode::from(code)
        }
    }
}
