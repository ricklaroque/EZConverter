use std::{
    collections::HashSet,
    env,
    ffi::{OsStr, OsString, c_void},
    fs,
    hash::{DefaultHasher, Hasher},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use ezconverter::{
    convert::Format,
    lang::{self, tr},
    menu,
};
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use windows::Win32::{
    Foundation::*,
    Globalization::{CSTR_EQUAL, CompareStringOrdinal},
    System::{Com::*, Diagnostics::ToolHelp::*, Threading::*, Variant::VARIANT},
    UI::{
        Shell::{Common::ITEMIDLIST, *},
        WindowsAndMessaging::*,
    },
};
use windows::core::{BOOL, Owned};
use windows_core::{GUID, HSTRING, Interface, PCSTR, PCWSTR, PWSTR, w};

const CLASS: &str = "{2E5CF35E-A3A5-4225-9941-E23DA572EFC9}";
const EXTENSIONS: &[&str] = &["eztest"];
const SIZES: [&str; 7] = [
    "100 KB", "200 KB", "500 KB", "1 MB", "2 MB", "5 MB", "10 MB",
];
const MESSAGE_TEXT: i32 = 0xffff;
const POLL: Duration = Duration::from_millis(10);
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Registration;

impl Drop for Registration {
    fn drop(&mut self) {
        if let Err(error) = menu::remove(CLASS, EXTENSIONS, false) {
            eprintln!("Test registration cleanup failed: {error}");
        }
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
}

fn labels() -> [&'static str; 3] {
    [
        tr("Convert to", "Converter para", "Convertir a"),
        tr(
            "Convert and save to another folder",
            "Converter e salvar em outra pasta",
            "Convertir y guardar en otra carpeta",
        ),
        tr("Shrink to", "Fazer caber em", "Reducir a"),
    ]
}

fn other_size() -> &'static str {
    tr("Other size...", "Outro tamanho...", "Otro tamaño...")
}

struct Sta;

impl Sta {
    fn enter() -> windows_core::Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }

    fn pump(&self) {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for Sta {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct Pidl(*mut ITEMIDLIST);

impl Pidl {
    fn parse(path: &Path) -> windows_core::Result<Self> {
        let mut pidl = ptr::null_mut();
        let path = HSTRING::from(path.as_os_str());
        unsafe { SHParseDisplayName(&path, None, &mut pidl, 0, None)? };
        Ok(Self(pidl))
    }
}

impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

struct Popup(HMENU);

impl Drop for Popup {
    fn drop(&mut self) {
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

fn walk_menu(
    context: &IContextMenu3,
    menu: HMENU,
    parent: Option<&str>,
    click: Option<&str>,
    found: &mut Vec<String>,
) -> windows_core::Result<bool> {
    for index in 0..unsafe { GetMenuItemCount(Some(menu)) } {
        let mut buf = [0; 256];
        let len = unsafe { GetMenuStringW(menu, index as u32, Some(&mut buf), MF_BYPOSITION) };
        let label = String::from_utf16_lossy(&buf[..len as usize]);
        if label.is_empty() || (parent.is_none() && !labels().contains(&label.as_str())) {
            continue;
        }
        let path = parent.map_or_else(|| label.clone(), |parent| format!("{parent}>{label}"));
        let sub = unsafe { GetSubMenu(menu, index) };
        if !sub.is_invalid() {
            let _ = unsafe {
                context.HandleMenuMsg2(
                    WM_INITMENUPOPUP,
                    WPARAM(sub.0 as usize),
                    LPARAM(index as isize),
                    None,
                )
            };
            if walk_menu(context, sub, Some(&path), click, found)? {
                return Ok(true);
            }
        } else if click == Some(path.as_str()) {
            let id = unsafe { GetMenuItemID(menu, index) };
            let command = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                lpVerb: PCSTR((id as usize - 1) as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            unsafe { context.InvokeCommand(&command)? };
            return Ok(true);
        } else {
            found.push(path);
        }
    }
    Ok(false)
}

fn shell_menu(
    files: &[PathBuf],
    click: Option<&str>,
    done: impl FnOnce(Vec<String>),
) -> Result<()> {
    let pidls = files
        .iter()
        .map(|file| Pidl::parse(file))
        .collect::<windows_core::Result<Vec<_>>>()?;
    let folder: IShellFolder = unsafe { SHBindToParent(pidls[0].0, None)? };
    let children = pidls
        .iter()
        .map(|pidl| {
            let mut child = ptr::null_mut();
            let _: IShellFolder = unsafe { SHBindToParent(pidl.0, Some(&mut child))? };
            Ok(child.cast_const())
        })
        .collect::<windows_core::Result<Vec<_>>>()?;
    let context: IContextMenu = unsafe { folder.GetUIObjectOf(HWND::default(), &children, None)? };
    let context = context.cast::<IContextMenu3>()?;
    let menu = Popup(unsafe { CreatePopupMenu()? });
    unsafe { context.QueryContextMenu(menu.0, 0, 1, 0x7fff, 0).ok()? };
    let mut found = Vec::new();
    if !walk_menu(&context, menu.0, None, click, &mut found)?
        && let Some(click) = click
    {
        return Err(format!("Menu item {click:?} was missing. Found {found:?}").into());
    }
    done(found);
    Ok(())
}

fn execute_folder(folder: &Path) -> windows_core::Result<()> {
    let pidl = Pidl::parse(folder)?;
    let jpg = Format::IMAGES
        .iter()
        .position(|f| *f == Format::Jpeg)
        .unwrap();
    let verb = HSTRING::from(format!("{jpg:02}jpg"));
    unsafe {
        let class = CLSIDFromString(&HSTRING::from(CLASS))?;
        let command: IExecuteCommand = CoCreateInstance(&class, None, CLSCTX_LOCAL_SERVER)?;
        command
            .cast::<IInitializeCommand>()?
            .Initialize(&verb, None)?;
        let items = SHCreateShellItemArrayFromIDLists(&[pidl.0.cast_const()])?;
        command
            .cast::<IObjectWithSelection>()?
            .SetSelection(&items)?;
        command.Execute()
    }
}

struct Action {
    stop: mpsc::Sender<()>,
    result: mpsc::Receiver<std::result::Result<Vec<String>, String>>,
}

impl Action {
    fn start(files: Vec<PathBuf>, click: Option<String>, folder: bool) -> Self {
        let (stop, stopped) = mpsc::channel();
        let (send, result) = mpsc::channel();
        thread::spawn(move || {
            let work = || -> Result<_> {
                let sta = Sta::enter()?;
                let done = |items| {
                    let _ = send.send(Ok(items));
                    if click.is_some() {
                        while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(POLL)
                        {
                            sta.pump();
                        }
                    }
                };
                if folder {
                    execute_folder(&files[0])?;
                    done(Vec::new());
                } else {
                    shell_menu(&files, click.as_deref(), done)?;
                }
                Ok(())
            };
            if let Err(error) = work() {
                let _ = send.send(Err(error.to_string()));
            }
        });
        Self { stop, result }
    }
}

impl Drop for Action {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

#[repr(C)]
struct ProcessCommandLine {
    length: u16,
    capacity: u16,
    text: PWSTR,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process: HANDLE,
        class: u32,
        buffer: *mut c_void,
        size: u32,
        needed: *mut u32,
    ) -> i32;
}

fn is_test_server(process: HANDLE) -> bool {
    // ProcessCommandLineInformation returns a UNICODE_STRING in the caller's buffer.
    const COMMAND_LINE: u32 = 60;
    let mut needed = 0;
    unsafe {
        NtQueryInformationProcess(process, COMMAND_LINE, ptr::null_mut(), 0, &mut needed);
    }
    if needed < size_of::<ProcessCommandLine>() as u32 {
        return false;
    }
    let mut buf = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        NtQueryInformationProcess(
            process,
            COMMAND_LINE,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } < 0
    {
        return false;
    }
    let line = unsafe { &*buf.as_ptr().cast::<ProcessCommandLine>() };
    if line.text.is_null() || line.length == 0 {
        return false;
    }
    let mut text =
        unsafe { std::slice::from_raw_parts(line.text.0, usize::from(line.length) / 2) }.to_vec();
    text.push(0);
    let mut argc = 0;
    let argv = unsafe { CommandLineToArgvW(PCWSTR(text.as_ptr()), &mut argc) };
    if argv.is_null() {
        return false;
    }
    let expected = format!("--com={CLASS}");
    let matches = unsafe { std::slice::from_raw_parts(argv, argc as usize) }
        .iter()
        .skip(1)
        .any(|arg| unsafe { arg.to_string() }.is_ok_and(|arg| arg.eq_ignore_ascii_case(&expected)));
    unsafe { LocalFree(Some(HLOCAL(argv.cast()))) };
    matches
}

fn same_path(a: &[u16], b: &[u16]) -> bool {
    let prefix = [92, 92, 63, 92]; // The Win32 verbatim path prefix.
    unsafe {
        CompareStringOrdinal(
            a.strip_prefix(&prefix).unwrap_or(a),
            b.strip_prefix(&prefix).unwrap_or(b),
            true,
        ) == CSTR_EQUAL
    }
}

struct Processes {
    exe: Vec<u16>,
    name: OsString,
    since: u64,
    seen: HashSet<(u32, u64)>,
}

impl Processes {
    fn new(exe: &Path) -> Self {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        Self {
            exe: exe.as_os_str().encode_wide().collect(),
            name: exe.file_name().unwrap().into(),
            since: 116_444_736_000_000_000 + since.as_nanos() as u64 / 100,
            seen: HashSet::new(),
        }
    }

    fn live(&mut self) -> Result<Vec<(u32, Owned<HANDLE>)>> {
        let snapshot = unsafe { Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?) };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut live = Vec::new();
        unsafe { Process32FirstW(*snapshot, &mut entry)? };
        loop {
            let length = entry
                .szExeFile
                .iter()
                .position(|&ch| ch == 0)
                .unwrap_or(entry.szExeFile.len());
            let pid = entry.th32ProcessID;
            if OsString::from_wide(&entry.szExeFile[..length]).eq_ignore_ascii_case(&self.name)
                && let Some((created, process)) = self.matching(pid)
            {
                self.seen.insert((pid, created));
                if unsafe { WaitForSingleObject(*process, 0) } == WAIT_TIMEOUT {
                    live.push((pid, process));
                }
            }
            if unsafe { Process32NextW(*snapshot, &mut entry) }.is_err() {
                break;
            }
        }
        Ok(live)
    }

    fn matching(&self, pid: u32) -> Option<(u64, Owned<HANDLE>)> {
        let process = unsafe {
            Owned::new(
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    false,
                    pid,
                )
                .ok()?,
            )
        };
        let [mut created, mut exit, mut kernel, mut user] = [FILETIME::default(); 4];
        unsafe { GetProcessTimes(*process, &mut created, &mut exit, &mut kernel, &mut user).ok()? };
        let created = u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime);
        if created < self.since {
            return None;
        }
        if !self.seen.contains(&(pid, created)) {
            let mut path = [0; 32768];
            let mut len = path.len() as u32;
            unsafe {
                QueryFullProcessImageNameW(
                    *process,
                    PROCESS_NAME_WIN32,
                    PWSTR(path.as_mut_ptr()),
                    &mut len,
                )
                .ok()?
            };
            if !same_path(&path[..len as usize], &self.exe) || !is_test_server(*process) {
                return None;
            }
        }
        Some((created, process))
    }
}

fn window_text(window: HWND) -> String {
    let mut buf = [0; 4096];
    let len = unsafe { GetWindowTextW(window, &mut buf) };
    String::from_utf16_lossy(&buf[..len as usize])
}

fn child_text(window: HWND) -> String {
    let mut buf = [0u16; 4096];
    let mut len = 0;
    unsafe {
        SendMessageTimeoutW(
            window,
            WM_GETTEXT,
            WPARAM(buf.len()),
            LPARAM(buf.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG,
            100,
            Some(&mut len),
        );
    }
    String::from_utf16_lossy(&buf[..len.min(buf.len())])
}

fn window_class(window: HWND) -> String {
    let mut buf = [0; 256];
    let len = unsafe { GetClassNameW(window, &mut buf) };
    String::from_utf16_lossy(&buf[..len as usize])
}

fn windows(parent: Option<HWND>) -> Vec<HWND> {
    unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
        unsafe { &mut *(data.0 as *mut Vec<HWND>) }.push(window);
        BOOL(1)
    }
    let mut found = Vec::new();
    let data = LPARAM(ptr::from_mut(&mut found) as isize);
    unsafe {
        if let Some(parent) = parent {
            let _ = EnumChildWindows(Some(parent), Some(collect), data);
        } else {
            let _ = EnumWindows(Some(collect), data);
        }
    }
    found
}

fn control(window: HWND, id: i32, class: &str) -> Option<HWND> {
    windows(Some(window))
        .into_iter()
        .find(|&child| unsafe { GetDlgCtrlID(child) } == id && window_class(child) == class)
}

fn set_text(window: HWND, text: &OsStr) -> Result<()> {
    let text = HSTRING::from(text);
    let mut result = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            WM_SETTEXT,
            WPARAM(0),
            LPARAM(text.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            2000,
            Some(&mut result),
        )
    };
    if sent.0 == 0 || result == 0 {
        return Err("WM_SETTEXT failed".into());
    }
    Ok(())
}

fn post(window: HWND, message: u32, wparam: usize) -> Result<()> {
    unsafe { PostMessageW(Some(window), message, WPARAM(wparam), LPARAM(0))? };
    Ok(())
}

fn close_explorer(target: &Path) -> windows_core::Result<bool> {
    let _sta = Sta::enter()?;
    let target: Vec<_> = target.as_os_str().encode_wide().collect();
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        for index in 0..windows.Count()? {
            let candidate = (|| {
                let window = windows.Item(&VARIANT::from(index))?;
                let browser: IShellBrowser = window
                    .cast::<IServiceProvider>()?
                    .QueryService(&SID_STopLevelBrowser)?;
                let view = browser.QueryActiveShellView()?.cast::<IFolderView>()?;
                let folder = view.GetFolder::<IPersistFolder2>()?;
                let pidl = Pidl(folder.GetCurFolder()?);
                let mut path = [0; 32768];
                let matches = SHGetPathFromIDListEx(pidl.0, &mut path, GPFIDL_DEFAULT).as_bool()
                    && path
                        .iter()
                        .position(|&ch| ch == 0)
                        .is_some_and(|len| same_path(&path[..len], &target));
                Ok::<_, windows_core::Error>(matches.then_some(window))
            })();
            if let Ok(Some(window)) = candidate {
                let mut quit = 0;
                window.GetIDsOfNames(&GUID::zeroed(), &w!("Quit"), 1, 0, &mut quit)?;
                window.Invoke(
                    quit,
                    &GUID::zeroed(),
                    0,
                    DISPATCH_METHOD,
                    &DISPPARAMS::default(),
                    None,
                    None,
                    None,
                )?;
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    CompleteMenu,
    OneFile,
    HundredFiles,
    ThousandFiles,
    Fit100Kb,
    OtherSize,
    OtherFolder,
    GiveUpFolder,
    CancelMidway,
    BrokenFile,
    WholeFolder,
}

const SCENARIOS: [(&str, Scenario); 11] = {
    use Scenario::*;
    [
        ("complete_menu", CompleteMenu),
        ("one_file", OneFile),
        ("hundred_files", HundredFiles),
        ("thousand_files", ThousandFiles),
        ("fit_100_kb", Fit100Kb),
        ("other_size", OtherSize),
        ("other_folder", OtherFolder),
        ("give_up_folder", GiveUpFolder),
        ("cancel_midway", CancelMidway),
        ("broken_file", BrokenFile),
        ("whole_folder", WholeFolder),
    ]
};

fn photos(folder: &Path, count: usize, size: (u32, u32), extension: &str) -> Result<Vec<PathBuf>> {
    fs::create_dir(folder)?;
    let mut seed = 0x44c1_8ca7u32;
    let pixels: Vec<_> = (0..size.0 * size.1 * 3)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 24) as u8
        })
        .collect();
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::NoFilter)
        .write_image(&pixels, size.0, size.1, ExtendedColorType::Rgb8)?;
    (0..count)
        .map(|n| {
            let path = folder.join(format!("férias [beach] 100% & friends {n:04}.{extension}"));
            fs::write(&path, &png)?;
            Ok(path)
        })
        .collect()
}

fn hashes(files: &[PathBuf]) -> Result<Vec<u64>> {
    files
        .iter()
        .map(|file| {
            let mut hash = DefaultHasher::new();
            hash.write(&fs::read(file)?);
            Ok(hash.finish())
        })
        .collect()
}

fn outputs(folder: &Path, ext: &str) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in folder.read_dir()? {
        let path = entry?.path();
        if path.extension() == Some(OsStr::new(ext)) {
            files.push(path);
        }
    }
    Ok(files)
}

fn check_output(folder: &Path, ext: &str, count: usize) -> Result<Vec<PathBuf>> {
    let files = outputs(folder, ext)?;
    assert_eq!(files.len(), count, "{ext} files in {}", folder.display());
    for path in &files {
        image::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(files)
}

fn wait<T>(seconds: u64, what: &str, mut check: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let until = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(value) = check()? {
            return Ok(value);
        }
        if Instant::now() >= until {
            return Err(format!("Timed out after {seconds} s waiting for {what}").into());
        }
        thread::sleep(POLL);
    }
}

struct Run {
    action: Action,
    processes: Processes,
    menu: Option<Vec<String>>,
}

impl Run {
    fn sample(&mut self) -> Result<Vec<u32>> {
        let live = self.processes.live()?;
        if self.menu.is_none() {
            match self.action.result.try_recv() {
                Ok(result) => self.menu = Some(result?),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("The STA click thread exited without a result".into());
                }
            }
        }
        Ok(live.into_iter().map(|(pid, _)| pid).collect())
    }

    fn dialog(
        &mut self,
        title: &str,
        kind: Dialog,
        ready: impl Fn() -> Result<bool>,
    ) -> Result<HWND> {
        let mut count = 0;
        let mut settled = None;
        let result = wait(15, title, || {
            let live = self.sample()?;
            let found: Vec<_> = windows(None)
                .into_iter()
                .filter(|&window| {
                    let mut pid = 0;
                    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
                    live.contains(&pid)
                        && unsafe { IsWindowVisible(window).as_bool() }
                        && window_text(window) == title
                        && kind.matches(window)
                })
                .collect();
            count = found.len();
            if count > 1 {
                return Ok(Some(None));
            }
            let Some(&window) = found.first() else {
                settled = None;
                return Ok(None);
            };
            let started = match settled {
                Some((previous, started)) if previous == window => started,
                _ => {
                    let now = Instant::now();
                    settled = Some((window, now));
                    now
                }
            };
            let delay = if matches!(kind, Dialog::Progress) {
                0
            } else {
                350
            };
            Ok(
                (started.elapsed() >= Duration::from_millis(delay) && ready()?)
                    .then_some(Some(window)),
            )
        });
        match result {
            Ok(Some(window)) => Ok(window),
            Ok(None) => Err(format!("{count} windows found for {title:?}. Do not use the PC during the simulation.").into()),
            Err(error) => Err(format!("{count} windows found for {title:?} (0 may mean someone closed it). Do not use the PC during the simulation. {error}").into()),
        }
    }

    fn finish(&mut self, expects_server: bool) -> Result<()> {
        let mut quiet = Instant::now();
        wait(40, "the click and test server processes to finish", || {
            if !self.sample()?.is_empty()
                || self.menu.is_none()
                || (expects_server && self.processes.seen.is_empty())
            {
                quiet = Instant::now();
            }
            Ok((quiet.elapsed() >= Duration::from_millis(200)).then_some(()))
        })
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // Close any dialogs left by a failed scenario, scoped to its server PIDs.
        if let Ok(live) = self.processes.live() {
            for window in windows(None) {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
                if live.iter().any(|(active, _)| *active == pid) {
                    let _ = post(window, WM_CLOSE, 0);
                }
            }
            for (pid, process) in live {
                if unsafe { WaitForSingleObject(*process, 500) } == WAIT_TIMEOUT
                    && let Ok(handle) = unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) }
                {
                    let handle = unsafe { Owned::new(handle) };
                    let _ = unsafe { TerminateProcess(*handle, 1) };
                    let _ = unsafe { WaitForSingleObject(*process, 1000) };
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Dialog {
    Folder,
    Size,
    Progress,
    Error,
}

impl Dialog {
    fn matches(self, window: HWND) -> bool {
        match self {
            Self::Folder => {
                window_class(window) == "#32770" && control(window, 1152, "Edit").is_some()
            }
            Self::Size => {
                window_class(window) == "#32770" && control(window, 100, "Edit").is_some()
            }
            Self::Progress => {
                window_class(window) == "#32770"
                    && windows(Some(window))
                        .into_iter()
                        .any(|child| window_class(child) == "msctls_progress32")
            }
            Self::Error => {
                window_class(window) == "#32770"
                    && control(window, MESSAGE_TEXT, "Static").is_some()
            }
        }
    }
}

fn button(window: HWND, id: MESSAGEBOX_RESULT) -> Result<()> {
    let button =
        control(window, id.0, "Button").ok_or_else(|| format!("Button {} was missing", id.0))?;
    post(button, BM_CLICK, 0)
}

fn run_scenario(scenario: Scenario, base: &Path, exe: &Path) -> Result<String> {
    use Scenario::*;
    let [convert, pick, shrink] = labels();
    let (count, size, parent, label, ext) = match scenario {
        CompleteMenu => (1, (320, 240), "", "", ""),
        OneFile => (1, (320, 240), convert, "JPG", "jpg"),
        HundredFiles => (100, (320, 240), convert, "WEBP", "webp"),
        ThousandFiles => (1000, (64, 48), convert, "JPG", "jpg"),
        Fit100Kb => (12, (3000, 2250), shrink, "100 KB", "jpg"),
        OtherSize => (3, (1200, 900), shrink, other_size(), "jpg"),
        OtherFolder => (20, (320, 240), pick, "JPG", "jpg"),
        GiveUpFolder => (8, (320, 240), pick, "PNG", ""),
        CancelMidway => (40, (3000, 2250), convert, "WEBP", "webp"),
        BrokenFile => (5, (320, 240), convert, "BMP", "bmp"),
        WholeFolder => (120, (64, 48), "", "", "jpg"),
    };
    let processes = Processes::new(exe);
    let source = base.join("source");
    let target = base.join("destination ação");
    fs::create_dir(base)?;
    let mut originals = photos(
        &source,
        count,
        size,
        if scenario == WholeFolder {
            "png"
        } else {
            EXTENSIONS[0]
        },
    )?;
    if scenario == BrokenFile {
        fs::write(&originals[2], b"This is not an image.")?;
    }
    if scenario == WholeFolder {
        let note = source.join("read me.txt");
        fs::write(&note, b"x")?;
        originals.push(note);
    }
    if scenario == OtherFolder {
        fs::create_dir(&target)?;
    }
    let before = hashes(&originals)?;
    let selection = if scenario == WholeFolder {
        vec![source.clone()]
    } else {
        originals.clone()
    };
    let click = (!parent.is_empty()).then(|| format!("{parent}>{label}"));
    let result = std::panic::catch_unwind(|| -> Result<String> {
        let mut run = Run {
            action: Action::start(selection, click, scenario == WholeFolder),
            processes,
            menu: None,
        };
        match scenario {
            OtherFolder | GiveUpFolder => {
                let title = tr(
                    "Save to which folder?",
                    "Salvar em qual pasta?",
                    "¿En qué carpeta guardar?",
                );
                let dialog = run.dialog(title, Dialog::Folder, || Ok(true))?;
                if scenario == OtherFolder {
                    let edit = control(dialog, 1152, "Edit").ok_or("Folder field was missing")?;
                    set_text(edit, target.as_os_str())?;
                    button(dialog, IDOK)?;
                } else {
                    button(dialog, IDCANCEL)?;
                }
            }
            OtherSize => {
                let dialog = run.dialog(shrink, Dialog::Size, || Ok(true))?;
                let edit = control(dialog, 100, "Edit").ok_or("Size field was missing")?;
                set_text(edit, OsStr::new("70"))?;
                button(dialog, IDOK)?;
            }
            CancelMidway => {
                let dialog = run.dialog(
                    tr("EZConverter", "EZConverter", "EZConverter"),
                    Dialog::Progress,
                    || Ok(!outputs(&source, ext)?.is_empty()),
                )?;
                let cancel = windows(Some(dialog)).into_iter().find(|&child| {
                    window_class(child) == "Button" && unsafe { IsWindowVisible(child).as_bool() }
                });
                post(cancel.ok_or("The Cancel button was missing")?, BM_CLICK, 0)?;
            }
            BrokenFile => {
                let dialog = run.dialog(
                    tr("EZConverter", "EZConverter", "EZConverter"),
                    Dialog::Error,
                    || Ok(true),
                )?;
                let text = windows(Some(dialog))
                    .into_iter()
                    .map(child_text)
                    .collect::<Vec<_>>()
                    .join(" ");
                // The only button of a message box closes it as Cancel does.
                button(dialog, IDCANCEL)?;
                assert!(
                    text.contains(&*originals[2].file_name().unwrap().to_string_lossy()),
                    "Unexpected error text: {text}"
                );
            }
            OneFile => {
                wait(10, "the JPG to appear", || {
                    run.sample()?;
                    Ok((outputs(&source, ext)?.len() == 1).then_some(()))
                })?;
            }
            _ => {}
        }
        run.finish(scenario != CompleteMenu)?;

        match scenario {
            CompleteMenu => {
                let mut expected = Vec::new();
                for parent in [convert, pick] {
                    expected.extend(Format::IMAGES.map(|format| {
                        format!("{parent}>{}", format.extension().to_ascii_uppercase())
                    }));
                }
                expected.extend(
                    SIZES
                        .into_iter()
                        .chain([other_size()])
                        .map(|size| format!("{shrink}>{size}")),
                );
                assert_eq!(run.menu.as_ref().unwrap(), &expected, "Unexpected menu");
                Ok(format!(
                    "{} formats in both menus and 8 sizes",
                    Format::IMAGES.len()
                ))
            }
            Fit100Kb | OtherSize => {
                let kb = if scenario == Fit100Kb { 100 } else { 70 };
                let suffix = format!(" ({} {kb} KB).jpg", tr("up to", "até", "hasta"));
                let files = check_output(&source, ext, count)?;
                let mut largest = 0;
                for file in files {
                    assert!(
                        file.to_string_lossy().ends_with(&suffix),
                        "Unexpected name: {}",
                        file.display()
                    );
                    largest = largest.max(file.metadata()?.len());
                }
                assert!(largest <= kb * 1000, "{largest} bytes exceeds {kb} KB");
                Ok(format!("{count} JPGs, largest {largest} bytes"))
            }
            OtherFolder => {
                wait(10, "Explorer to open the destination", || {
                    Ok(close_explorer(&target)?.then_some(()))
                })?;
                check_output(&target, ext, count)?;
                check_output(&source, ext, 0)?;
                Ok(format!(
                    "{count} JPGs in the destination, which opened in Explorer"
                ))
            }
            GiveUpFolder => {
                assert_eq!(
                    source.read_dir()?.count(),
                    count,
                    "Files were created after cancellation"
                );
                Ok("Folder selection cancelled, no files created".into())
            }
            CancelMidway => {
                let done = outputs(&source, ext)?.len();
                assert!((1..count).contains(&done), "Converted {done} of {count}");
                check_output(&source, ext, done)?;
                Ok(format!("Cancelled after {done} of {count} valid WEBPs"))
            }
            BrokenFile => {
                check_output(&source, ext, count - 1)?;
                Ok("One error named the broken file, four BMPs decoded".into())
            }
            OneFile | HundredFiles | ThousandFiles | WholeFolder => {
                check_output(&source, ext, count)?;
                if scenario == ThousandFiles {
                    assert!(run.sample()?.is_empty(), "A test server is still running");
                    assert_eq!(run.processes.seen.len(), 1, "Test server process count");
                }
                Ok(format!("{count} {ext} files decoded"))
            }
        }
    });
    assert_eq!(hashes(&originals)?, before, "Original files changed");
    match result {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

#[test]
#[ignore = "opens real Windows dialogs and Explorer"]
fn user_sim() {
    if let Ok(code) = env::var("EZC_LANG") {
        lang::set(lang::Lang::parse(&code).expect("EZC_LANG must be en, pt or es"));
    }
    let exe = env::var_os("EZC_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_EZConverter").into());
    let exe = fs::canonicalize(exe).expect("Could not resolve EZConverter executable");
    let selected = env::var("EZC_ONLY").unwrap_or_default();
    let selected: Vec<_> = selected
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    for name in &selected {
        assert!(
            SCENARIOS.iter().any(|(known, _)| known == name),
            "Unknown scenario: {name}"
        );
    }

    let temp = tempfile::Builder::new()
        .prefix("ezc-sim-")
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .expect("Could not create the simulation directory");
    let _registration = Registration;
    menu::install(&exe, CLASS, EXTENSIONS, false).expect("Could not install the test menu");
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };

    let mut failed = 0;
    for (name, scenario) in SCENARIOS {
        if !selected.is_empty() && !selected.contains(&name) {
            continue;
        }
        let start = Instant::now();
        let result =
            std::panic::catch_unwind(|| run_scenario(scenario, &temp.path().join(name), &exe));
        let (status, detail) = match result {
            Ok(Ok(detail)) => ("ok", detail),
            Ok(Err(error)) => ("FAILED", error.to_string()),
            Err(error) => (
                "FAILED",
                error
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| error.downcast_ref::<&str>().copied())
                    .unwrap_or("Scenario panicked")
                    .to_owned(),
            ),
        };
        failed += usize::from(status == "FAILED");
        println!(
            "{status} {name}: {detail} [{:.1} s]",
            start.elapsed().as_secs_f64()
        );
    }
    assert_eq!(failed, 0, "{failed} scenarios failed");
}
