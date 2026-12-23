use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;

use crate::diag;

/// Reads CF_UNICODETEXT from the clipboard.
pub fn get_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if let Err(error) = OpenClipboard(hwnd) {
            diag::record("OpenClipboard", error);
            return None;
        }

        let handle = match GetClipboardData(CF_UNICODETEXT.0 as u32) {
            Ok(handle) => handle,
            Err(error) => {
                diag::record("GetClipboardData", error);
                let _ = CloseClipboard();
                return None;
            }
        };
        if handle.is_invalid() {
            diag::record("GetClipboardData", "returned an invalid handle");
            let _ = CloseClipboard();
            return None;
        }

        let pointer = GlobalLock(HGLOBAL(handle.0)) as *const u16;
        let mut text = None;
        if !pointer.is_null() {
            let mut length = 0usize;
            while *pointer.add(length) != 0 {
                length += 1;
            }
            let units = std::slice::from_raw_parts(pointer, length);
            text = Some(String::from_utf16_lossy(units));
            let _ = GlobalUnlock(HGLOBAL(handle.0));
        } else {
            diag::record("GlobalLock", "clipboard data lock returned null");
        }

        let _ = CloseClipboard();
        text
    }
}

pub fn set_text(hwnd: HWND, text: &str) {
    unsafe {
        if let Err(error) = OpenClipboard(hwnd) {
            diag::record("OpenClipboard", error);
            return;
        }
        if let Err(error) = EmptyClipboard() {
            diag::record("EmptyClipboard", error);
        }

        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = units.len() * 2;

        match GlobalAlloc(GMEM_MOVEABLE, bytes) {
            Ok(handle) => {
                let pointer = GlobalLock(handle) as *mut u16;
                if !pointer.is_null() {
                    std::ptr::copy_nonoverlapping(units.as_ptr(), pointer, units.len());
                    let _ = GlobalUnlock(handle);
                    if let Err(error) = SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(handle.0))
                    {
                        diag::record("SetClipboardData", error);
                    }
                } else {
                    diag::record("GlobalLock", "clipboard buffer lock returned null");
                }
            }
            Err(error) => diag::record("GlobalAlloc", error),
        }

        let _ = CloseClipboard();
    }
}
