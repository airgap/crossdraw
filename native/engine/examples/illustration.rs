use crossdraw_engine::illustration::render;
use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    let limit = 16 * 1024 * 1024;
    File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut data))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if data.len() as u64 > limit {
        return Err(format!("{} exceeds 16 MiB", path.display()));
    }
    Ok(data)
}

fn main() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [input, page, regular, bold, out] = args.as_slice() else {
        return Err("Usage: illustration PROJECT.crow PAGE REGULAR.ttf BOLD.ttf NEW.png".into());
    };
    let index = page
        .to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
        .ok_or("Page numbers start at 1")?;
    let bytes = render(
        &read(input.as_ref())?,
        index,
        &read(regular.as_ref())?,
        &read(bold.as_ref())?,
    )?;
    let mut f = File::create_new(out).map_err(|e| format!("{out:?}: {e}"))?;
    if let Err(e) = f.write_all(&bytes).and_then(|_| f.sync_all()) {
        drop(f);
        fs::remove_file(out)
            .map_err(|cleanup| format!("{e}. Removing partial output {out:?} failed: {cleanup}"))?;
        return Err(e.to_string());
    }
    Ok(())
}
