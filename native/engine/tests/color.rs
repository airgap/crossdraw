use crossdraw_engine::color::Container::{self, Png, Tiff};
use crossdraw_engine::color::{Image, Model, Profile};
use crossdraw_engine::{Drawing, PaintOptions};
use std::borrow::Cow;

type R = Result<(), String>;

// A minimal v2 CMYK profile with Lab lut8 tables. Ink only darkens, so proofs keep lightness and
// lose chroma. `scnr` makes it input-only, which cannot be a separation target.
fn cmyk(class: &[u8; 4]) -> Profile {
    let identity = |n: u8| (0..n).flat_map(|_| 0..=255u8).collect::<Vec<_>>();
    let lut = |inputs: u8, outputs: u8, clut: Vec<u8>| {
        let mut tag = b"mft1\0\0\0\0".to_vec();
        tag.extend([inputs, outputs, 2, 0]);
        for i in 0..9 {
            tag.extend((if i % 4 == 0 { 0x1_0000u32 } else { 0 }).to_be_bytes());
        }
        tag.extend(identity(inputs));
        tag.extend(clut);
        tag.extend(identity(outputs));
        tag
    };
    // Grid corners list the first input slowest.
    let a2b = lut(
        4,
        3,
        (0..16u32)
            .flat_map(|i| {
                let ink = (i >> 3 & 1) + (i >> 2 & 1) + (i >> 1 & 1);
                [if i & 1 == 1 { 0 } else { 255 - 85 * ink as u8 }, 128, 128]
            })
            .collect(),
    );
    let b2a = lut(
        3,
        4,
        (0..8u32)
            .flat_map(|i| {
                let ink = if i >> 2 == 1 { 0 } else { 255 };
                [ink, ink, ink, 0]
            })
            .collect(),
    );
    let d50 = [0xF6D6u32, 0x1_0000, 0xD32D].map(u32::to_be_bytes).concat();
    let white = [&b"XYZ \0\0\0\0"[..], &d50[..]].concat();
    let tags: [(&[u8; 4], &[u8]); 5] = [
        (b"wtpt", &white[..]),
        (b"A2B0", &a2b[..]),
        (b"A2B1", &a2b[..]),
        (b"B2A0", &b2a[..]),
        (b"B2A1", &b2a[..]),
    ];
    let mut icc = vec![0; 128];
    icc[8..10].copy_from_slice(&[2, 0x10]);
    icc[12..16].copy_from_slice(class);
    icc[16..24].copy_from_slice(b"CMYKLab ");
    for (i, v) in [2026u16, 12, 13].into_iter().enumerate() {
        icc[24 + 2 * i..26 + 2 * i].copy_from_slice(&v.to_be_bytes());
    }
    icc[36..40].copy_from_slice(b"acsp");
    icc[68..80].copy_from_slice(&d50);
    icc.extend((tags.len() as u32).to_be_bytes());
    let mut offset = icc.len() + 12 * tags.len();
    for (signature, data) in tags {
        icc.extend(signature);
        icc.extend((offset as u32).to_be_bytes());
        icc.extend((data.len() as u32).to_be_bytes());
        offset += data.len();
    }
    for (_, data) in tags {
        icc.extend(data);
    }
    let size = icc.len() as u32;
    icc[..4].copy_from_slice(&size.to_be_bytes());
    Profile::from_icc(&icc).unwrap()
}

fn snapshot(d: &Drawing) -> (Vec<u8>, Vec<Vec<u8>>, u64, usize, bool) {
    let layers = (0..d.layer_count()).map(|i| d.layer_pixels(i)).collect();
    (
        d.pixels().to_vec(),
        layers,
        d.revision(),
        d.undo_len(),
        d.can_redo(),
    )
}

fn insert(png: &[u8], at: usize, kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend(kind);
    chunk.extend(data);
    chunk.extend(crc32fast::hash(&chunk[4..]).to_be_bytes());
    let mut bytes = png.to_vec();
    bytes.splice(at..at, chunk);
    bytes
}

// Renames the first-IFD entry for `from`, keeping its value.
fn retag(mut tiff: Vec<u8>, from: u16, to: u16) -> Vec<u8> {
    let le = tiff.starts_with(b"II");
    let short = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
    let word: [u8; 4] = tiff[4..8].try_into().unwrap();
    let ifd = (if le {
        u32::from_le_bytes(word)
    } else {
        u32::from_be_bytes(word)
    }) as usize;
    let pair = [tiff[ifd], tiff[ifd + 1]];
    let count = if le {
        u16::from_le_bytes(pair)
    } else {
        u16::from_be_bytes(pair)
    };
    let at = (0..usize::from(count))
        .map(|i| ifd + 2 + 12 * i)
        .find(|&at| tiff[at..at + 2] == short(from))
        .expect("tag present");
    tiff[at..at + 2].copy_from_slice(&short(to));
    tiff
}

#[test]
fn tagged_png_becomes_an_srgb_paint_layer_through_edits_history_and_reopen() -> R {
    // Opaque, translucent, fully transparent and nearly transparent texels.
    let source = vec![255, 0, 0, 255, 0, 200, 40, 128, 200, 40, 90, 0, 9, 9, 9, 7];
    let tagged = Image::new(2, 2, source.clone(), Profile::display_p3()?)?;
    let expected = tagged.convert(&Profile::srgb()?)?;
    let alpha: Vec<u8> = expected
        .pixels()
        .iter()
        .skip(3)
        .step_by(4)
        .copied()
        .collect();
    assert_eq!(alpha, [255, 128, 0, 7]);
    assert_ne!(expected.pixels()[4..7], source[4..7]);
    // Straight alpha keeps the color of a transparent texel.
    assert_ne!(expected.pixels()[8..11], [0, 0, 0]);
    let mut placed = vec![0; 36];
    for row in 0..2 {
        placed[row * 12..row * 12 + 8].copy_from_slice(&expected.pixels()[row * 8..row * 8 + 8]);
    }

    let mut d = Drawing::new(3, 3)?;
    let paper = d.pixels().to_vec();
    assert_eq!(d.import_profiled(&tagged.png()?)?, 0);
    assert!(d.layer_name(0).unwrap().starts_with("Import"));
    assert_eq!(d.layer_pixels(0), placed);
    assert_eq!(d.pixels()[..4], expected.pixels()[..4]);

    d.set_brush(0x00ff00, 4.)?;
    d.fill_raster(0, 2, 2, PaintOptions::default())?;
    let edited = d.layer_pixels(0);
    assert_ne!(edited, placed);
    let saved = d.encode()?;
    assert!(d.undo());
    assert_eq!(d.layer_pixels(0), placed);
    assert!(d.undo());
    assert_eq!((d.layer_count(), d.pixels()), (0, &paper[..]));
    assert!(d.redo());
    assert_eq!(d.layer_pixels(0), placed);
    assert!(d.redo());
    assert_eq!(d.layer_pixels(0), edited);
    let reopened = Drawing::decode(&saved)?;
    assert!(d.matches_project(&reopened));
    assert_eq!(reopened.layer_pixels(0), edited);
    Ok(())
}

#[test]
fn rgb_and_cmyk_tiffs_import_through_their_profiles() -> R {
    let srgb = Profile::srgb()?;
    let ink = Image::new(
        2,
        1,
        vec![0, 0, 0, 0, 255, 255, 255, 255, 0, 99],
        cmyk(b"prtr"),
    )?;
    let mut placed = ink.convert(&srgb)?.pixels().to_vec();
    placed.resize(16, 0);
    // Bare paper is lighter than solid ink, and coverage passes through unchanged.
    assert!(placed[0] > placed[4]);
    assert_eq!([placed[3], placed[7]], [255, 99]);

    let mut d = Drawing::new(2, 2)?;
    assert_eq!(d.import_profiled(&ink.tiff()?)?, 0);
    assert_eq!(d.layer_pixels(0), placed);
    let adobe = Image::new(1, 1, vec![10, 200, 30, 77], Profile::adobe_rgb()?)?;
    assert_eq!(d.import_profiled(&adobe.tiff()?)?, 1);
    assert_eq!(d.layer_pixels(1)[..4], adobe.convert(&srgb)?.pixels()[..]);
    let scanned = Image::new(1, 1, vec![0, 0, 0, 0, 255], cmyk(b"scnr"))?;
    assert_eq!(d.import_profiled(&scanned.tiff()?)?, 2);

    let saved = d.encode()?;
    assert!(d.undo() && d.undo() && d.undo());
    assert_eq!(d.layer_count(), 0);
    assert!(d.redo() && d.redo() && d.redo());
    assert_eq!(d.layer_pixels(0), placed);
    assert!(d.matches_project(&Drawing::decode(&saved)?));
    Ok(())
}

#[test]
fn profiled_exports_embed_the_icc_and_reopen_to_the_converted_composite() -> R {
    let srgb = Profile::srgb()?;
    let printer = cmyk(b"prtr");
    let mut d = Drawing::new(3, 2)?;
    d.add_raster("Color".into(), [30, 200, 90, 180].repeat(6))?;
    d.begin(0.5, 0.5, 1.);
    d.push(2.5, 1.5, 1.);
    assert!(d.end());
    let before = snapshot(&d);
    let paper = Image::new(3, 2, d.pixels().to_vec(), srgb.clone())?;
    for (profile, container) in [
        (srgb.clone(), Png),
        (Profile::display_p3()?, Png),
        (Profile::display_p3()?, Tiff),
        (Profile::adobe_rgb()?, Tiff),
        (printer.clone(), Tiff),
    ] {
        let bytes = d.export_profiled(&profile, container)?;
        assert_eq!(bytes.starts_with(b"\x89PNG"), container == Container::Png);
        let reopened = Image::decode(&bytes)?;
        assert_eq!(reopened.dimensions(), (3, 2));
        assert_eq!(reopened.profile().icc(), profile.icc());
        assert_eq!(reopened.pixels(), paper.convert(&profile)?.pixels());
        if container == Tiff {
            assert!(bytes
                .windows(profile.icc().len())
                .any(|w| w == profile.icc()));
        }
    }
    assert_eq!(reopened_srgb(&d)?, d.pixels());
    assert_eq!(printer.model(), Model::Cmyk);
    assert!(d.export_profiled(&printer, Png).is_err());
    assert!(d.export_profiled(&cmyk(b"scnr"), Tiff).is_err());

    // Existing exports stay untagged, and paste_png still refuses profiled PNGs.
    assert!(Image::decode(&d.png()?).is_err());
    assert!(d.paste_png(&d.export_profiled(&srgb, Png)?).is_err());
    d.begin(1., 1., 1.);
    assert!(d.export_profiled(&srgb, Png).is_err());
    d.cancel();
    assert_eq!(snapshot(&d), before);
    Ok(())
}

fn reopened_srgb(d: &Drawing) -> Result<Vec<u8>, String> {
    Ok(Image::decode(&d.export_profiled(&Profile::srgb()?, Png)?)?
        .pixels()
        .to_vec())
}

#[test]
fn soft_proof_is_opaque_srgb_matches_the_print_and_sampler_without_mutation() -> R {
    let srgb = Profile::srgb()?;
    let printer = cmyk(b"prtr");
    let mut d = Drawing::new(4, 3)?;
    let mut raster = vec![0; 48];
    raster[..8].copy_from_slice(&[255, 0, 0, 255, 20, 140, 220, 96]);
    d.add_raster("Color".into(), raster)?;
    d.set_brush(0x1b273d, 2.)?;
    d.begin(3., 2., 1.);
    assert!(d.end());
    let before = snapshot(&d);

    let proof = d.soft_proof(&printer)?;
    let preview = d.proof_preview(&printer)?;
    assert_eq!(preview.display().dimensions(), (4, 3));
    assert_eq!(preview.display().profile().icc(), srgb.icc());
    assert_eq!(preview.display().pixels(), proof);
    assert!(preview.sample(4, 0).is_err());
    assert!(preview.sample(0, 3).is_err());
    assert!(preview.sample(u32::MAX, u32::MAX).is_err());
    let reopened = Drawing::decode(&d.encode()?)?;
    let saved_preview = reopened.proof_preview(&printer)?;
    let png = Image::decode(&saved_preview.display().png()?)?;
    assert_eq!(png.pixels(), proof);
    assert_eq!(png.profile().icc(), srgb.icc());
    assert_eq!(proof.len(), d.pixels().len());
    assert!(proof.iter().skip(3).step_by(4).all(|&a| a == 255));
    assert_ne!(proof, d.pixels());
    // The proof is the printed separation viewed in sRGB.
    let print = Image::decode(&d.export_profiled(&printer, Tiff)?)?;
    assert_eq!(print.convert(&srgb)?.pixels(), proof);
    for y in 0..3 {
        for x in 0..4 {
            let at = (y * 4 + x) * 4;
            let [source, proofed] = d.proof_sample(&printer, x as u32, y as u32)?;
            assert_eq!(preview.sample(x as u32, y as u32)?, [source, proofed]);
            assert_eq!(saved_preview.sample(x as u32, y as u32)?, [source, proofed]);
            assert_eq!(source, d.pixels()[at..at + 4]);
            assert_eq!(proofed, proof[at..at + 4]);
        }
    }
    assert!(d.proof_sample(&printer, 4, 0).is_err());
    assert!(d.proof_sample(&printer, 0, 3).is_err());
    for incompatible in [srgb, cmyk(b"scnr")] {
        assert!(d.proof_preview(&incompatible).is_err());
        assert!(d.soft_proof(&incompatible).is_err());
        assert!(d.proof_sample(&incompatible, 0, 0).is_err());
    }
    d.begin(1., 1., 1.);
    assert!(d.proof_preview(&printer).is_err());
    assert!(d.soft_proof(&printer).is_err());
    assert!(d.proof_sample(&printer, 0, 0).is_err());
    d.cancel();
    assert_eq!(snapshot(&d), before);
    Ok(())
}

#[test]
fn invalid_metadata_incompatible_profiles_and_bounds_leave_the_drawing_untouched() -> R {
    let p3 = Profile::display_p3()?;
    let printer = cmyk(b"prtr");
    let png = Image::new(1, 1, vec![10, 20, 30, 255], p3.clone())?.png()?;
    let tiff = Image::new(1, 1, vec![0, 0, 0, 0, 255], printer.clone())?.tiff()?;
    let (early, late) = (33, png.len() - 12);
    let rotated = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let mut cmyk_png = Vec::new();
    let mut info = png::Info::with_size(1, 1);
    info.color_type = png::ColorType::Rgb;
    info.bit_depth = png::BitDepth::Eight;
    info.icc_profile = Some(Cow::Borrowed(printer.icc()));
    let mut writer = png::Encoder::with_info(&mut cmyk_png, info)
        .and_then(|e| e.write_header())
        .map_err(|e| e.to_string())?;
    writer
        .write_image_data(&[1, 2, 3])
        .map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;

    let cases: Vec<(Vec<u8>, &str)> = vec![
        (
            insert(&png, early, b"gAMA", &45455u32.to_be_bytes()),
            "color metadata",
        ),
        (insert(&png, early, b"cHRM", &[0; 32]), "color metadata"),
        (insert(&png, early, b"sRGB", &[0]), "color metadata"),
        (insert(&png, early, b"iCCP", b"twin\0\0x"), "color metadata"),
        (insert(&png, late, b"iCCP", b"late\0\0x"), "color metadata"),
        (insert(&png, early, b"cICP", &[1, 13, 0, 1]), "cICP"),
        (insert(&png, late, b"eXIf", rotated), "orientation"),
        (Drawing::new(1, 1)?.png()?, "color metadata"),
        (cmyk_png, "RGB profile"),
        (retag(tiff.clone(), 34675, 318), "TIFF metadata"),
        (retag(tiff.clone(), 257, 256), "TIFF metadata"),
        (Image::new(5, 1, vec![0; 20], p3)?.png()?, "does not fit"),
        (png[..png.len() / 2].to_vec(), ""),
        (tiff[..tiff.len() / 2].to_vec(), ""),
        (
            b"II+\0\x08\0\0\0\x10\0\0\0\0\0\0\0".to_vec(),
            "classic TIFF",
        ),
        (vec![0; 16 * 1024 * 1024 + 1], "16 MiB"),
    ];
    let mut d = Drawing::new(4, 4)?;
    // The unmodified fixtures import, so each rejection comes from the change.
    assert_eq!(d.import_profiled(&png)?, 0);
    assert_eq!(d.import_profiled(&tiff)?, 1);
    let before = snapshot(&d);
    for (bytes, reason) in &cases {
        let error = d.import_profiled(bytes).unwrap_err();
        assert!(error.contains(*reason), "{reason}: {error}");
        assert_eq!(snapshot(&d), before, "{reason}");
    }
    d.begin(1., 1., 1.);
    assert!(d.import_profiled(&png).is_err());
    d.cancel();
    assert_eq!(snapshot(&d), before);
    Ok(())
}
