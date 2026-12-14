use super::last_error;
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{
            GetLastError, GlobalFree, SetLastError, ERROR_ACCESS_DENIED, ERROR_SUCCESS, HGLOBAL,
            HWND,
        },
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{
                GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
            },
        },
    },
};

// Matches the File > Place PNG read cap so both paste sources accept the same images.
const LIMIT: usize = 16 * 1024 * 1024;
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

pub(super) unsafe fn read_png(hwnd: HWND) -> Result<Vec<u8>, String> {
    let format = png_format()?;
    with_clipboard(hwnd, "Clipboard is busy. Try pasting again.", || {
        // The owner may replace or free the memory as soon as CloseClipboard returns.
        let handle = GetClipboardData(format);
        if handle.is_null() {
            return Err("Clipboard has no PNG. Copy a PNG or use File > Place PNG.".into());
        }
        let size = GlobalSize(handle);
        if size == 0 {
            return Err(last_error());
        }
        if size > LIMIT {
            return Err("Clipboard PNG must be at most 16 MiB.".into());
        }
        let data = GlobalLock(handle);
        if data.is_null() {
            return Err(last_error());
        }
        let png = std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec();
        // GlobalUnlock returns 0 both on failure and when the lock count reaches zero.
        SetLastError(ERROR_SUCCESS);
        if GlobalUnlock(handle) == 0 && GetLastError() != ERROR_SUCCESS {
            return Err(last_error());
        }
        Ok(png)
    })
}

pub(super) unsafe fn write_png(hwnd: HWND, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > LIMIT {
        return Err("PNG must be at most 16 MiB to copy.".into());
    }
    if !bytes.starts_with(SIGNATURE) {
        return Err("Only PNG data can be copied as PNG.".into());
    }
    // A null owner lets EmptyClipboard succeed but makes SetClipboardData fail, wiping the clipboard.
    if hwnd.is_null() {
        return Err("Copying needs an owner window.".into());
    }
    let format = png_format()?;
    // Keep the previous clipboard contents intact on allocation failure.
    let memory = global_copy(bytes)?;
    with_clipboard(hwnd, "Clipboard is busy. Try copying again.", || {
        SetLastError(ERROR_SUCCESS);
        if EmptyClipboard() == 0 {
            return Err(failure("EmptyClipboard"));
        }
        SetLastError(ERROR_SUCCESS);
        if SetClipboardData(format, memory.0).is_null() {
            return Err(failure("SetClipboardData"));
        }
        // The system owns the allocation only once SetClipboardData succeeds.
        std::mem::forget(memory);
        Ok(())
    })
}

struct Global(HGLOBAL);

impl Drop for Global {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.0);
        }
    }
}

unsafe fn global_copy(bytes: &[u8]) -> Result<Global, String> {
    // GlobalSize can expose allocation padding to other applications.
    let memory = Global(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len()));
    if memory.0.is_null() {
        return Err(last_error());
    }
    let size = GlobalSize(memory.0);
    if size == 0 {
        return Err(last_error());
    }
    if size > LIMIT {
        return Err("Clipboard PNG must be at most 16 MiB.".into());
    }
    let data = GlobalLock(memory.0);
    if data.is_null() {
        return Err(last_error());
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>(), bytes.len());
    SetLastError(ERROR_SUCCESS);
    if GlobalUnlock(memory.0) == 0 && GetLastError() != ERROR_SUCCESS {
        return Err(last_error());
    }
    Ok(memory)
}

unsafe fn png_format() -> Result<u32, String> {
    let format = RegisterClipboardFormatW(w!("PNG"));
    if format == 0 {
        return Err(last_error());
    }
    Ok(format)
}

// Some clipboard calls can fail without setting an error code, which would otherwise read as success.
unsafe fn failure(call: &str) -> String {
    if GetLastError() == ERROR_SUCCESS {
        format!("{call} failed.")
    } else {
        last_error()
    }
}

unsafe fn with_clipboard<T>(
    hwnd: HWND,
    busy: &str,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    // Clipboard managers can briefly own the lock immediately after a copy.
    let mut retries = 4;
    while OpenClipboard(hwnd) == 0 {
        if GetLastError() != ERROR_ACCESS_DENIED {
            return Err(failure("OpenClipboard"));
        }
        if retries == 0 {
            return Err(busy.into());
        }
        retries -= 1;
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let result = work();
    if CloseClipboard() == 0 {
        let close = failure("CloseClipboard");
        return Err(match result {
            Err(failed) => format!("{failed} Closing the clipboard also failed. {close}"),
            Ok(_) => close,
        });
    }
    result
}

// These never open the clipboard, so they cannot disturb a host clipboard bridged by Wine.
#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;

    fn png(len: usize) -> Vec<u8> {
        let mut bytes = SIGNATURE.to_vec();
        bytes.resize(len, 0);
        bytes
    }

    #[test]
    fn write_rejects_oversized_png_before_touching_the_clipboard() {
        let error = unsafe { write_png(null_mut(), &png(LIMIT + 1)) }.unwrap_err();
        assert!(error.contains("16 MiB"), "{error}");
    }

    #[test]
    fn write_accepts_exactly_the_limit_but_still_needs_an_owner() {
        let error = unsafe { write_png(null_mut(), &png(LIMIT)) }.unwrap_err();
        assert!(!error.contains("16 MiB"), "{error}");
        assert!(error.contains("owner window"), "{error}");
    }

    #[test]
    fn write_rejects_non_png_and_empty_data() {
        for bytes in [&b""[..], &b"GIF89a"[..], &SIGNATURE[..7]] {
            let error = unsafe { write_png(null_mut(), bytes) }.unwrap_err();
            assert!(error.contains("Only PNG"), "{error}");
        }
    }

    #[test]
    fn global_copy_holds_exact_unlocked_bytes() {
        let bytes: Vec<u8> = SIGNATURE.iter().copied().chain(0..=255).collect();
        unsafe {
            let memory = global_copy(&bytes).unwrap();
            let size = GlobalSize(memory.0);
            assert!(size >= bytes.len());
            let data = GlobalLock(memory.0);
            assert!(!data.is_null());
            let copied = std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec();
            SetLastError(ERROR_SUCCESS);
            assert!(GlobalUnlock(memory.0) == 0 && GetLastError() == ERROR_SUCCESS);
            assert_eq!(&copied[..bytes.len()], bytes);
            assert!(copied[bytes.len()..].iter().all(|&b| b == 0));
        }
    }
}
