use crossdraw_engine::{Drawing, Recovery};

// (id, name, visible), bottom to top.
type Layers = Vec<(String, String, bool)>;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn layers(d: &Drawing) -> Layers {
    assert_eq!(d.layer_id(d.layer_count()), None);
    (0..d.layer_count())
        .map(|i| {
            let id = d.layer_id(i).unwrap().to_owned();
            let name = d.layer_name(i).unwrap().to_owned();
            (id, name, d.layer_visible(i).unwrap())
        })
        .collect()
}

fn check(d: &Drawing, model: &Layers, revision: u64, redo: bool) {
    assert_eq!(&layers(d), model);
    assert_eq!(d.revision(), revision);
    assert_eq!(d.can_redo(), redo);
    // Reopened hidden layers must stay editable, and removing them must not change the image.
    let mut reopened = Drawing::decode(&d.encode().unwrap()).unwrap();
    assert_eq!(&layers(&reopened), model);
    for i in (0..model.len()).rev().filter(|&i| !model[i].2) {
        reopened.delete_layer(i).unwrap();
    }
    assert_eq!(reopened.pixels(), d.pixels());
}

#[test]
fn random_layer_edits_match_model_through_history_and_restart() {
    let dir = std::env::temp_dir().join(format!("crossdraw-layers-{}", uuid::Uuid::new_v4()));
    let mut journal = Recovery::open(&dir).unwrap();
    let mut d = Drawing::new(32, 32).unwrap();
    d.set_brush(0x2a6f97, 4.).unwrap();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let (mut model, mut past, mut future) = (Layers::new(), Vec::<Layers>::new(), Vec::new());
    let mut revision = 0;
    for step in 0..400 {
        let len = model.len();
        let (i, j) = (rng.below(len + 2), rng.below(len + 2));
        let before = model.clone();
        let recorded = match rng.below(12) {
            0..=2 => {
                let mut at = || rng.below(30) as f32 + 1.;
                d.begin(at(), at(), 0.5);
                d.push(at(), at(), 1.);
                assert!(d.end());
                let id = d.layer_id(len).unwrap().to_owned();
                assert!(model.iter().all(|l| l.0 != id));
                model.push((id, d.layer_name(len).unwrap().to_owned(), true));
                true
            }
            3 => {
                let ok = d.toggle_layer(i).is_ok();
                assert_eq!(ok, i < len);
                if ok {
                    model[i].2 = !model[i].2;
                }
                ok
            }
            4 | 5 => {
                let ok = d.move_layer(i, j).is_ok();
                assert_eq!(ok, i < len && j < len);
                if ok {
                    let layer = model.remove(i);
                    model.insert(j, layer);
                }
                ok && i != j
            }
            6 => {
                let ok = d.delete_layer(i).is_ok();
                assert_eq!(ok, i < len);
                if ok {
                    model.remove(i);
                }
                ok
            }
            7 | 8 => {
                assert_eq!(d.undo(), !past.is_empty());
                if let Some(previous) = past.pop() {
                    future.push(std::mem::replace(&mut model, previous));
                    revision += 1;
                }
                false
            }
            9 => {
                assert_eq!(d.redo(), !future.is_empty());
                if let Some(next) = future.pop() {
                    past.push(std::mem::replace(&mut model, next));
                    revision += 1;
                }
                false
            }
            10 => {
                // The zigzag reaches every pixel, so exactly the visible layers are hit.
                d.begin_erase(0., 0.);
                for k in 0..5 {
                    let (from, to) = if k % 2 == 0 { (0., 32.) } else { (32., 0.) };
                    d.push(from, 8. * k as f32, 1.);
                    d.push(to, 8. * k as f32, 1.);
                }
                assert!(d.end());
                model.retain(|l| !l.2);
                model != before
            }
            _ => {
                d.begin(4., 4., 1.);
                assert!(d.toggle_layer(i).is_err());
                assert!(d.move_layer(i, i).is_err());
                assert!(d.delete_layer(i).is_err());
                d.cancel();
                false
            }
        };
        if recorded {
            past.push(before);
            future.clear();
            revision += 1;
        }
        if step % 40 == 39 {
            journal.checkpoint(&d).unwrap();
            drop(journal);
            journal = Recovery::open(&dir).unwrap();
            d = journal.restore().unwrap().unwrap();
        }
        check(&d, &model, revision, !future.is_empty());
    }
    drop(journal);
    std::fs::remove_dir_all(dir).unwrap();
}
