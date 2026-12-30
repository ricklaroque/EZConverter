<p align="center"><img src="docs/icon.png" width="112" alt=""></p>
<h1 align="center">EZConverter</h1>
<p align="center"><b>The website only takes photos up to 100 KB? Right-click, <i>Shrink to</i>, 100 KB. Done.</b><br>
Convert and shrink images straight from the Windows right-click menu. Free, no ads, and nothing is sent to the internet.</p>
<p align="center"><a href="https://github.com/ricklaroque/EZConverter/releases/latest/download/EZConverter-Setup.exe"><b>Download for Windows (6 MB)</b></a></p>
<p align="center"><b>Written entirely in Rust</b> · 0 MB of memory while idle · a 12-megapixel photo in 0.4 s · 1,000 files in one go</p>
<p align="center">Works in English, Portuguese and Spanish.<br>
<b>Português:</b> o programa também fala português, é só escolher ao instalar.<br>
<b>Español:</b> el programa también habla español, solo elígelo al instalar.</p>

![Right-click menu with Convert to, Convert and save to another folder, and Shrink to](docs/menu.png)

## Why use it

- **It fits the limit.** Job applications, enrollment, visa forms: pick 100 KB, 500 KB, 1 MB or type a number. It looks for the best quality that fits.
- **iPhone photos (HEIC) and WEBP become JPG** in a couple of clicks, with nothing else to install.
- **Fast and light.** One 6 MB download, written entirely in Rust. A 12-megapixel photo becomes a WEBP in 0.4 s, or a JPG under 100 KB in 0.3 s ([how it was measured](#what-it-costs-your-pc)).
- **As many as you want at once.** Menu options made the usual way disappear above 100 files. These don't: tested with 1,000 selected. You can also convert a whole folder, or send the results to another one.
- **Uses nothing while idle.** It doesn't start with Windows or sit in the tray: it opens when you click, converts and closes.
- **Your photos stay on your PC.** Converting also removes the location (GPS) and camera data ([with one exception](#limits)).
- **It never deletes or replaces the original.** If the name is taken, you get `photo (1).jpg`.

## Install

1. Download [EZConverter-Setup.exe](https://github.com/ricklaroque/EZConverter/releases/latest/download/EZConverter-Setup.exe), open it and pick your language. No administrator password needed.
2. Windows may show **"Windows protected your PC"**, because the program is new and has no paid signature. Click **More info**, then **Run anyway**. To check the file first, compare it with `SHA256SUMS.txt` on the same page.
3. Right-click an image. **On Windows 11, the options are under "Show more options"** (shortcut: Shift + right-click).

You only do this once: it's still there after a restart. To remove it, go to Settings > Apps.

## Use

| Right-click option | What it does |
|---|---|
| **Convert to** | Creates the image in the new format, next to the original |
| **Convert and save to another folder** | Asks for the folder once and sends everything there |
| **Shrink to** | Creates a JPG of up to 100 KB, 200 KB, 500 KB, 1, 2, 5, 10 MB or any size you type |

The same options show up when you right-click a **folder** (subfolders are left out). If it takes more than a second, you see the progress and a Cancel button.

- **Reads:** PNG, JPG, JFIF, WEBP, AVIF, HEIC, GIF, BMP, TIFF, ICO, QOI, TGA
- **Writes:** PNG, JPG, WEBP, AVIF, GIF, BMP, TIFF, ICO, PDF, QOI, TGA

## What it costs your PC

Measured with the 1.0.0 executable and 12-megapixel photos, on a 12-thread PC running Windows 11:

| Situation | Time | Peak memory |
|---|---|---|
| **Idle** | - | **0 MB, no process** |
| 1 photo to WEBP | 0.4 s | 255 MB |
| 1 photo to PNG | 1.1 s | 90 MB |
| 1 photo shrunk to 100 KB | 0.3 s | 130 MB |
| 20 photos to WEBP | 3.6 s | 950 MB |

The memory goes back to Windows as soon as the conversion ends. It takes about 21 MB on disk.

## When another program is a better choice

| | EZConverter | [SageThumbs 2K](https://github.com/LunarWerxs/SageThumbs-2k) | [File Converter](https://github.com/Tichau/FileConverter) | [PowerToys](https://github.com/microsoft/PowerToys) |
|---|---|---|---|---|
| Shrink to a file size | Yes | Yes | Not found | [Requested since 2020](https://github.com/microsoft/PowerToys/issues/8790) |
| Convert a whole folder | Yes | Not found | [Requested since 2019](https://github.com/Tichau/FileConverter/issues/94) | Doesn't convert formats |
| Top level of the Windows 11 menu | No | Yes | [No](https://github.com/Tichau/FileConverter/issues/211) | Yes |
| Video and audio | No | Not found | Yes | No |
| Open source | Yes (GPL-3.0) | No | Yes (GPL-3.0) | Yes (MIT) |
| Business use | Free | Paid | Free | Free |

Based on each project's documentation in December 2026. Spotted a mistake? Open an issue.

## Limits

- Animated GIF and WEBP stay animated between each other; other formats get only the first frame.
- The date the photo was taken is removed too. The exception is an image that is already in the chosen format: it is copied unchanged, data included.
- **Shrink to** controls the file size, not a specific width and height: if the website asks for exact pixels or a 2x2 inch photo, crop it first.
- Images over 300 megapixels are refused.

## For developers

All of it is Rust, including the libraries that read and write HEIC, AVIF, WEBP and JPEG: there is no C code to compile. Requires [Rust](https://rustup.rs) with the MSVC toolchain.

```
cargo install --git https://github.com/ricklaroque/EZConverter
ezc photo.jpg -t webp
ezc "photos/*.HEIC" -t jpg -o converted --max 1920
ezc menu              # adds the right-click options; ezc menu --remove takes them out
```

`-q` sets the quality (1 to 100, default 90), `--max` limits the longest side in pixels and `ezc formats` lists the formats. The language follows Windows; `--lang en`, `pt` or `es` picks another one.

```
cargo test
cargo test --release --test user_sim -- --ignored   # clicks the Windows menu like a user would; opens windows for about a minute
```

To build the installer: `cargo build --release`, `powershell -File installer\licenses.ps1` and `ISCC installer\setup.iss` ([Inno Setup 6](https://jrsoftware.org/isinfo.php)). A `v1.2.3` tag does this on GitHub Actions and publishes the release.

### Less obvious decisions

- **One process does the work, with no limit on the number of files.** A common menu command starts one process per file and disappears above 100 files. Here the menu calls a COM object (`DelegateExecute`), which receives the whole selection at once. That's also why the destination folder is asked only once.
- **The parent menu has a `DelegateExecute` too.** It is never called, but without it Windows applies the 100-file limit to the whole submenu.
- **Separate menus.** Windows silently cuts menus with more than 16 items, submenus included.
- **Shrinking without ruining the photo.** Binary search for the highest JPEG quality between 60 and 95. If even 60 doesn't fit, the dimensions are reduced, always starting from the original.

## Contributing

Bug reports, ideas and pull requests are welcome, in English, Portuguese or Spanish.

- **Found a bug?** Open an [issue](https://github.com/ricklaroque/EZConverter/issues) with your Windows version, the image format and what happened. Please don't attach personal photos.
- **Want to send code?** Fork it, change one thing at a time, run the tests and open a pull request explaining why. For something big, open an issue first. Contributions are accepted under the project's license.

## License

[GPL-3.0 or later](LICENSE). You can use, study, modify and share it, including at work. Anyone who distributes a version, free or paid, must provide the source code under the same license. The EZConverter name and icon stay with the original project. Details and third-party components are in [NOTICE](NOTICE).
