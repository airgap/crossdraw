use crossdraw_engine::comic_panel;
use crossdraw_engine::illustration::{
    export_svg, pdf::comic_pdf, render, render_transparent, sketch,
};
use crossdraw_engine::{list_linked_pngs, list_mask_layers, refresh_linked_png, MaskCopy};
use std::env;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

const USAGE: &str = "Usage: illustration PROJECT.crow PAGE REGULAR.ttf BOLD.ttf NEW.png \
    | illustration transparent PROJECT.crow PAGE REGULAR.ttf BOLD.ttf NEW.png \
    | illustration pdf|print-pdf PROJECT.crow PAGE[,PAGE...] REGULAR.ttf BOLD.ttf NEW.pdf \
    | illustration sketch PROJECT.crow PAGE RRGGBB DIAMETER SAMPLES.json NEW.crow \
    | illustration svg PROJECT.crow PAGE NEW.svg \
    | illustration panel|bare-panel PROJECT.crow PAGE NEW.crow \
    | illustration upgrade PROJECT.crow NEW.crow \
    | illustration links PROJECT.crow | illustration refresh PROJECT.crow NUMBER SOURCE.png NEW.crow \
    | illustration layers PROJECT.crow | illustration move-layer PROJECT.crow NUMBER DX DY NEW.crow \
    | illustration curves PROJECT.crow | illustration subdivide PROJECT.crow NUMBER NEW.crow \
    | illustration masks PROJECT.crow \
    | illustration enable-mask|disable-mask PROJECT.crow NUMBER NEW.crow";

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    let limit = 16 * 1024 * 1024;
    File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut data))
        .map_err(|e| format!("{path:?}: {e}"))?;
    if data.len() as u64 > limit {
        return Err(format!("{path:?} exceeds 16 MiB"));
    }
    Ok(data)
}

fn write_new(out: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut f = File::create_new(out).map_err(|e| format!("{out:?}: {e}"))?;
    if let Err(e) = f.write_all(bytes).and_then(|_| f.sync_all()) {
        drop(f);
        fs::remove_file(out)
            .map_err(|cleanup| format!("{e}. Removing partial output {out:?} failed: {cleanup}"))?;
        return Err(e.to_string());
    }
    Ok(())
}

fn one_based(arg: &OsStr, what: &str) -> Result<usize, String> {
    arg.to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .and_then(|n| n.checked_sub(1))
        .ok_or_else(|| format!("{what} numbers start at 1"))
}

fn state(enabled: bool) -> &'static str {
    if enabled {
        "enabled"
    } else {
        "disabled"
    }
}

fn masks(input: &Path) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    for (i, m) in list_mask_layers(&read(input)?)?.iter().enumerate() {
        writeln!(
            stdout,
            "{}\t{}\t{:?}\t{:?}",
            i + 1,
            state(m.enabled),
            m.name,
            m.board_name
        )
        .map_err(|e| format!("stdout: {e}"))?;
    }
    stdout.flush().map_err(|e| format!("stdout: {e}"))
}

fn toggle(input: &Path, number: &OsStr, out: &Path, enable: bool) -> Result<(), String> {
    let index = one_based(number, "Mask")?;
    let bytes = read(input)?;
    let list = list_mask_layers(&bytes)?;
    let mask = list.get(index).ok_or_else(|| {
        format!(
            "{input:?} has {} editable masks. List them with `illustration masks`",
            list.len()
        )
    })?;
    let mut copy = MaskCopy::open(&bytes, &mask.board_id, &mask.layer_id)?;
    if !copy.set_enabled(enable) {
        return Err(format!("Mask {} is already {}", index + 1, state(enable)));
    }
    write_new(out, &copy.save()?)
}

fn main() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd, input, pages, regular, bold, out] if cmd == "pdf" || cmd == "print-pdf" => {
            let boards = pages
                .to_str()
                .ok_or(USAGE)?
                .split(',')
                .map(|page| one_based(OsStr::new(page), "Page"))
                .collect::<Result<Vec<_>, _>>()?;
            let export = if cmd == "print-pdf" {
                crossdraw_engine::illustration::pdf::print_pdf
            } else {
                comic_pdf
            };
            let pdf = export(
                &read(input.as_ref())?,
                &boards,
                &read(regular.as_ref())?,
                &read(bold.as_ref())?,
            )?;
            write_new(out.as_ref(), &pdf)
        }
        [cmd, input, page, color, width, samples, out] if cmd == "sketch" => {
            let hex = color
                .to_str()
                .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or(USAGE)?;
            let rgb = u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?;
            let diameter = width
                .to_str()
                .ok_or(USAGE)?
                .parse::<f32>()
                .map_err(|e| e.to_string())?;
            let samples: Vec<[f32; 3]> = serde_json::from_slice(&read(samples.as_ref())?)
                .map_err(|e| format!("Expected an array of [x, y, pressure] samples: {e}"))?;
            let copy = sketch(
                &read(input.as_ref())?,
                one_based(page, "Page")?,
                rgb,
                diameter,
                &samples,
            )?;
            write_new(out.as_ref(), &copy)
        }
        [cmd, input] if cmd == "layers" => {
            let copy = crossdraw_engine::LayerVisibility::open(&read(input.as_ref())?)?;
            for (i, layer) in copy.layers().iter().enumerate() {
                if !copy.can_translate(&layer.board_id, &layer.path)? {
                    continue;
                }
                if let Some([x, y]) = copy.position(&layer.board_id, &layer.path)? {
                    println!(
                        "{} · {} · {} · {x}, {y}",
                        i + 1,
                        layer.board_name,
                        layer.name
                    );
                }
            }
            Ok(())
        }
        [cmd, input, number, dx, dy, out] if cmd == "move-layer" => {
            let mut copy = crossdraw_engine::LayerVisibility::open(&read(input.as_ref())?)?;
            let layers = copy.layers();
            let layer = layers
                .get(one_based(number, "Layer")?)
                .ok_or("Choose a layer listed by illustration layers")?;
            let delta = |d: &OsStr| d.to_str().ok_or(USAGE)?.parse::<f64>().map_err(|_| USAGE);
            if !copy.translate(&layer.board_id, &layer.path, delta(dx)?, delta(dy)?)? {
                return Err("The move left the layer in the same position".into());
            }
            write_new(out.as_ref(), &copy.save()?)
        }
        [cmd, input] if cmd == "curves" => {
            let bytes = read(input.as_ref())?;
            for (i, curve) in crossdraw_engine::list_cubic_segments(&bytes)?
                .iter()
                .enumerate()
            {
                println!(
                    "{} · {} · {} · {} segment {}",
                    i + 1,
                    curve.name,
                    curve.board_name,
                    curve.path_id,
                    curve.segment
                );
            }
            Ok(())
        }
        [cmd, input, number, out] if cmd == "subdivide" => {
            let bytes = read(input.as_ref())?;
            let list = crossdraw_engine::list_cubic_segments(&bytes)?;
            let target = list
                .get(one_based(number, "Curve")?)
                .ok_or("Choose a curve listed by illustration curves")?;
            let curve = crossdraw_engine::CubicHandles::open(
                &bytes,
                &target.board_id,
                &target.layer_id,
                &target.path_id,
                target.segment,
            )?;
            write_new(out.as_ref(), &curve.subdivide()?)
        }
        [cmd, input, page, out] if cmd == "svg" => {
            let svg = export_svg(&read(input.as_ref())?, one_based(page, "Page")?)?;
            write_new(out.as_ref(), svg.as_bytes())
        }
        // `panel` adds the browser's empty lettering layer too. `bare-panel` leaves it out, so
        // the page still exports as SVG, and as PNG or PDF without fonts.
        [cmd, input, page, out] if cmd == "panel" || cmd == "bare-panel" => {
            let copy = comic_panel(
                &read(input.as_ref())?,
                one_based(page, "Page")?,
                cmd == "panel",
            )?;
            write_new(out.as_ref(), &copy)
        }
        [cmd, input, out] if cmd == "upgrade" => {
            let copy = crossdraw_engine::upgrade_project(&read(input.as_ref())?)?;
            write_new(out.as_ref(), &copy)
        }
        [cmd, input, page, regular, bold, out] if cmd == "transparent" => {
            let bytes = render_transparent(
                &read(input.as_ref())?,
                one_based(page, "Page")?,
                &read(regular.as_ref())?,
                &read(bold.as_ref())?,
            )?;
            write_new(out.as_ref(), &bytes)
        }
        [cmd, input] if cmd == "links" => {
            let mut stdout = io::stdout().lock();
            for (i, (info, name)) in list_linked_pngs(&read(input.as_ref())?)?.iter().enumerate() {
                writeln!(
                    stdout,
                    "{}\t{:?}\t{:?}\t{:?}\t{}x{}",
                    i + 1,
                    info.board_name,
                    info.name,
                    name,
                    info.width,
                    info.height
                )
                .map_err(|e| e.to_string())?;
            }
            stdout.flush().map_err(|e| e.to_string())
        }
        [cmd, input, number, source, out] if cmd == "refresh" => {
            let bytes = read(input.as_ref())?;
            let index = one_based(number, "Image")?;
            let targets = list_linked_pngs(&bytes)?;
            let (info, expected) = targets
                .get(index)
                .ok_or("Choose a source listed by illustration links")?;
            let path = Path::new(source);
            if path.file_name().and_then(OsStr::to_str) != Some(expected) {
                return Err(format!("Select {expected:?}"));
            }
            let copy = refresh_linked_png(&bytes, &info.layer_id, expected, &read(path)?)?;
            if bytes == copy {
                return Err("The selected file already matches the saved source".into());
            }
            write_new(out.as_ref(), &copy)
        }
        [input, page, regular, bold, out] => {
            let index = one_based(page, "Page")?;
            let bytes = render(
                &read(input.as_ref())?,
                index,
                &read(regular.as_ref())?,
                &read(bold.as_ref())?,
            )?;
            write_new(out.as_ref(), &bytes)
        }
        [cmd, input] if cmd == "masks" => masks(input.as_ref()),
        [cmd, input, number, out] if cmd == "enable-mask" || cmd == "disable-mask" => {
            toggle(input.as_ref(), number, out.as_ref(), cmd == "enable-mask")
        }
        _ => Err(USAGE.into()),
    }
}
