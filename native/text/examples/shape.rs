use crossdraw_text::{shape, Font, Style};
use std::error::Error;

fn setting(s: &str) -> Result<([u8; 4], &str), Box<dyn Error>> {
    let (tag, value) = s.split_once('=').ok_or("Expected tag=value")?;
    Ok((tag.as_bytes().try_into()?, value))
}

// Font paths follow the text in fallback order. Axis settings apply to the primary face.
fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let text = args.next().ok_or("Expected text followed by font files")?;
    let mut vertical = false;
    let mut fonts = Vec::new();
    let mut features = Vec::new();
    let mut axes = Vec::new();
    for arg in args {
        if arg == "--vertical" {
            vertical = true;
        } else if let Some(axis) = arg.strip_prefix("--axis=") {
            let (tag, value) = setting(axis)?;
            axes.push((tag, value.parse()?));
        } else if let Some(feature) = arg.strip_prefix("--feature=") {
            let (tag, value) = setting(feature)?;
            features.push((tag, value.parse()?));
        } else {
            fonts.push(std::fs::read(arg)?);
        }
    }
    let faces = fonts
        .iter()
        .enumerate()
        .map(|(i, bytes)| Font::new(bytes, 0, if i == 0 { &axes } else { &[] }))
        .collect::<Result<Vec<_>, _>>()?;
    let style = Style {
        size_px: 1000.,
        line_height_px: 1200.,
        vertical,
        language: None,
        features: &features,
    };
    for (i, line) in shape(&text, &faces, &style)?.iter().enumerate() {
        for run in &line.runs {
            for g in &run.glyphs {
                println!(
                    "{}\t{}\t{:?}\t{}\t{}\t{}\t{}\t{}\t{}",
                    i, run.font_index, run.flow, run.rtl, g.id, g.cluster, g.x, g.y, g.advance
                );
            }
        }
    }
    Ok(())
}
