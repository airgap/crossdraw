use crossdraw_engine::Drawing;
use serde_json::json;
use std::env;
use std::error::Error;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use uuid::Uuid;

const USAGE:&str="Usage: psd_layer list SOURCE.psd | extract SOURCE.psd INDEX NEW.crow | replace SOURCE.psd INDEX EDIT.crow NEW.psd | replace-many SOURCE.psd NEW.psd INDEX EDIT.crow [INDEX EDIT.crow ...]";
// Each extracted part holds a full canvas, so a batch is capped like the decoded stack.
const EDIT_BUDGET: u64 = 64 << 20;

fn read(path: &OsStr, limit: u64) -> Result<Vec<u8>, Box<dyn Error>> {
    if !fs::metadata(path)?.is_file() {
        return Err("Choose a regular input file".into());
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err("Choose a regular input file".into());
    }
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err("Input exceeds the file size limit".into());
    }
    Ok(data)
}

fn copy_to(dest: &OsStr, data: &[u8]) -> Result<(), Box<dyn Error>> {
    let path = Path::new(dest);
    path.file_name().ok_or("Choose a new file name")?;
    let staged = path.with_file_name(format!(".crossdraw-{}", Uuid::new_v4()));
    let mut out = File::create_new(&staged)?;
    let result = (|| -> Result<(), Box<dyn Error>> {
        out.write_all(data)?;
        out.sync_all()?;
        drop(out);
        if fs::read(&staged)? != data {
            return Err("Output readback did not match".into());
        }
        // Publishing the checked bytes must fail if another app just created the destination.
        fs::hard_link(&staged, path).map_err(|error| {
            format!("Choose a new destination on a filesystem supporting hard links ({error})")
        })?;
        Ok(())
    })();
    if let Err(error) = fs::remove_file(&staged) {
        if result.is_ok() {
            return Err(format!(
                "Copy saved. Could not remove {} ({error})",
                staged.display()
            )
            .into());
        }
        eprintln!("Could not remove {} ({error})", staged.display());
    }
    result
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let [cmd, src, rest @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let original = read(src, 80 << 20)?;
    let index =
        |arg: &OsStr| -> Result<usize, Box<dyn Error>> { Ok(arg.to_str().ok_or(USAGE)?.parse()?) };
    match (cmd.to_str(), rest) {
        (Some("list"), []) => {
            let rows:Vec<_>=Drawing::psd_parts(&original)?.iter().enumerate()
                .map(|(i,p)|json!({"index":i,"name":p.name,"section":p.section,"parent":p.parent,"bounds":p.bounds,"hidden":p.hidden,"opacity":p.opacity})).collect();
            println!("{}", serde_json::to_string_pretty(&rows)?);
            Ok(())
        }
        (Some("extract"), [n, dest]) => {
            let drawing = Drawing::decode_psd_part(&original, index(n)?)?;
            let bytes = drawing.encode()?;
            if !Drawing::decode(&bytes)?.matches_project(&drawing) {
                return Err("Layer project readback differs".into());
            }
            copy_to(dest, &bytes)
        }
        (Some("replace"), [n, edit, dest]) => {
            let drawing = Drawing::decode(&read(edit, 16 << 20)?)?;
            let i = index(n)?;
            let bytes = drawing.encode_psd_part(&original, i)?;
            let opened = Drawing::decode_psd_part(&bytes, i)?;
            if opened.layer_pixels(0) != drawing.layer_pixels(0) {
                return Err("Edited layer readback differs".into());
            }
            copy_to(dest, &bytes)
        }
        (Some("replace-many"), [dest, pairs @ ..]) if !pairs.is_empty() && pairs.len() % 2 == 0 => {
            // Cheap refusals come before any edit is read or decoded.
            if fs::symlink_metadata(dest).is_ok() {
                return Err("Choose a new destination".into());
            }
            let mut indexes = Vec::with_capacity(pairs.len() / 2);
            for pair in pairs.chunks_exact(2) {
                let i = index(&pair[0])?;
                if indexes.contains(&i) {
                    return Err(format!("Layer {i} is listed more than once").into());
                }
                indexes.push(i);
            }
            let mut edits = Vec::with_capacity(indexes.len());
            let mut decoded = 0;
            for (&i, pair) in indexes.iter().zip(pairs.chunks_exact(2)) {
                let drawing = Drawing::decode(&read(&pair[1], 16 << 20)?)?;
                decoded += u64::from(drawing.width()) * u64::from(drawing.height()) * 4;
                if decoded > EDIT_BUDGET {
                    return Err("Layer edits exceed 64 MiB for one pass; save fewer at once".into());
                }
                edits.push((i, drawing));
            }
            let refs: Vec<_> = edits.iter().map(|(i, d)| (*i, d)).collect();
            // The engine reopens the copy and reads every edited layer back before returning.
            let bytes = Drawing::encode_psd_parts(&original, &refs)?;
            copy_to(dest, &bytes)
        }
        _ => Err(USAGE.into()),
    }
}
