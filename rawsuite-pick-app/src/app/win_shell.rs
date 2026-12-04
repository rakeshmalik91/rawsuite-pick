use eframe::egui;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub(super) fn windows_clean_path(path: &Path) -> Option<String> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let s = abs.to_string_lossy();
    let stripped = if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s.into_owned()
    };
    let normalized = stripped.replace('/', "\\");
    Path::new(&normalized).is_absolute().then_some(normalized)
}

#[cfg(windows)]
pub(super) fn reveal_file_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    use windows::core::HSTRING;

    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let win_path =
        windows_clean_path(&canonical).unwrap_or_else(|| canonical.to_string_lossy().replace('/', "\\"));

    let mut selected = false;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wide = HSTRING::from(&win_path);
        let pidl = ILCreateFromPathW(&wide);
        if !pidl.is_null() {
            if SHOpenFolderAndSelectItems(pidl, None, 0).is_ok() {
                selected = true;
            }
            ILFree(Some(pidl));
        }
    }

    if !selected {
        let _ = std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{win_path}\""))
            .spawn();
    }
}

#[cfg(not(windows))]
pub(super) fn reveal_file_in_explorer(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(parent) = path.parent() {
        let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
    }
}

#[cfg(windows)]
pub(super) fn maybe_start_external_file_drag(ctx: &egui::Context, paths: &[PathBuf]) -> bool {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::PtInRect;
    use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DoDragDrop, OleInitialize};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetAsyncKeyState, VK_LBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

    if paths.is_empty() || egui::DragAndDrop::payload::<PathBuf>(ctx).is_none() {
        return false;
    }

    let left_down = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
    if !left_down {
        return false;
    }

    let outside_window = unsafe {
        let hwnd = GetActiveWindow();
        if hwnd.is_invalid() {
            false
        } else {
            let mut rect = RECT::default();
            let mut pt = POINT::default();
            GetWindowRect(hwnd, &mut rect).is_ok()
                && GetCursorPos(&mut pt).is_ok()
                && !PtInRect(&rect, pt).as_bool()
        }
    };
    if !outside_window {
        return false;
    }

    let clean_paths: Vec<String> = paths
        .iter()
        .filter(|p| p.is_file())
        .filter_map(|p| windows_clean_path(p))
        .collect();
    if clean_paths.is_empty() {
        return false;
    }

    egui::DragAndDrop::clear_payload(ctx);

    unsafe {
        let _ = OleInitialize(None);
        let data_object: windows::Win32::System::Com::IDataObject =
            ole_dnd::FileDropDataObject::new(clean_paths).into();
        let drop_source: windows::Win32::System::Ole::IDropSource =
            ole_dnd::FileDropSource.into();
        let mut effect = DROPEFFECT(0);
        let _ = DoDragDrop(&data_object, &drop_source, DROPEFFECT_COPY, &mut effect);
    }

    ctx.request_repaint();
    true
}

#[cfg(not(windows))]
pub(super) fn maybe_start_external_file_drag(_ctx: &egui::Context, _paths: &[PathBuf]) -> bool {
    false
}

#[cfg(windows)]
mod ole_dnd {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows::Win32::Foundation::{
        DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC,
        E_NOTIMPL, GlobalFree, HGLOBAL, S_FALSE, S_OK,
    };
    use windows::Win32::System::Com::{
        DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
        IEnumFORMATETC, IEnumFORMATETC_Impl, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    };
    use windows::Win32::System::Memory::{
        GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    use windows::Win32::System::Ole::{CF_HDROP, DROPEFFECT, IDropSource, IDropSource_Impl};
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
    use windows::Win32::UI::Shell::DROPFILES;
    use windows_core::{BOOL, HRESULT, Result, implement};

    fn hdrop_format() -> FORMATETC {
        FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        }
    }

    fn matches_hdrop(fmt: &FORMATETC) -> bool {
        fmt.cfFormat == CF_HDROP.0
            && (fmt.tymed & (TYMED_HGLOBAL.0 as u32)) != 0
            && (fmt.dwAspect == DVASPECT_CONTENT.0 || fmt.dwAspect == 0)
    }

    unsafe fn build_hdrop_global(paths: &[String]) -> Result<HGLOBAL> {
        let mut wide_chars: Vec<u16> = Vec::new();
        for p in paths {
            wide_chars.extend(OsStr::new(p).encode_wide());
            wide_chars.push(0);
        }
        wide_chars.push(0);

        let header_bytes = std::mem::size_of::<DROPFILES>();
        let total_bytes = header_bytes + wide_chars.len() * std::mem::size_of::<u16>();
        let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes)? };
        let ptr = unsafe { GlobalLock(hglobal) };
        if ptr.is_null() {
            let _ = unsafe { GlobalFree(Some(hglobal)) };
            return Err(windows::core::Error::from_thread());
        }

        unsafe {
            let df = ptr as *mut DROPFILES;
            (*df).pFiles = header_bytes as u32;
            (*df).fWide = BOOL(1);
            let data_ptr = (ptr as *mut u8).add(header_bytes) as *mut u16;
            std::ptr::copy_nonoverlapping(wide_chars.as_ptr(), data_ptr, wide_chars.len());
            let _ = GlobalUnlock(hglobal);
        }

        Ok(hglobal)
    }

    #[implement(IDataObject)]
    pub struct FileDropDataObject {
        paths: Vec<String>,
    }

    impl FileDropDataObject {
        pub fn new(paths: Vec<String>) -> Self {
            Self { paths }
        }
    }

    impl IDataObject_Impl for FileDropDataObject_Impl {
        fn GetData(&self, pformatetcin: *const FORMATETC) -> Result<STGMEDIUM> {
            let Some(fmt) = (unsafe { pformatetcin.as_ref() }) else {
                return Err(DV_E_FORMATETC.into());
            };
            if !matches_hdrop(fmt) {
                return Err(DV_E_FORMATETC.into());
            }
            let hglobal = unsafe { build_hdrop_global(&self.paths)? };
            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: hglobal },
                pUnkForRelease: std::mem::ManuallyDrop::new(None),
            })
        }

        fn GetDataHere(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *mut STGMEDIUM,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
            let Some(fmt) = (unsafe { pformatetc.as_ref() }) else {
                return DV_E_FORMATETC;
            };
            if matches_hdrop(fmt) {
                S_OK
            } else {
                DV_E_FORMATETC
            }
        }

        fn GetCanonicalFormatEtc(
            &self,
            _pformatectin: *const FORMATETC,
            pformatetcout: *mut FORMATETC,
        ) -> HRESULT {
            if let Some(out) = unsafe { pformatetcout.as_mut() } {
                *out = FORMATETC::default();
            }
            E_NOTIMPL
        }

        fn SetData(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *const STGMEDIUM,
            _frelease: BOOL,
        ) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn EnumFormatEtc(&self, dwdirection: u32) -> Result<IEnumFORMATETC> {
            if dwdirection != DATADIR_GET.0 as u32 {
                return Err(E_NOTIMPL.into());
            }
            Ok(FormatEtcEnum::new(0).into())
        }

        fn DAdvise(
            &self,
            _pformatetc: *const FORMATETC,
            _advf: u32,
            _padvsink: windows::core::Ref<'_, IAdviseSink>,
        ) -> Result<u32> {
            Err(E_NOTIMPL.into())
        }

        fn DUnadvise(&self, _dwconnection: u32) -> Result<()> {
            Err(E_NOTIMPL.into())
        }

        fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> {
            Err(E_NOTIMPL.into())
        }
    }

    #[implement(IEnumFORMATETC)]
    struct FormatEtcEnum {
        index: AtomicU32,
    }

    impl FormatEtcEnum {
        fn new(index: u32) -> Self {
            Self {
                index: AtomicU32::new(index),
            }
        }
    }

    impl IEnumFORMATETC_Impl for FormatEtcEnum_Impl {
        fn Next(
            &self,
            celt: u32,
            rgelt: *mut FORMATETC,
            pceltfetched: *mut u32,
        ) -> HRESULT {
            if rgelt.is_null() {
                return windows::Win32::Foundation::E_POINTER;
            }
            let idx = self.index.load(Ordering::Relaxed);
            if idx == 0 && celt >= 1 {
                unsafe {
                    *rgelt = hdrop_format();
                    if !pceltfetched.is_null() {
                        *pceltfetched = 1;
                    }
                }
                self.index.store(1, Ordering::Relaxed);
                if celt == 1 { S_OK } else { S_FALSE }
            } else {
                if !pceltfetched.is_null() {
                    unsafe {
                        *pceltfetched = 0;
                    }
                }
                S_FALSE
            }
        }

        fn Skip(&self, celt: u32) -> Result<()> {
            let cur = self.index.load(Ordering::Relaxed);
            let next = cur.saturating_add(celt).min(1);
            self.index.store(next, Ordering::Relaxed);
            if next == 1 && cur.saturating_add(celt) > 1 {
                Err(S_FALSE.into())
            } else {
                Ok(())
            }
        }

        fn Reset(&self) -> Result<()> {
            self.index.store(0, Ordering::Relaxed);
            Ok(())
        }

        fn Clone(&self) -> Result<IEnumFORMATETC> {
            Ok(FormatEtcEnum::new(self.index.load(Ordering::Relaxed)).into())
        }
    }

    #[implement(IDropSource)]
    pub struct FileDropSource;

    impl IDropSource_Impl for FileDropSource_Impl {
        fn QueryContinueDrag(
            &self,
            fescapepressed: BOOL,
            grfkeystate: MODIFIERKEYS_FLAGS,
        ) -> HRESULT {
            if fescapepressed.as_bool() {
                return DRAGDROP_S_CANCEL;
            }
            if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
                return DRAGDROP_S_DROP;
            }
            S_OK
        }

        fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }
}
