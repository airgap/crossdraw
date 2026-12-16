//! Stored OpenType features and variable font axes in comic proof text layers.
#![cfg(feature = "illustration")]

use crossdraw_color::Image;
use crossdraw_engine::illustration::render;
use crossdraw_text::{shape, Flow, Font, Style};
use serde_json::{json, Map, Value};

fn file(doc: &Value) -> Vec<u8> {
    let payload = rmp_serde::to_vec_named(doc).unwrap();
    let mut out = b"DESIGN\x03\x00\x00\x00\x00\x00".to_vec();
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

// Big-endian 16-bit words. Negative values are two's complement and 32-bit fields are
// written as their high then low word.
fn words(values: &[i32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|&v| (v as u16).to_be_bytes())
        .collect()
}

// A simple glyph: one contour of four on-curve points, a block 1000 units wide and
// `height` tall standing on the baseline.
#[rustfmt::skip]
fn block(height: i32) -> Vec<u8> {
    words(&[1, 0, 0, 1000, height, 3, 0, 0x0101, 0x0101,
        0, 1000, 0, -1000, 0, 0, height, 0])
}

// Under the DFLT script, `feature` swaps "H" (glyph 2) for glyph 3 through one format 1
// single substitution with a glyph delta of one.
fn gsub(feature: &[u8; 4]) -> Vec<u8> {
    // Header with script, feature and lookup list offsets, then the script count.
    let mut table = words(&[1, 0, 10, 30, 44, 1]);
    table.extend(b"DFLT");
    // Script offset; default LangSys with no required feature and feature 0; one feature.
    table.extend(words(&[8, 4, 0, 0, 0xffff, 1, 0, 1]));
    table.extend(feature);
    #[rustfmt::skip]
    let lookups = words(&[
        8, 0, 1, 0, // Feature: no parameters, lookup 0.
        1, 4, // Lookup list with one lookup.
        1, 0, 1, 8, // Single substitution lookup with one subtable.
        1, 6, 1, // Format 1, coverage offset, glyph delta.
        1, 1, 2, // Coverage of glyph 2.
    ]);
    table.extend(lookups);
    table
}

// One wght axis from `min` through `default` to 900.
fn fvar(min: i32, default: i32) -> Vec<u8> {
    let mut table = words(&[1, 0, 16, 2, 1, 20, 0, 8]);
    table.extend(b"wght");
    table.extend(words(&[min, 0, default, 0, 900, 0, 0, 256]));
    table
}

// At wght 900, glyph 2's right edge and its advance phantom point move 500 units right,
// so both its outline and its advance grow from 10px to 15px at a 10px font size.
fn gvar() -> Vec<u8> {
    // One axis, no shared tuples, four glyphs and short offsets: only glyph 2 has data.
    let mut table = words(&[1, 0, 1, 0, 0, 30, 4, 0, 0, 30, 0, 0, 0, 14, 14]);
    // One tuple with an embedded peak at +1 that covers every point.
    table.extend(words(&[1, 10, 18, 0x8000, 0x4000]));
    // X deltas for the four outline points, then the left, right, top and bottom
    // phantom points, as one run of words. Then a run of eight zero Y deltas.
    table.push(0x47);
    table.extend(words(&[0, 500, 500, 0, 0, 500, 0, 0]));
    table.push(0x87);
    table
}

// A TrueType face with a 1000-unit em, ascender 800, descender -200 and a 1000-unit
// advance for every glyph. Space maps to the empty glyph 1 and "H", "★", "ー" and "中" to a
// block of `height` units; glyph 3 is a 400-unit block reached only through `smcp`. A
// variable face adds the wght axis above, from 100 through the default 400 to 900.
fn font(height: i32, variable: bool) -> Vec<u8> {
    build(height, variable.then_some((100, 400)), false)
}

// `font`, with the wght axis running from `axis.0` through the default `axis.1` to 900,
// and with `notdef` giving .notdef a 400-unit box outline as most real fonts do.
fn build(height: i32, axis: Option<(i32, i32)>, notdef: bool) -> Vec<u8> {
    assemble(height, axis, notdef, b"smcp")
}

// `build`, with `feature` instead of `smcp` reaching glyph 3.
fn assemble(height: i32, axis: Option<(i32, i32)>, notdef: bool, feature: &[u8; 4]) -> Vec<u8> {
    let mut glyf = if notdef { block(400) } else { Vec::new() };
    let start = glyf.len() as i32;
    glyf.extend(block(height));
    glyf.extend(block(400));
    #[rustfmt::skip]
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"GSUB", gsub(feature)),
        (*b"cmap", words(&[0, 1, 3, 10, 0, 12, 12, 0, 0, 76, 0, 0, 0, 5,
            0, 0x20, 0, 0x20, 0, 1, 0, 0x48, 0, 0x48, 0, 2,
            0, 0x2605, 0, 0x2605, 0, 2, 0, 0x30fc, 0, 0x30fc, 0, 2,
            0, 0x4e2d, 0, 0x4e2d, 0, 2])),
        (*b"glyf", glyf),
        (*b"head", words(&[1, 0, 1, 0, 0, 0, 0x5f0f, 0x3cf5, 0, 1000, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 1000, 800, 0, 8, 2, 1, 0])),
        (*b"hhea", words(&[1, 0, 800, -200, 0, 1000, 0, 0, 1000, 1, 0, 0, 0, 0, 0, 0, 0, 4])),
        (*b"hmtx", words(&[1000, 0, 1000, 0, 1000, 0, 1000, 0])),
        // Long offsets: space has no outline, and .notdef only has one when `notdef`.
        (*b"loca", words(&[0, 0, 0, start, 0, start, 0, start + 34, 0, start + 68])),
        (*b"maxp", words(&[1, 0, 4, 4, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0])),
    ];
    if let Some((min, default)) = axis {
        tables.push((*b"fvar", fvar(min, default)));
        tables.push((*b"gvar", gvar()));
    }
    // Table records must be sorted by tag for lookup.
    tables.sort_by_key(|(tag, _)| *tag);
    let count = tables.len() as i32;
    let power = 1 << count.ilog2();
    let mut font = words(&[
        1,
        0,
        count,
        16 * power,
        power.ilog2() as i32,
        16 * (count - power),
    ]);
    let mut data = Vec::new();
    for (tag, table) in &tables {
        let at = (12 + 16 * tables.len() + data.len()) as i32;
        font.extend(tag);
        font.extend(words(&[0, 0, at >> 16, at & 0xffff, 0, table.len() as i32]));
        data.extend(table);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    font.extend(data);
    font
}

// Black 10px text with 10px lines, its first line top at (2, 3) and baseline at y 11.
fn layer(text: &str) -> Value {
    json!({
      "type":"text","id":"words","name":"Words","visible":true,"opacity":1,"locked":false,
      "transform":{"x":2,"y":3,"scaleX":1,"scaleY":1,"rotation":0},"blendMode":"normal",
      "text":text,"fontFamily":"sans-serif","fontSize":10,"fontWeight":"normal",
      "fontStyle":"normal","textAlign":"left","lineHeight":1,"letterSpacing":0,"color":"#000000"
    })
}

fn page(layer: &Value) -> Value {
    json!({"id":"book","metadata":{"colorspace":"srgb"},"artboards":[
      {"id":"page","name":"Page","x":0,"y":0,"width":40,"height":40,
       "backgroundColor":"#ffffff","layers":[layer]}
    ]})
}

// Renders `layer` alone on a white 40 x 40 page.
fn typeset(layer: &Value, regular: &[u8], bold: &[u8]) -> Result<Vec<u8>, String> {
    render(&file(&page(layer)), 0, regular, bold)
}

// Each mark is a pixel that must be solid black ink or the untouched white page.
fn marks(png: &[u8], marks: &[(u32, u32, bool)]) -> Result<(), String> {
    let page = Image::decode(png)?;
    for &(x, y, ink) in marks {
        let want: &[u8] = if ink { &[0, 0, 0, 255] } else { &[255; 4] };
        assert_eq!(page.sample(x, y), Some(want), "{x},{y}");
    }
    Ok(())
}

// A wght entry as the browser stores it for the test face's axis.
fn wght(value: f64) -> Value {
    json!({"tag":"wght","name":"Weight","min":100,"max":900,"default":400,"value":value})
}

fn refused(layer: &Value, regular: &[u8], bold: &[u8], message: &str) {
    let error = typeset(layer, regular, bold).unwrap_err();
    assert!(error.contains(message), "{error} should mention {message}");
}

#[test]
fn stored_weight_widens_outlines_and_advances_alike() -> Result<(), String> {
    let var = font(800, true);
    let plain = typeset(&layer("HH"), &var, &var)?;
    marks(&plain, &[(5, 7, true), (21, 7, true), (23, 7, false)])?;
    let mut heavy = layer("HH");
    heavy["fontVariationAxes"] = json!([wght(900.)]);
    let wide = typeset(&heavy, &var, &var)?;
    // Each outline is 15px wide and the second starts at the 15px shaped advance, so the
    // pair covers x 2..32. Unvaried outlines would leave x 14 blank; unvaried advances
    // would end the pair at x 27.
    #[rustfmt::skip]
    let expected = [
        (14, 7, true), (16, 7, true), (18, 7, true), (31, 7, true), (33, 7, false),
        (5, 12, false),
    ];
    marks(&wide, &expected)?;
    // The browser sets the axis as a canvas weight rounded like Math.round.
    heavy["fontVariationAxes"][0]["value"] = json!(899.5);
    assert_eq!(typeset(&heavy, &var, &var)?, wide);
    // The face's default coordinates draw exactly like a layer without axes.
    heavy["fontVariationAxes"] = json!([wght(400.)]);
    assert_eq!(typeset(&heavy, &var, &var)?, plain);
    Ok(())
}

#[test]
fn area_text_breaks_lines_with_the_varied_advances() -> Result<(), String> {
    let var = font(800, true);
    let mut area = layer("H H");
    area["textMode"] = json!("area");
    area["textWidth"] = json!(35);
    // 30px at the default weight fits on one line.
    marks(
        &typeset(&area, &var, &var)?,
        &[(25, 7, true), (5, 17, false)],
    )?;
    // 15 + 10 + 15 = 40px at wght 900 does not, so each "H" takes its own line.
    area["fontVariationAxes"] = json!([wght(900.)]);
    #[rustfmt::skip]
    let expected = [
        (16, 7, true), (25, 7, false), (5, 17, true), (16, 17, true), (18, 17, false),
    ];
    marks(&typeset(&area, &var, &var)?, &expected)?;
    Ok(())
}

#[test]
fn letter_spaced_characters_are_measured_with_the_same_axes_and_features() -> Result<(), String> {
    let var = font(800, true);
    let mut spaced = layer("HH");
    spaced["letterSpacing"] = json!(2);
    spaced["fontVariationAxes"] = json!([wght(900.)]);
    // 15px glyphs, the second one 15 + 2px after the first.
    #[rustfmt::skip]
    let expected = [
        (16, 7, true), (18, 7, false), (20, 7, true), (33, 7, true), (35, 7, false),
    ];
    marks(&typeset(&spaced, &var, &var)?, &expected)?;
    let mut small = layer("HH");
    small["letterSpacing"] = json!(2);
    small["openTypeFeatures"] = json!({"smcp": true});
    // 4px tall substituted glyphs at x 2..12 and 14..24.
    #[rustfmt::skip]
    let expected = [
        (5, 5, false), (5, 9, true), (13, 9, false), (15, 9, true), (25, 9, false),
    ];
    marks(&typeset(&small, &var, &var)?, &expected)?;
    Ok(())
}

#[test]
fn enabled_features_substitute_glyphs_and_other_entries_change_nothing() -> Result<(), String> {
    let face = font(800, false);
    let plain = typeset(&layer("HH"), &face, &face)?;
    marks(&plain, &[(5, 5, true), (15, 5, true)])?;
    let mut small = layer("HH");
    small["openTypeFeatures"] = json!({"smcp": true, "kern": false});
    #[rustfmt::skip]
    let expected = [
        (5, 5, false), (5, 9, true), (15, 5, false), (15, 9, true), (25, 9, false),
    ];
    marks(&typeset(&small, &face, &face)?, &expected)?;
    // False entries are dropped as in the browser instead of disabling defaults. Default
    // features and features the face lacks leave the glyphs as they are.
    for request in [
        json!({"smcp": false}),
        json!({"kern": false, "liga": false}),
        json!({"liga": true, "kern": true}),
        json!({"cv1 ": true}),
        json!({}),
        json!([]),
        json!(null),
    ] {
        let mut layer = layer("HH");
        layer["openTypeFeatures"] = request.clone();
        assert_eq!(typeset(&layer, &face, &face)?, plain, "{request}");
    }
    Ok(())
}

#[test]
fn stored_weight_replaces_font_weight_and_static_faces_keep_their_own_weight() -> Result<(), String>
{
    // Regular blocks reach y 3 and bold ones only y 5, so the face in use is visible.
    let (regular, bold) = (font(800, false), font(600, false));
    let tall = [(5, 4, true), (5, 9, true)];
    let short = [(5, 4, false), (5, 9, true)];
    let cases = [
        ("normal", None, &tall),
        ("bold", None, &short),
        ("bold", Some(400.), &tall),
        ("bold", Some(399.5), &tall),
        ("normal", Some(700.), &short),
        ("normal", Some(700.4), &short),
    ];
    for (weight, axis, expected) in cases {
        let mut layer = layer("H");
        layer["fontWeight"] = json!(weight);
        if let Some(value) = axis {
            layer["fontVariationAxes"] = json!([wght(value)]);
        }
        marks(&typeset(&layer, &regular, &bold)?, expected)?;
    }
    let mut between = layer("H");
    between["fontVariationAxes"] = json!([wght(550.)]);
    refused(&between, &regular, &bold, "wght 550");
    // A regular face with a wght axis takes every stored weight, even over a bold face.
    let var = font(800, true);
    let mut heavy = layer("H");
    heavy["fontWeight"] = json!("bold");
    heavy["fontVariationAxes"] = json!([wght(900.)]);
    let expected = [(5, 4, true), (16, 7, true), (18, 7, false)];
    marks(&typeset(&heavy, &var, &bold)?, &expected)?;
    Ok(())
}

#[test]
fn axes_the_supplied_font_cannot_apply_refuse_proof() {
    let (var, plain) = (font(800, true), font(800, false));
    let width = json!({"tag":"wdth","name":"Width","min":75,"max":125,"default":100,"value":110});
    let mut layer = layer("H");
    layer["fontVariationAxes"] = json!([width]);
    refused(&layer, &var, &var, "Unknown font axis");
    refused(&layer, &plain, &plain, "Unknown font axis");
    // Valid against the stored range, but beyond the supplied face's 900.
    let mut beyond = wght(950.);
    beyond["max"] = json!(1000);
    layer["fontVariationAxes"] = json!([beyond]);
    refused(&layer, &var, &var, "outside font axis");
    // Math.round gives 0, which is no CSS font weight.
    let mut light = wght(0.4);
    light["min"] = json!(0);
    layer["fontVariationAxes"] = json!([light]);
    refused(&layer, &var, &var, "not a CSS font weight");
}

#[test]
fn full_feature_map_leaves_the_normal_project_field_limit_intact() -> Result<(), String> {
    let face = font(800, true);
    let mut sample = layer("H");
    let reference = typeset(&sample, &face, &face)?;
    let features: Map<String, Value> = (0..64).map(|i| (format!("c{i:03}"), json!(true))).collect();
    sample["openTypeFeatures"] = Value::Object(features.clone());
    assert_eq!(typeset(&sample, &face, &face)?, reference);
    sample["extension"] = Value::Object(features);
    refused(&sample, &face, &face, "Unsupported project field");
    Ok(())
}

#[test]
fn malformed_feature_and_axis_syntax_refuses_proof() {
    let var = font(800, true);
    let many_features: Map<String, Value> =
        (0..65).map(|i| (format!("c{i:03}"), json!(true))).collect();
    let many_axes: Vec<Value> = (0..65)
        .map(|i| {
            let mut axis = wght(400.);
            axis["tag"] = json!(format!("x{i:03}"));
            axis
        })
        .collect();
    let with = |key: &str, value: Value| {
        let mut axis = wght(700.);
        axis[key] = value;
        json!([axis])
    };
    let without = |key: &str| {
        let mut axis = wght(700.);
        axis.as_object_mut().unwrap().remove(key);
        json!([axis])
    };
    #[rustfmt::skip]
    let cases = [
        ("openTypeFeatures", json!({"smcp": 1}), "smcp must be true or false"),
        ("openTypeFeatures", json!({"smcp": null}), "smcp must be true or false"),
        ("openTypeFeatures", json!({"smcp": "on"}), "smcp must be true or false"),
        ("openTypeFeatures", json!({"smc": true}), "Unsupported OpenType feature tag"),
        ("openTypeFeatures", json!({"smcpx": true}), "Unsupported OpenType feature tag"),
        ("openTypeFeatures", json!({" smc": true}), "Unsupported OpenType feature tag"),
        ("openTypeFeatures", json!({"s mc": true}), "Unsupported OpenType feature tag"),
        ("openTypeFeatures", json!({"sm\tp": true}), "Unsupported OpenType feature tag"),
        ("openTypeFeatures", json!({"smç": true}), "Unsupported OpenType feature tag"),
        ("openTypeFeatures", json!(["smcp"]), "openTypeFeatures must be an object"),
        ("openTypeFeatures", json!("smcp"), "openTypeFeatures must be an object"),
        ("openTypeFeatures", json!(true), "openTypeFeatures must be an object"),
        ("openTypeFeatures", Value::Object(many_features), "more than 64"),
        ("fontVariationAxes", json!({"wght": 700}), "fontVariationAxes must be an array"),
        ("fontVariationAxes", json!([700]), "entries must be objects"),
        ("fontVariationAxes", with("step", json!(1)), "Unsupported fontVariationAxes field step"),
        ("fontVariationAxes", with("tag", json!(7)), "tag must be a string"),
        ("fontVariationAxes", without("tag"), "tag must be a string"),
        ("fontVariationAxes", with("tag", json!("wgt")), "Unsupported font axis tag"),
        ("fontVariationAxes", with("tag", json!("wg t")), "Unsupported font axis tag"),
        ("fontVariationAxes", with("name", json!(3)), "wght name must be a string"),
        ("fontVariationAxes", without("name"), "wght name must be a string"),
        ("fontVariationAxes", with("value", json!("700")), "wght value must be a number"),
        ("fontVariationAxes", with("value", json!(null)), "wght value must be a number"),
        ("fontVariationAxes", without("value"), "wght value must be a number"),
        ("fontVariationAxes", without("default"), "wght default must be a number"),
        ("fontVariationAxes", with("value", json!(1e39)), "wght value is not finite"),
        ("fontVariationAxes", with("max", json!(1e39)), "wght max is not finite"),
        ("fontVariationAxes", with("min", json!(-1e39)), "wght min is not finite"),
        ("fontVariationAxes", with("value", json!(950)), "value is outside its min and max"),
        ("fontVariationAxes", with("value", json!(50)), "value is outside its min and max"),
        ("fontVariationAxes", with("default", json!(950)), "default is outside its min and max"),
        ("fontVariationAxes", with("min", json!(500)), "default is outside its min and max"),
        ("fontVariationAxes", json!([wght(500.), wght(600.)]), "repeats wght"),
        ("fontVariationAxes", Value::Array(many_axes), "more than 64"),
    ];
    for (key, value, message) in cases {
        let mut layer = layer("H");
        layer[key] = value;
        refused(&layer, &var, &var, message);
    }
}

#[test]
fn non_finite_stored_axis_numbers_refuse_proof() {
    let var = font(800, true);
    let sentinel = 654.321f64;
    let mut needle = vec![0xcb];
    needle.extend(sentinel.to_be_bytes());
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut heavy = layer("H");
        heavy["fontVariationAxes"] = json!([wght(sentinel)]);
        let mut bytes = file(&page(&heavy));
        let at = bytes
            .windows(9)
            .position(|w| w == needle.as_slice())
            .expect("the axis value is stored as a MessagePack float 64");
        bytes[at + 1..at + 9].copy_from_slice(&bad.to_be_bytes());
        let error = render(&bytes, 0, &var, &var).unwrap_err();
        assert!(error.contains("Non-finite"), "{error}");
    }
}

#[test]
fn font_weight_sets_a_variable_faces_wght_instead_of_its_default() -> Result<(), String> {
    // The face's own default is 300, which neither fontWeight asks for.
    let light = build(800, Some((100, 300)), false);
    let mut stored = layer("H");
    stored["fontVariationAxes"] = json!([wght(700.)]);
    let at_700 = typeset(&stored, &light, &light)?;
    // 700 is two thirds of the way from 300 to the 900 peak: a 13.3px block over x 2..15.3.
    // The face's default 300 would end it at x 12.
    marks(&at_700, &[(14, 7, true), (16, 7, false)])?;
    // The canvas weights bold text 700, and the browser drives a variable face's wght
    // with it, with or without a stored list that lacks wght.
    let mut bold = layer("H");
    for weight in [json!("bold"), json!("700"), json!(700)] {
        bold["fontWeight"] = weight;
        assert_eq!(typeset(&bold, &light, &light)?, at_700);
    }
    bold["fontVariationAxes"] = json!([]);
    assert_eq!(typeset(&bold, &light, &light)?, at_700);
    // Normal text is weighted 400, which is not the face's default either.
    stored["fontVariationAxes"] = json!([wght(400.)]);
    let at_400 = typeset(&stored, &light, &light)?;
    assert_eq!(typeset(&layer("H"), &light, &light)?, at_400);
    stored["fontVariationAxes"] = json!([wght(300.)]);
    assert_ne!(typeset(&stored, &light, &light)?, at_400);
    Ok(())
}

#[test]
fn font_weight_outside_a_variable_faces_range_refuses_proof() -> Result<(), String> {
    // wght 500..900 holds bold's 700, but normal's 400 is refused, not raised to 500.
    let heavy = build(800, Some((500, 500)), false);
    refused(
        &layer("H"),
        &heavy,
        &heavy,
        "fontWeight 400 is outside the font's wght axis range",
    );
    let mut bold = layer("H");
    bold["fontWeight"] = json!("bold");
    typeset(&bold, &heavy, &heavy)?;
    // The bold face is the one judged for bold text.
    let regular = font(800, false);
    typeset(&bold, &regular, &heavy)?;
    refused(&layer("H"), &heavy, &regular, "fontWeight 400 is outside");
    Ok(())
}

#[test]
fn features_without_stored_axes_refuse_weights_the_browser_renderers_disagree_on(
) -> Result<(), String> {
    // `liga` is on but absent from the face, so the glyph stays the weight-varied "H".
    let light = build(800, Some((100, 300)), false);
    let mut featured = layer("H");
    featured["openTypeFeatures"] = json!({"liga": true});
    // The glyph-path renderer draws at the face's default 300; canvas asks for 400.
    refused(
        &featured,
        &light,
        &light,
        "default wght 300, not fontWeight 400",
    );
    // With a stored list, the glyph path adds fontWeight as wght just as canvas weights it.
    featured["fontVariationAxes"] = json!([]);
    let implied = typeset(&featured, &light, &light)?;
    featured["fontVariationAxes"] = json!([wght(400.)]);
    assert_eq!(typeset(&featured, &light, &light)?, implied);
    featured["fontVariationAxes"] = json!([wght(300.)]);
    assert_ne!(typeset(&featured, &light, &light)?, implied);
    // Where the face's default is the requested weight, both renderers agree.
    let var = font(800, true);
    featured
        .as_object_mut()
        .unwrap()
        .remove("fontVariationAxes");
    let plain = typeset(&featured, &var, &var)?;
    assert_eq!(typeset(&layer("H"), &var, &var)?, plain);
    featured["fontWeight"] = json!("bold");
    refused(
        &featured,
        &var,
        &var,
        "default wght 400, not fontWeight 700",
    );
    // Static faces have no wght for the renderers to disagree on.
    let (regular, bold) = (font(800, false), font(600, false));
    typeset(&featured, &regular, &bold)?;
    // Disabled features keep the browser on canvas, which weights the text 700.
    featured["openTypeFeatures"] = json!({"liga": false});
    let mut stored = layer("H");
    stored["fontVariationAxes"] = json!([wght(700.)]);
    assert_eq!(
        typeset(&featured, &var, &var)?,
        typeset(&stored, &var, &var)?
    );
    Ok(())
}

#[test]
fn stored_weights_that_round_outside_the_face_refuse_proof_instead_of_clamping(
) -> Result<(), String> {
    let var = font(800, true);
    let stored = |value: f64, min: i32, max: i32| {
        let mut axis = wght(value);
        axis["min"] = json!(min);
        axis["max"] = json!(max);
        let mut layer = layer("H");
        layer["fontVariationAxes"] = json!([axis]);
        layer
    };
    // Math.round gives 901 and 99, one past each end of the face's 100..900.
    for value in [900.5, 99.4] {
        refused(
            &stored(value, 0, 1000),
            &var,
            &var,
            "outside font axis wght range",
        );
    }
    // Values that round back inside draw at the rounded weight.
    let top = typeset(&stored(900., 100, 900), &var, &var)?;
    assert_eq!(typeset(&stored(900.4, 0, 1000), &var, &var)?, top);
    let bottom = typeset(&stored(100., 100, 900), &var, &var)?;
    assert_eq!(typeset(&stored(99.5, 0, 1000), &var, &var)?, bottom);
    Ok(())
}

#[test]
fn characters_the_font_lacks_refuse_proof_instead_of_drawing_notdef() -> Result<(), String> {
    // .notdef has a box outline here, so drawing glyph 0 would leave visible ink.
    let face = build(800, None, true);
    marks(
        &typeset(&layer("H H"), &face, &face)?,
        &[(5, 4, true), (15, 4, false), (25, 4, true)],
    )?;
    let mut area = layer("H 日");
    area["textMode"] = json!("area");
    area["textWidth"] = json!(35);
    let mut spaced = layer("HA");
    spaced["letterSpacing"] = json!(2);
    let mut featured = layer("AH");
    featured["openTypeFeatures"] = json!({"smcp": true});
    for text in [
        layer("日"),
        layer("H日"),
        layer("H\nA"),
        area,
        spaced,
        featured,
    ] {
        refused(&text, &face, &face, "No supplied font covers the grapheme");
    }
    Ok(())
}

#[test]
fn vertical_cells_rotate_latin_and_clip_aligned_columns() -> Result<(), String> {
    let face = font(400, false);
    let mut text = layer("HH\nH");
    text["textOrientation"] = json!("vertical");
    text["letterSpacing"] = json!(2);
    let png = typeset(&text, &face, &face)?;
    marks(
        &png,
        &[
            (5, 4, false),
            (8, 4, true),
            (8, 12, true),
            (8, 13, false),
            (8, 15, true),
            (8, 24, true),
            (8, 25, false),
            (23, 4, true),
            (23, 17, false),
        ],
    )?;
    text["textMode"] = json!("area");
    text["textWidth"] = json!(15);
    text["textHeight"] = json!(30);
    text["textAlign"] = json!("right");
    let clipped = typeset(&text, &face, &face)?;
    marks(
        &clipped,
        &[
            (8, 10, false),
            (8, 11, true),
            (8, 21, false),
            (8, 23, true),
            (8, 32, true),
            (8, 33, false),
            (23, 24, false),
        ],
    )?;
    for align in ["center", "right"] {
        text["textAlign"] = json!(align);
        text.as_object_mut().unwrap().remove("textHeight");
        let auto = typeset(&text, &face, &face)?;
        marks(
            &auto,
            &[(8, 4, true), (8, 13, false), (8, 16, true), (23, 4, false)],
        )?;
        text["textHeight"] = Value::Null;
        assert_eq!(typeset(&text, &face, &face)?, auto);
        text["textHeight"] = json!(0);
        marks(
            &typeset(&text, &face, &face)?,
            &[(8, 4, false), (8, 16, false)],
        )?;
    }
    text["textOrientation"] = json!("sideways");
    refused(&text, &face, &face, "textOrientation");
    Ok(())
}

#[test]
fn the_same_glyph_can_be_rotated_and_upright_in_one_column() -> Result<(), String> {
    // Sharing one glyph ID forces the cache to distinguish its two orientations.
    let face = font(400, false);
    let mut text = layer("H中★");
    text["textOrientation"] = json!("vertical");
    let png = typeset(&text, &face, &face)?;
    marks(
        &png,
        &[
            (12, 7, false),
            (8, 12, true),
            (7, 15, false),
            (12, 18, true),
            (13, 20, true),
            (12, 28, false),
            (8, 30, true),
        ],
    )
}

#[test]
fn vertical_shaping_rotates_transformed_characters_without_a_vertical_form() -> Result<(), String> {
    // "中" is upright. "ー" (U+30FC) is Tr in UAX #50: it stands upright only through a
    // vertical form and otherwise falls back to the rotated horizontal glyph.
    let shaped = |bytes: &[u8], features: &[([u8; 4], u32)]| -> Result<Vec<_>, String> {
        let style = Style {
            size_px: 10.,
            line_height_px: 10.,
            vertical: true,
            language: None,
            features,
        };
        let fonts = [Font::new(bytes, 0, &[])?];
        let lines = shape("中ー", &fonts, &style)?;
        Ok(lines[0]
            .runs
            .iter()
            .map(|r| {
                let ids: Vec<u32> = r.glyphs.iter().map(|g| g.id).collect();
                (r.source.clone(), r.flow, ids)
            })
            .collect())
    };
    let rotated = [
        (0..3, Flow::Upright, vec![2]),
        (3..6, Flow::Clockwise, vec![2]),
    ];
    // Without `vert`, an upright "ー" would read as a horizontal stroke across the column.
    assert_eq!(shaped(&font(800, false), &[])?, rotated);
    // `vert` gives both characters glyph 3, so both stay upright in one run.
    let vertical = assemble(800, None, false, b"vert");
    assert_eq!(shaped(&vertical, &[])?, [(0..6, Flow::Upright, vec![3, 3])]);
    assert_eq!(
        shaped(&vertical, &[(*b"vert", 1)])?,
        [(0..6, Flow::Upright, vec![3, 3])]
    );
    // Turning `vert` off removes the vertical form, so "ー" rotates again.
    assert_eq!(shaped(&vertical, &[(*b"vert", 0)])?, rotated);
    Ok(())
}
