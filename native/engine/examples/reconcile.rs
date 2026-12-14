//! Compare copies offline without altering the original files (CROW-282).
use crossdraw_engine::{reconcile, Drawing, Reconciliation};
use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::process::ExitCode;

fn read_copy(path: &Path) -> Result<Vec<u8>, String> {
    const MAX: u64 = 16 << 20;
    let error = |e: std::io::Error| format!("{path:?}: {e}");
    if !fs::metadata(path).map_err(error)?.is_file() {
        return Err(format!("{path:?} is not a regular file"));
    }
    let file = File::open(path).map_err(error)?;
    let meta = file.metadata().map_err(error)?;
    if !meta.is_file() || meta.len() > MAX {
        return Err(format!("Expected a regular file up to 16 MiB at {path:?}"));
    }
    // A writer may still be extending the file after the metadata check.
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX + 1).read_to_end(&mut bytes).map_err(error)?;
    if bytes.len() as u64 > MAX {
        return Err(format!("{path:?} grew beyond 16 MiB"));
    }
    Ok(bytes)
}

fn compare(base: &Path, local: &Path, remote: &Path) -> Result<&'static str, String> {
    let base = read_copy(base)?;
    let local = Drawing::decode(&read_copy(local)?)?;
    let remote = read_copy(remote)?;
    Ok(match reconcile(&base, &local, &remote)? {
        Reconciliation::Same => "same",
        Reconciliation::KeepLocal => "keep-local",
        Reconciliation::TakeRemote(_) => "take-remote",
        Reconciliation::Conflict => "conflict",
    })
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [base, local, remote] = args.as_slice() else {
        eprintln!("usage: reconcile BASE.crow LOCAL.crow REMOTE.crow");
        return ExitCode::from(2);
    };
    match compare(base.as_ref(), local.as_ref(), remote.as_ref()) {
        Ok(decision) => {
            println!("{decision}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Cannot compare copies: {}", error.escape_debug());
            ExitCode::FAILURE
        }
    }
}
