use crossdraw_engine::Drawing;
use std::io::Cursor;

#[test]
fn colored_crossing_preserves_both_strokes_through_erase_and_undo() {
    let mut d = Drawing::new(128, 96).unwrap();
    let offset = 4 * (48 * 128 + 60);
    d.set_brush(0x0044cc, 32.).unwrap();
    d.begin(10., 48., 0.25);
    d.push(115., 48., 1.);
    assert!(d.end());
    let blue = d.pixels().to_vec();
    assert_eq!(&blue[offset..][..3], &[0, 68, 204]);
    d.set_brush(0xff6400, 13.5).unwrap();
    d.begin(60., 5., 1.);
    assert!(d.png().is_err() && d.svg().is_err());
    d.push(60., 90., 1.);
    assert!(d.end());
    assert_eq!(&d.pixels()[offset..][..3], &[255, 100, 0]);
    let both = d.pixels().to_vec();
    let mut copy = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert_eq!(copy.pixels(), both);
    copy.begin_erase(60., 5.);
    assert_eq!(copy.pixels(), blue);
    assert!(copy.end());
    assert!(copy.undo());
    assert_eq!(copy.pixels(), both);
    assert!(copy.redo());
    assert_eq!(copy.pixels(), blue);
    let svg = String::from_utf8(d.svg().unwrap()).unwrap();
    assert_eq!(svg.matches("<path ").count(), 2);
    assert!(svg.contains("#0044cc") && svg.contains("#ff6400") && !svg.contains("<image"));
    let mut reader = png::Decoder::new(Cursor::new(d.png().unwrap()))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!((info.width, info.height), (128, 96));
    assert_eq!(pixels, both);
}

#[test]
fn invalid_settings_never_replace_current_brush() {
    let mut d = Drawing::new(32, 32).unwrap();
    let brush = d.brush();
    for (rgb, width) in [(0x1000000, 5.), (0, 0.), (0, 65.), (0, f32::NAN)] {
        assert!(d.set_brush(rgb, width).is_err());
        assert_eq!(d.brush(), brush);
    }
    d.set_brush(0x000000, 64.).unwrap();
    d.begin(0., 0., 1.);
    assert!(d.end());
    d.begin_erase(30., 0.);
    assert!(d.end());
    assert!(d.pixels().iter().all(|&x| x == 255));
}
