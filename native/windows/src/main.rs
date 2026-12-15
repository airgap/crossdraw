#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(test, windows))]
mod curve;
#[cfg(any(test, windows))]
mod editor;
#[cfg(any(test, windows))]
mod lasso;
#[cfg(any(test, windows))]
mod linked;
#[cfg(any(test, windows))]
mod preferences;
#[cfg(any(test, windows))]
mod transform;
#[cfg(any(test, windows))]
mod view;

#[cfg(windows)]
mod win32;

#[cfg(windows)]
fn main() {
    if let Err(error) = win32::run() {
        win32::report(std::ptr::null_mut(), &error);
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Crossdraw for Windows requires Windows 10 or later.");
    std::process::exit(1);
}
