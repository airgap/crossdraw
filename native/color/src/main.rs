#![forbid(unsafe_code)]

use crossdraw_color::{Image, Model, Profile, MAX_FILE, MAX_ICC};
use std::{
    env,
    ffi::OsStr,
    fs::File,
    io::{Read, Write},
    path::Path,
};

fn read(path: &OsStr, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let file = File::open(path).map_err(|e| format!("{path:?} {e}"))?;
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(format!("File exceeds {limit} bytes"));
    }
    Ok(bytes)
}

fn profile(name: &OsStr) -> Result<Profile, String> {
    match name.to_str() {
        Some("srgb") => Profile::srgb(),
        Some("display-p3") => Profile::display_p3(),
        Some("adobe-rgb") => Profile::adobe_rgb(),
        _ => Profile::from_icc(&read(name, MAX_ICC)?),
    }
}

fn open(path: &OsStr) -> Result<Image, String> {
    Image::decode(&read(path, MAX_FILE)?)
}

fn save(image: Image, path: &OsStr) -> Result<(), String> {
    let bytes = match Path::new(path)
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => image.png()?,
        Some("tiff" | "tif") => image.tiff()?,
        _ => return Err("Choose a .png or .tiff output file".into()),
    };
    let reopened = Image::decode(&bytes)?;
    if image.dimensions() != reopened.dimensions()
        || image.profile().icc() != reopened.profile().icc()
        || image.pixels() != reopened.pixels()
    {
        return Err("Encoded pixels or profile failed the reopen check".into());
    }
    let mut file = File::create_new(path).map_err(|e| format!("{path:?} {e}"))?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("Incomplete file {path:?} after write failure, {e}"))
}

fn coordinate(value: &OsStr) -> Result<u32, String> {
    value
        .to_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Expected a nonnegative coordinate".into())
}

fn main() -> Result<(), String> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [cmd,input,target,output] if cmd == "convert" => save(open(input)?.convert(&profile(target)?)?,output),
        [cmd,input,printer,display,output] if cmd == "proof" => save(open(input)?.soft_proof(&profile(printer)?,&profile(display)?)?,output),
        [cmd,input,x,y] if cmd == "sample" => {
            let image = open(input)?;
            let model = match image.profile().model() { Model::Rgb=>"RGBA",Model::Cmyk=>"CMYKA" };
            let sample = image.sample(coordinate(x)?,coordinate(y)?).ok_or("Sample outside image")?;
            println!("{model} {sample:?}");
            Ok(())
        },
        _ => Err("Use convert INPUT PROFILE OUTPUT, proof INPUT PRINTER.icc DISPLAY OUTPUT, or sample INPUT X Y. Inputs need embedded ICC. Profiles accept ICC paths, srgb, display-p3 or adobe-rgb. Outputs must be new PNG or TIFF paths.".into()),
    }
}
