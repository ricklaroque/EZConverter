//! Native dialogs owned by a hidden topmost window.

use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use windows::Win32::{
    Foundation::{ERROR_CANCELLED, HWND, LPARAM, LRESULT, RECT, WPARAM},
    System::{
        Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        Threading::{AttachThreadInput, GetCurrentThreadId},
    },
    UI::{
        Controls::EM_SETSEL, Input::KeyboardAndMouse::SetFocus, Shell::*, WindowsAndMessaging::*,
    },
};
use windows_core::{Error, PCWSTR, Result, w};

use crate::{
    com::{Apartment, shell_path},
    lang::tr,
};

struct Owner(HWND);

impl Owner {
    fn new() -> Result<Self> {
        let mut bounds = RECT::default();
        let positioned = unsafe { GetWindowRect(GetForegroundWindow(), &mut bounds) }.is_ok();
        let (x, y) = if positioned {
            (
                (bounds.left + bounds.right) / 2,
                (bounds.top + bounds.bottom) / 2,
            )
        } else {
            (CW_USEDEFAULT, CW_USEDEFAULT)
        };
        unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("Static"),
                w!("EZConverter"),
                WS_POPUP,
                x,
                y,
                1,
                1,
                None,
                None,
                None,
                None,
            )
        }
        .map(Self)
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn foreground(window: HWND) {
    unsafe {
        let _ = SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE,
        );
        if !SetForegroundWindow(window).as_bool() {
            let current = GetCurrentThreadId();
            let active = GetWindowThreadProcessId(GetForegroundWindow(), None);
            if active != 0
                && active != current
                && AttachThreadInput(current, active, true).as_bool()
            {
                let _ = SetForegroundWindow(window);
                let _ = AttachThreadInput(current, active, false);
            }
        }
    }
}

fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub fn ask_folder(initial: &Path) -> Option<PathBuf> {
    show_result(pick_folder(initial)).flatten()
}

pub(crate) fn pick_folder(initial: &Path) -> Result<Option<PathBuf>> {
    let _apartment = Apartment::enter()?;
    let owner = Owner::new()?;
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        let title = wide(tr(
            "Save to which folder?",
            "Salvar em qual pasta?",
            "¿En qué carpeta guardar?",
        ));
        dialog.SetTitle(PCWSTR(title.as_ptr()))?;
        let path = wide_path(initial);
        if let Ok(item) =
            SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None)
        {
            dialog.SetFolder(&item)?;
        }
        let _focus = DialogFocus::new()?;
        match dialog.Show(Some(owner.0)) {
            Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => Ok(None),
            result => {
                result?;
                shell_path(&dialog.GetResult()?).map(Some)
            }
        }
    }
}

// The shell creates the folder picker internally. Raise its owned window as
// soon as it becomes visible.
struct DialogFocus(HHOOK);

impl DialogFocus {
    fn new() -> Result<Self> {
        unsafe {
            SetWindowsHookExW(
                WH_CALLWNDPROCRET,
                Some(activate_dialog),
                None,
                GetCurrentThreadId(),
            )
        }
        .map(Self)
    }
}

impl Drop for DialogFocus {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

unsafe extern "system" fn activate_dialog(code: i32, window: WPARAM, event: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let message = unsafe { &*(event.0 as *const CWPRETSTRUCT) };
        if message.message == WM_WINDOWPOSCHANGED {
            let position = unsafe { &*(message.lParam.0 as *const WINDOWPOS) };
            if position.flags.contains(SWP_SHOWWINDOW)
                && unsafe { GetWindow(message.hwnd, GW_OWNER) }.is_ok()
            {
                foreground(message.hwnd);
            }
        }
    }
    unsafe { CallNextHookEx(None, code, window, event) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn show_result<T>(result: Result<T>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            message(&error.to_string(), true);
            None
        }
    }
}

pub fn ask_size() -> Option<u32> {
    show_result(pick_size()).flatten()
}

const SIZE_EDIT: i32 = 100;
const MIN_KB: u32 = 5;
const MAX_KB: u32 = 100_000;

pub(crate) fn pick_size() -> Result<Option<u32>> {
    let owner = Owner::new()?;
    let title = tr("Shrink to", "Fazer caber em", "Reducir a");
    let prompt = tr(
        "Maximum size in KB (example: 70):",
        "Tamanho máximo em KB (exemplo: 70):",
        "Tamaño máximo en KB (ejemplo: 70):",
    );

    // Standard Win32 dialog template, in dialog units. Each control starts on a DWORD boundary.
    let style =
        WS_POPUP | WS_CAPTION | WS_SYSMENU | WINDOW_STYLE(DS_SETFONT as u32 | DS_CENTER as u32);
    let mut words = vec![
        style.0 as u16,
        (style.0 >> 16) as u16,
        0,
        0,
        4,
        0,
        0,
        220,
        72,
        0,
        0,
    ];
    words.extend(wide(title));
    words.push(9);
    words.extend(wide("Segoe UI"));

    let controls = [
        (0x82, 0xffff, 0, [8, 9, 204, 10], prompt),
        (
            0x81,
            SIZE_EDIT as u16,
            WS_TABSTOP.0 | WS_BORDER.0 | ES_NUMBER as u32 | ES_AUTOHSCROLL as u32,
            [8, 23, 204, 14],
            "",
        ),
        (
            0x80,
            IDOK.0 as u16,
            WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32,
            [106, 49, 50, 14],
            "OK",
        ),
        (
            0x80,
            IDCANCEL.0 as u16,
            WS_TABSTOP.0,
            [162, 49, 50, 14],
            tr("Cancel", "Cancelar", "Cancelar"),
        ),
    ];
    for (class, id, style, rect, title) in controls {
        if !words.len().is_multiple_of(2) {
            words.push(0);
        }
        let style = style | WS_CHILD.0 | WS_VISIBLE.0;
        words.extend([style as u16, (style >> 16) as u16, 0, 0]);
        words.extend(rect);
        words.extend([id, 0xffff, class]);
        words.extend(wide(title));
        words.push(0);
    }
    let aligned: Vec<u32> = words
        .chunks(2)
        .map(|pair| u32::from(pair[0]) | (u32::from(*pair.get(1).unwrap_or(&0)) << 16))
        .collect();
    let value = unsafe {
        DialogBoxIndirectParamW(
            None,
            aligned.as_ptr().cast(),
            Some(owner.0),
            Some(size_proc),
            LPARAM(0),
        )
    };
    match value {
        -1 => Err(Error::from_thread()),
        0 => Ok(None),
        kb => Ok(Some(kb as u32)),
    }
}

unsafe extern "system" fn size_proc(window: HWND, msg: u32, command: WPARAM, _: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            foreground(window);
            if let Ok(edit) = unsafe { GetDlgItem(Some(window), SIZE_EDIT) } {
                let _ = unsafe { SetFocus(Some(edit)) };
            }
            0
        }
        WM_CLOSE => {
            let _ = unsafe { EndDialog(window, 0) };
            1
        }
        WM_COMMAND if command.0 as u16 == IDCANCEL.0 as u16 => {
            let _ = unsafe { EndDialog(window, 0) };
            1
        }
        WM_COMMAND if command.0 as u16 == IDOK.0 as u16 => {
            let mut text = [0; 32];
            let len = unsafe { GetDlgItemTextW(window, SIZE_EDIT, &mut text) } as usize;
            let kb = String::from_utf16_lossy(&text[..len]).parse::<u32>();
            if let Ok(kb @ MIN_KB..=MAX_KB) = kb {
                let _ = unsafe { EndDialog(window, kb as isize) };
            } else if let Ok(edit) = unsafe { GetDlgItem(Some(window), SIZE_EDIT) } {
                unsafe {
                    let _ = SetFocus(Some(edit));
                    let _ =
                        SendDlgItemMessageW(window, SIZE_EDIT, EM_SETSEL, WPARAM(0), LPARAM(-1));
                }
            }
            1
        }
        _ => 0,
    }
}

pub struct Progress {
    dialog: IProgressDialog,
    _owner: Owner,
    _apartment: Apartment,
}

impl Progress {
    pub fn new() -> Result<Self> {
        let apartment = Apartment::enter()?;
        let owner = Owner::new()?;
        let dialog: IProgressDialog =
            unsafe { CoCreateInstance(&CLSID_ProgressDialog, None, CLSCTX_INPROC_SERVER)? };
        unsafe {
            dialog.SetTitle(w!("EZConverter"))?;
            dialog.StartProgressDialog(
                Some(owner.0),
                None,
                PROGDLG_NOTIME | PROGDLG_NOMINIMIZE,
                None,
            )?;
        }
        Ok(Self {
            dialog,
            _owner: owner,
            _apartment: apartment,
        })
    }

    pub fn update(&mut self, done: usize, total: usize, running: usize) -> Result<bool> {
        let line = tr(
            "Converting {done} of {total}",
            "Convertendo {done} de {total}",
            "Convirtiendo {done} de {total}",
        )
        .replace("{done}", &done.to_string())
        .replace("{total}", &total.to_string());
        unsafe {
            self.dialog
                .SetLine(1, PCWSTR(wide(&line).as_ptr()), false, None)?;
            self.dialog
                .SetProgress64(done as u64 * 100 + running as u64, total as u64 * 100)?;
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            Ok(self.dialog.HasUserCancelled().as_bool())
        }
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        let _ = unsafe { self.dialog.StopProgressDialog() };
    }
}

pub fn message(text: &str, error: bool) {
    let owner = Owner::new().ok();
    let icon = if error {
        MB_ICONERROR
    } else {
        MB_ICONINFORMATION
    };
    unsafe {
        MessageBoxW(
            owner.as_ref().map(|owner| owner.0),
            PCWSTR(wide(text).as_ptr()),
            w!("EZConverter"),
            MB_OK | MB_TOPMOST | MB_SETFOREGROUND | icon,
        )
    };
}

pub(crate) fn open_folder(path: &Path) -> Result<()> {
    let _apartment = Apartment::enter()?;
    let path = wide_path(path);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    }
    .0 as usize;
    if result > 32 {
        Ok(())
    } else {
        let code = match result {
            0 | 8 => 8, // ERROR_NOT_ENOUGH_MEMORY
            26 => 32,   // ERROR_SHARING_VIOLATION
            31 => 1155, // ERROR_NO_ASSOCIATION
            code => code as u32,
        };
        Err(windows::Win32::Foundation::WIN32_ERROR(code)
            .to_hresult()
            .into())
    }
}
