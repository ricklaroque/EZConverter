//! Explorer local server. The COM call returns before conversion begins.

use std::{
    cell::RefCell,
    ffi::{OsString, c_void},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    rc::Rc,
};

use windows::Win32::{
    Foundation::{CLASS_E_NOAGGREGATION, E_NOTIMPL, POINT},
    System::Com::{StructuredStorage::IPropertyBag, *},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows_core::*;

pub struct Request {
    pub verb: String,
    pub paths: Vec<PathBuf>,
}

pub(crate) struct Apartment;

impl Apartment {
    pub(crate) fn enter() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub(crate) fn shell_path(item: &IShellItem) -> Result<PathBuf> {
    let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
    let path = unsafe { OsString::from_wide(name.as_wide()) };
    unsafe { CoTaskMemFree(Some(name.0.cast())) };
    Ok(path.into())
}

type Response = Rc<RefCell<Option<Result<Request>>>>;

// Agile objects would be called on RPC threads instead of the one that runs the message loop.
#[implement(
    IExecuteCommand,
    IObjectWithSelection,
    IInitializeCommand,
    Agile = false
)]
struct Verb {
    selection: RefCell<Option<IShellItemArray>>,
    name: RefCell<String>,
    response: Response,
}

impl IInitializeCommand_Impl for Verb_Impl {
    fn Initialize(&self, name: &PCWSTR, _: Ref<IPropertyBag>) -> Result<()> {
        *self.name.borrow_mut() = unsafe { name.to_string()? };
        Ok(())
    }
}

impl IObjectWithSelection_Impl for Verb_Impl {
    fn SetSelection(&self, items: Ref<IShellItemArray>) -> Result<()> {
        *self.selection.borrow_mut() = items.cloned();
        Ok(())
    }

    fn GetSelection(&self, _: *const GUID, _: *mut *mut c_void) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IExecuteCommand_Impl for Verb_Impl {
    fn SetKeyState(&self, _: u32) -> Result<()> {
        Ok(())
    }
    fn SetParameters(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn SetPosition(&self, _: &POINT) -> Result<()> {
        Ok(())
    }
    fn SetShowWindow(&self, _: i32) -> Result<()> {
        Ok(())
    }
    fn SetNoShowUI(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn SetDirectory(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn Execute(&self) -> Result<()> {
        let snapshot = || {
            let mut paths = Vec::new();
            if let Some(items) = self.selection.borrow().as_ref() {
                for index in 0..unsafe { items.GetCount()? } {
                    let item = unsafe { items.GetItemAt(index)? };
                    if let Ok(path) = shell_path(&item) {
                        paths.push(path);
                    }
                }
            }
            Ok(Request {
                verb: self.name.borrow().clone(),
                paths,
            })
        };
        *self.response.borrow_mut() = Some(snapshot());
        unsafe { PostQuitMessage(0) };
        Ok(())
    }
}

#[implement(IClassFactory, Agile = false)]
struct Factory(Response);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if outer.as_ref().is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let verb: IExecuteCommand = Verb {
            selection: RefCell::new(None),
            name: RefCell::new(String::new()),
            response: Rc::clone(&self.0),
        }
        .into();
        unsafe { verb.query(iid, out).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

pub fn serve(class_id: &GUID) -> Result<Option<Request>> {
    let _apartment = Apartment::enter()?;
    let response = Response::default();
    let factory: IClassFactory = Factory(Rc::clone(&response)).into();
    let timer = unsafe { SetTimer(None, 0, 60_000, None) };
    if timer == 0 {
        return Err(Error::from_thread());
    }

    let result = (|| {
        let registration = unsafe {
            CoRegisterClassObject(class_id, &factory, CLSCTX_LOCAL_SERVER, REGCLS_SINGLEUSE)?
        };
        let result = pump(timer);
        let revoked = unsafe { CoRevokeClassObject(registration) };
        result?;
        revoked?;
        response.borrow_mut().take().transpose()
    })();
    let _ = unsafe { KillTimer(None, timer) };
    result
}

fn pump(timer: usize) -> Result<()> {
    let mut message = MSG::default();
    loop {
        match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
            -1 => return Err(Error::from_thread()),
            0 => break,
            _ if message.message == WM_TIMER
                && message.hwnd.is_invalid()
                && message.wParam.0 == timer =>
            {
                break;
            }
            _ => unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }
    Ok(())
}
