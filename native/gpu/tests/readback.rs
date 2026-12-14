use crossdraw_engine::{Blend, Drawing};
use crossdraw_gpu::{Renderer, Source};

fn check(r: &mut Renderer, d: &Drawing) -> Vec<u8> {
    let frame = r.render(d);
    assert!(
        matches!(frame.source, Source::Wgpu { .. }),
        "{:?}",
        frame.source
    );
    if std::env::var_os("CROSSDRAW_REQUIRE_HARDWARE").is_some() {
        assert!(
            matches!(
                frame.source,
                Source::Wgpu {
                    software: false,
                    ..
                }
            ),
            "Expected hardware, got {:?}",
            frame.source
        );
    }
    let bytes = frame.rgba.into_owned();
    assert_eq!(bytes.len(), d.pixels().len());
    let mut different = 0;
    let mut max = 0;
    let mut total = 0u64;
    for (&x, &y) in bytes.iter().zip(d.pixels()) {
        let delta = x.abs_diff(y);
        max = max.max(delta);
        total += u64::from(delta);
        if delta != 0 {
            different += 1;
        }
    }
    println!(
        "{:?} {}x{}, {} layers, {different} differing channels, max delta {max}, mean {:.7}",
        frame.source,
        d.width(),
        d.height(),
        d.layer_count(),
        total as f64 / bytes.len() as f64
    );
    assert_eq!(max, 0);
    assert!(bytes.chunks_exact(4).all(|p| p[3] == 255));
    bytes
}

fn sample(pixels: &[u8], width: usize, x: usize, y: usize) -> &[u8] {
    let start = 4 * (width * y + x);
    &pixels[start..start + 4]
}

#[test]
fn pressure_layers_order_and_visibility_follow_the_browser_fixtures() {
    let mut renderer = Renderer::new();
    let d = Drawing::decode(include_bytes!("../../fixtures/pressure.crow")).unwrap();
    let p = check(&mut renderer, &d);
    let ink = |x, y| sample(&p, 1024, x, y)[0] < 128;
    let width = |x| (185..215).filter(|&y| ink(x, y)).count();
    assert!(ink(256, 400) && !ink(256, 410));
    assert!(width(144) > 0 && width(144) < width(384) && width(384) < width(860));

    let mut d = Drawing::decode(include_bytes!("../../fixtures/layers.crow")).unwrap();
    let p = check(&mut renderer, &d);
    assert_eq!(sample(&p, 1024, 510, 384), [46, 94, 216, 255]);
    assert_eq!(sample(&p, 1024, 215, 620), [255; 4]);
    d.toggle_layer(2).unwrap();
    let shown = check(&mut renderer, &d);
    assert_eq!(sample(&shown, 1024, 215, 620), [33, 136, 87, 255]);
    d.move_layer(0, 2).unwrap();
    let moved = check(&mut renderer, &d);
    assert_eq!(sample(&moved, 1024, 510, 384), [220, 56, 85, 255]);
    assert!(d.undo() && d.undo());
    assert!(check(&mut renderer, &d) == p);
    assert!(d.redo() && d.redo());
    assert!(check(&mut renderer, &d) == moved);
}

#[test]
fn readback_after_resize_including_single_pixel_tails_and_multiple_batches() {
    let mut r = Renderer::new();
    for (w, h) in [(257, 259), (1, 1), (511, 17), (17, 511), (257, 259)] {
        let mut d = Drawing::new(w, h).unwrap();
        check(&mut r, &d);
        for i in 0..10 {
            let mut pixels = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    pixels.extend([
                        (i * 10 + x) as u8,
                        y as u8,
                        (x + y) as u8,
                        if i == 0 { 255 } else { 128 },
                    ]);
                }
            }
            d.add_raster(format!("Layer {i}"), pixels).unwrap();
        }
        check(&mut r, &d);
        d.delete_layer(9).unwrap();
        check(&mut r, &d);
    }
}

#[test]
fn blend_modes_apply_opacity_once() {
    let mut r = Renderer::new();
    let mut d = Drawing::new(257, 9).unwrap();
    let bg = [91, 143, 37, 255].repeat(257 * 9);
    d.add_raster("Base".into(), bg.clone()).unwrap();
    let pixels = (0..257 * 9).flat_map(|i| [195, 86, 226, i as u8]).collect();
    d.add_raster("Ramp".into(), pixels).unwrap();
    for mode in [
        Blend::Normal,
        Blend::Multiply,
        Blend::Screen,
        Blend::Darken,
        Blend::Lighten,
    ] {
        for opacity in [0., 0.375, 1.] {
            d.set_layer_style(1, opacity, mode).unwrap();
            let output = check(&mut r, &d);
            assert_eq!(&output[..4], &bg[..4]);
            assert_eq!(output == bg, opacity == 0.);
            if mode == Blend::Normal && opacity == 0.375 {
                assert_eq!(sample(&output, 257, 255, 0), [130, 122, 108, 255]);
            }
        }
    }
}

#[test]
fn concurrent_renderers_keep_independent_devices_across_restarts() {
    let start = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        for i in 0..4 {
            let start = &start;
            scope.spawn(move || {
                start.wait();
                let mut d = Drawing::new(257, 59).unwrap();
                d.begin(17., 11. + i as f32 * 10., 1.);
                d.push(253., 42., 0.75);
                assert!(d.end());
                let mut r = Renderer::new();
                let before = check(&mut r, &d);
                r.resume();
                assert!(before == check(&mut r, &d));
                for _ in 0..2 {
                    r.suspend();
                    assert_eq!(r.render(&d).source, Source::Suspended);
                    r.resume();
                    assert!(before == check(&mut r, &d));
                }
            });
        }
    });
}

#[test]
fn preview_cancel_commit_suspend_resume() {
    let mut r = Renderer::new();
    let mut d = Drawing::new(777, 257).unwrap();
    d.begin(33., 21., 0.15);
    d.push(512., 250., 1.);
    let frame = r.render(&d);
    assert_eq!(frame.source, Source::CpuPreview);
    assert!(std::ptr::eq(d.pixels(), frame.rgba.as_ref()));
    assert!(frame.rgba.iter().any(|&v| v < 255));
    assert!(d.end());
    let before = check(&mut r, &d);
    d.begin_erase(33., 21.);
    let hit = r.render(&d);
    assert_eq!(hit.source, Source::CpuPreview);
    assert!(hit.rgba.iter().all(|&v| v == 255));
    d.cancel();
    assert!(before == check(&mut r, &d));
    r.suspend();
    let frame = r.render(&d);
    assert_eq!(frame.source, Source::Suspended);
    assert!(std::ptr::eq(d.pixels(), frame.rgba.as_ref()));
    r.resume();
    assert!(before == check(&mut r, &d));
}

#[test]
fn multiply_over_white_rounds_half_values_up() {
    let mut r = Renderer::new();
    let mut d = Drawing::new(256, 1).unwrap();
    d.add_raster(
        "Ramp".into(),
        (0..=255u8).flat_map(|v| [v, v, v, 255]).collect(),
    )
    .unwrap();
    d.set_layer_style(0, 0.75, Blend::Multiply).unwrap();
    check(&mut r, &d);
}

#[test]
fn sub_half_opacity_does_not_round_up() {
    let mut r = Renderer::new();
    let mut d = Drawing::new(1, 1).unwrap();
    d.add_raster("Base".into(), vec![0, 0, 0, 255]).unwrap();
    d.add_raster("Source".into(), vec![1, 1, 1, 255]).unwrap();
    for (opacity, expected) in [(0.49999997, 0), (0.5, 1)] {
        d.set_layer_style(1, opacity, Blend::Normal).unwrap();
        assert_eq!(check(&mut r, &d), [expected, expected, expected, 255]);
    }
}

#[test]
fn every_raster_alpha_over_ink() {
    let mut renderer = Renderer::new();
    let mut d = Drawing::new(256, 256).unwrap();
    d.set_brush(0x3868d0, 64.).unwrap();
    d.begin(1., 128., 1.);
    d.push(255., 128., 1.);
    assert!(d.end());
    let mut ramp = Vec::new();
    for y in 0..=255u8 {
        for x in 0..=255u8 {
            ramp.extend([y, 255 - y, x, x]);
        }
    }
    let i = d.add_raster("Alpha ramp".into(), ramp).unwrap();
    for blend in [
        Blend::Normal,
        Blend::Multiply,
        Blend::Screen,
        Blend::Darken,
        Blend::Lighten,
    ] {
        for opacity in [
            0.7, 0.5, 1., 0.3, 0.125, 0.75, 0.625, 0.875, 0.99, 0.23, 0.65, 0.17,
        ] {
            d.set_layer_style(i, opacity, blend).unwrap();
            println!("{blend:?} {opacity}");
            check(&mut renderer, &d);
        }
    }
}
