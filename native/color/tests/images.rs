use crossdraw_color::{Image, Model, Profile};

#[test]
fn working_spaces_survive_embedded_png_and_tiff_roundtrips() -> Result<(), String> {
    for profile in [
        Profile::srgb()?,
        Profile::display_p3()?,
        Profile::adobe_rgb()?,
    ] {
        let mut icc = profile.icc().to_vec();
        let date: Vec<_> = icc[24..36]
            .chunks_exact(2)
            .map(|x| u16::from_be_bytes([x[0], x[1]]))
            .collect();
        assert_eq!(date, [2026, 12, 13, 0, 0, 0]);
        icc[24..26].copy_from_slice(&2020_u16.to_be_bytes());
        // A private creator signature would vanish if decoded profiles were reserialized.
        icc[80..84].copy_from_slice(b"CROW");
        let image = Image::new(
            2,
            2,
            vec![
                0, 13, 255, 0, 64, 128, 192, 7, 254, 17, 113, 127, 22, 24, 26, 255,
            ],
            Profile::from_icc(&icc)?,
        )?;
        for encoded in [image.png()?, image.tiff()?] {
            let decoded = Image::decode(&encoded)?;
            assert_eq!(decoded.dimensions(), image.dimensions());
            assert_eq!(decoded.profile().icc(), icc);
            assert_eq!(decoded.pixels(), image.pixels());
            assert_eq!(decoded.sample(0, 1), Some(&image.pixels()[8..12]));
            assert!(decoded.sample(2, 1).is_none());
            assert!(decoded.sample(1, u32::MAX).is_none());
        }
    }
    Ok(())
}

#[test]
fn conversion_is_nondestructive_and_alpha_independent_across_blocks() -> Result<(), String> {
    let count = 4099;
    let pixels = (0..count)
        .flat_map(|i| [47, 127, 240, i as u8])
        .collect::<Vec<_>>();
    let image = Image::new(count, 1, pixels.clone(), Profile::srgb()?)?;
    for profile in [Profile::display_p3()?, Profile::adobe_rgb()?] {
        let preview = image.convert(&profile)?;
        assert_eq!(profile.model(), Model::Rgb);
        assert_eq!(image.pixels(), pixels);
        assert_ne!(preview.pixels(), image.pixels());
        assert_eq!(preview.convert(&profile)?.pixels(), preview.pixels());
        for (i, pixel) in preview.pixels().chunks_exact(4).enumerate() {
            assert_eq!(&pixel[..3], &preview.pixels()[..3]);
            assert_eq!(pixel[3], i as u8);
        }
        assert!(image.soft_proof(&profile, &profile).is_err());
    }
    Ok(())
}

#[test]
fn invalid_profiles_and_wrong_sized_inputs_are_rejected() -> Result<(), String> {
    let profile = Profile::srgb()?;
    let mut bytes = profile.icc().to_vec();
    for n in 0..bytes.len() {
        assert!(Profile::from_icc(&bytes[..n]).is_err());
    }
    bytes[136..140].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(Profile::from_icc(&bytes).is_err());
    assert!(Image::new(u32::MAX, u32::MAX, vec![], profile.clone()).is_err());
    assert!(Image::new(1, 1, vec![0; 5], profile.clone()).is_err());
    assert!(Image::new(0, 0, vec![], profile).is_err());
    Ok(())
}

#[test]
fn untagged_and_truncated_images_are_rejected() -> Result<(), String> {
    let mut buffer = Vec::new();
    let mut writer = png::Encoder::new(&mut buffer, 1, 1)
        .write_header()
        .map_err(|e| e.to_string())?;
    writer.write_image_data(&[0]).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    assert!(Image::decode(&buffer).is_err());
    let image = Image::new(1, 1, vec![222, 67, 3, 12], Profile::srgb()?)?;
    for encoded in [image.png()?, image.tiff()?] {
        assert!(Image::decode(&encoded[..encoded.len() / 2]).is_err());
    }
    Ok(())
}

#[test]
fn generated_profiles_declare_the_icc_d50_connection_space() -> Result<(), String> {
    for profile in [
        Profile::srgb()?,
        Profile::display_p3()?,
        Profile::adobe_rgb()?,
    ] {
        let header = &profile.icc()[68..80];
        for (bytes, coordinate) in header.chunks_exact(4).zip([0.9642_f64, 1., 0.8249]) {
            assert_eq!(
                i32::from_be_bytes(bytes.try_into().unwrap()),
                (coordinate * 65536.).round() as i32
            );
        }
    }
    Ok(())
}
