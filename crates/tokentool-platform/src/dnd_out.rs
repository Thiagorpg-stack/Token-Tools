use image::RgbaImage;
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DragOutError {
    #[error("Native drag-out failed: {0}")]
    Failed(String),
    #[error("Native drag-out is not yet implemented on this OS")]
    UnsupportedOs,
}

/// Initiate a native OS file + image drag-and-drop operation (`DoDragDrop` on Windows).
/// Returns `Ok(true)` if dropped into an external target, `Ok(false)` if cancelled.
pub fn start_file_drag(files: &[PathBuf], image: Option<&RgbaImage>) -> Result<bool, DragOutError> {
    #[cfg(windows)]
    {
        win_drag_out(files, image)
    }
    #[cfg(not(windows))]
    {
        let _ = (files, image);
        Err(DragOutError::UnsupportedOs)
    }
}

#[cfg(windows)]
fn win_drag_out(files: &[PathBuf], image: Option<&RgbaImage>) -> Result<bool, DragOutError> {
    use crate::clipboard::{
        alloc_hglobal, build_dib_bytes, build_dibv5_bytes, build_hdrop_bytes, png_clipboard_format,
    };
    use std::mem::ManuallyDrop;
    use tokentool_core::{encode_image_bytes, OutputImageFormat};
    use windows::core::{implement, Result as WinResult, HRESULT};
    use windows::Win32::Foundation::{
        BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC,
        E_NOTIMPL, S_OK,
    };
    use windows::Win32::System::Com::{
        IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumSTATDATA, DVASPECT_CONTENT,
        FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
    };
    use windows::Win32::System::Ole::{
        DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, CF_DIB,
        CF_DIBV5, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY,
    };
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
    use windows::Win32::UI::Shell::SHCreateStdEnumFmtEtc;

    const DATA_S_SAMEFORMATETC: HRESULT = HRESULT(0x0004_0130u32 as i32);

    #[implement(IDropSource)]
    struct SimpleDropSource;

    impl IDropSource_Impl for SimpleDropSource_Impl {
        fn QueryContinueDrag(
            &self,
            fescapepressed: BOOL,
            grfkeystate: MODIFIERKEYS_FLAGS,
        ) -> HRESULT {
            if fescapepressed.as_bool() {
                return DRAGDROP_S_CANCEL;
            }
            let left = (grfkeystate.0 & MK_LBUTTON.0) != 0;
            let right = (grfkeystate.0 & MK_RBUTTON.0) != 0;
            // Pressing the opposite mouse button during a drag cancels per OLE contract
            if left && right {
                return DRAGDROP_S_CANCEL;
            }
            if !left && !right {
                return DRAGDROP_S_DROP;
            }
            S_OK
        }

        fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    #[implement(IDataObject)]
    struct FileAndImageDataObject {
        hdrop_bytes: Vec<u8>,
        dib_bytes: Option<Vec<u8>>,
        dibv5_bytes: Option<Vec<u8>>,
        png_bytes: Option<Vec<u8>>,
        png_cf: u16,
    }

    impl FileAndImageDataObject {
        fn supported_formats(&self) -> Vec<FORMATETC> {
            let mut fmts = vec![FORMATETC {
                cfFormat: CF_HDROP.0,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            }];
            if self.png_cf != 0 && self.png_bytes.is_some() {
                fmts.push(FORMATETC {
                    cfFormat: self.png_cf,
                    ptd: std::ptr::null_mut(),
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                });
            }
            if self.dibv5_bytes.is_some() {
                fmts.push(FORMATETC {
                    cfFormat: CF_DIBV5.0,
                    ptd: std::ptr::null_mut(),
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                });
            }
            if self.dib_bytes.is_some() {
                fmts.push(FORMATETC {
                    cfFormat: CF_DIB.0,
                    ptd: std::ptr::null_mut(),
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                });
            }
            fmts
        }

        fn lookup(&self, fmt: &FORMATETC) -> Option<&[u8]> {
            if (fmt.tymed & (TYMED_HGLOBAL.0 as u32)) == 0
                || fmt.dwAspect != DVASPECT_CONTENT.0
                || fmt.lindex != -1
            {
                return None;
            }
            if fmt.cfFormat == CF_HDROP.0 {
                Some(&self.hdrop_bytes)
            } else if self.png_cf != 0 && fmt.cfFormat == self.png_cf {
                self.png_bytes.as_deref()
            } else if fmt.cfFormat == CF_DIBV5.0 {
                self.dibv5_bytes.as_deref()
            } else if fmt.cfFormat == CF_DIB.0 {
                self.dib_bytes.as_deref()
            } else {
                None
            }
        }
    }

    impl IDataObject_Impl for FileAndImageDataObject_Impl {
        fn GetData(&self, pformatetcin: *const FORMATETC) -> WinResult<STGMEDIUM> {
            if pformatetcin.is_null() {
                return Err(DV_E_FORMATETC.into());
            }
            let fmt = unsafe { *pformatetcin };
            let Some(bytes) = self.lookup(&fmt) else {
                return Err(DV_E_FORMATETC.into());
            };
            let hglobal = unsafe { alloc_hglobal(bytes) }
                .map_err(|_| windows::core::Error::from(DV_E_FORMATETC))?;

            Ok(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: hglobal },
                pUnkForRelease: ManuallyDrop::new(None),
            })
        }

        fn GetDataHere(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *mut STGMEDIUM,
        ) -> WinResult<()> {
            Err(E_NOTIMPL.into())
        }

        fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
            if pformatetc.is_null() {
                return DV_E_FORMATETC;
            }
            let fmt = unsafe { *pformatetc };
            if self.lookup(&fmt).is_some() {
                S_OK
            } else {
                DV_E_FORMATETC
            }
        }

        fn GetCanonicalFormatEtc(
            &self,
            pformatectin: *const FORMATETC,
            pformatetcout: *mut FORMATETC,
        ) -> HRESULT {
            if !pformatetcout.is_null() {
                unsafe {
                    if !pformatectin.is_null() {
                        *pformatetcout = *pformatectin;
                    } else {
                        *pformatetcout = FORMATETC::default();
                    }
                    (*pformatetcout).ptd = std::ptr::null_mut();
                }
            }
            DATA_S_SAMEFORMATETC
        }

        fn SetData(
            &self,
            _pformatetc: *const FORMATETC,
            _pmedium: *const STGMEDIUM,
            _frelease: BOOL,
        ) -> WinResult<()> {
            Err(E_NOTIMPL.into())
        }

        fn EnumFormatEtc(&self, dwdirection: u32) -> WinResult<IEnumFORMATETC> {
            // DATADIR_GET = 1
            if dwdirection != 1 {
                return Err(E_NOTIMPL.into());
            }
            let fmts = self.supported_formats();
            unsafe { SHCreateStdEnumFmtEtc(&fmts) }
        }

        fn DAdvise(
            &self,
            _pformatetc: *const FORMATETC,
            _advf: u32,
            _padvsink: Option<&IAdviseSink>,
        ) -> WinResult<u32> {
            Err(E_NOTIMPL.into())
        }

        fn DUnadvise(&self, _dwconnection: u32) -> WinResult<()> {
            Err(E_NOTIMPL.into())
        }

        fn EnumDAdvise(&self) -> WinResult<IEnumSTATDATA> {
            Err(E_NOTIMPL.into())
        }
    }

    let png_cf = png_clipboard_format() as u16;
    let data_obj: IDataObject = FileAndImageDataObject {
        hdrop_bytes: build_hdrop_bytes(files),
        dib_bytes: image.and_then(|im| build_dib_bytes(im).ok()),
        dibv5_bytes: image.and_then(|im| build_dibv5_bytes(im).ok()),
        png_bytes: image.and_then(|im| encode_image_bytes(im, OutputImageFormat::Png).ok()),
        png_cf,
    }
    .into();
    let drop_source: IDropSource = SimpleDropSource.into();

    struct OleGuard;
    impl Drop for OleGuard {
        fn drop(&mut self) {
            unsafe {
                OleUninitialize();
            }
        }
    }

    unsafe {
        OleInitialize(None)
            .map_err(|e| DragOutError::Failed(format!("OleInitialize failed: {e}")))?;
        let _ole_guard = OleGuard;
        let mut effect = DROPEFFECT::default();
        let hr = DoDragDrop(&data_obj, &drop_source, DROPEFFECT_COPY, &mut effect);
        if hr.is_err() {
            return Err(DragOutError::Failed(format!("DoDragDrop returned {hr:?}")));
        }
        Ok(hr == DRAGDROP_S_DROP && effect != DROPEFFECT(0))
    }
}
