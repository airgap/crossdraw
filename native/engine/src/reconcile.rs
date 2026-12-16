use super::Drawing;

/// What an offline drawing may do after its saved base and a remote copy are compared.
/// Inputs are only borrowed, so both originals and the local history survive every outcome.
pub enum Reconciliation {
    /// Local and remote hold the same drawing, apart from their save times.
    Same,
    /// Only the local drawing changed since the base. It may replace the remote copy.
    KeepLocal,
    /// Only the remote copy changed. This is the remote file as opening it would produce.
    TakeRemote(Box<Drawing>),
    /// Both changed in different ways. Neither may replace the other without the user.
    Conflict,
}

/// Compares `.crow` files for the last saved base and the remote copy with the open drawing.
pub fn reconcile(base: &[u8], local: &Drawing, remote: &[u8]) -> Result<Reconciliation, String> {
    let base = Drawing::decode(base)?;
    let remote = Drawing::decode(remote)?;
    // Live ink previews composite differently from a replay, and an unsaveable drawing
    // must not be reported as matching. Compare what saving the drawing would write.
    let local = Drawing::decode(&local.encode()?)?;
    if local.id != base.id {
        return Err("The open drawing is not a copy of this saved base".into());
    }
    if remote.id != base.id {
        return Err("The remote file is a different drawing".into());
    }
    // Decoding verifies every other field round trips, so only metadata.modified is ignored.
    if local.matches_project(&remote) {
        return Ok(Reconciliation::Same);
    }
    let decision = match (local.matches_project(&base), remote.matches_project(&base)) {
        (false, true) => Reconciliation::KeepLocal,
        (true, false) => Reconciliation::TakeRemote(Box::new(remote)),
        _ => Reconciliation::Conflict,
    };
    Ok(decision)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checked::Project;
    use crate::crow;
    use crate::timeline::fixtures::{animated, line};
    use crate::MAX_RASTER;

    const EARLIER: &str = "2026-12-01T09:00:00Z";
    const LATER: &str = "2026-12-12T18:30:00Z";

    // Encode pins the save time to the clock. Tests need distinct, known times.
    fn saved(d: &Drawing, modified: &str) -> Vec<u8> {
        let mut remaining = MAX_RASTER;
        crow::write(&Project {
            document: d.document(modified),
            chunks: d.chunks(&mut remaining).unwrap(),
        })
        .unwrap()
    }

    fn edited(bytes: &[u8], edit: impl FnOnce(&mut Drawing)) -> Vec<u8> {
        let mut d = Drawing::decode(bytes).unwrap();
        edit(&mut d);
        saved(&d, LATER)
    }

    fn inked() -> Drawing {
        let mut d = Drawing::new(16, 16).unwrap();
        line(&mut d, 2.);
        d
    }

    #[test]
    fn a_later_save_time_alone_is_not_a_change() {
        let d = inked();
        let base = saved(&d, EARLIER);
        let remote = saved(&d, LATER);
        assert_ne!(base, remote);
        assert!(matches!(
            reconcile(&base, &d, &remote).unwrap(),
            Reconciliation::Same
        ));
    }

    #[test]
    fn local_edits_win_only_over_an_unchanged_remote() {
        let mut d = inked();
        let base = saved(&d, EARLIER);
        let remote = saved(&Drawing::decode(&base).unwrap(), LATER);
        line(&mut d, 8.);
        d.rename_layer(0, "Sky".into()).unwrap();
        let (undo, revision) = (d.undo_len(), d.revision());
        assert!(matches!(
            reconcile(&base, &d, &remote).unwrap(),
            Reconciliation::KeepLocal
        ));
        assert_eq!((d.undo_len(), d.revision()), (undo, revision));
        assert!(d.undo());
        assert_eq!(d.layer_name(0), Some("Ink 1"));
        assert_eq!(d.layer_count(), 2);
    }

    #[test]
    fn remote_edits_are_taken_only_over_an_unchanged_drawing() {
        let d = inked();
        let base = saved(&d, EARLIER);
        let remote = edited(&base, |r| line(r, 10.));
        let Reconciliation::TakeRemote(taken) = reconcile(&base, &d, &remote).unwrap() else {
            panic!("only the remote copy changed");
        };
        assert!(taken.matches_project(&Drawing::decode(&remote).unwrap()));
        assert_eq!(taken.layer_count(), 2);
        assert_eq!(d.layer_count(), 1);
    }

    #[test]
    fn divergent_edits_conflict_unless_they_agree() {
        let mut d = inked();
        let base = saved(&d, EARLIER);
        d.rename_layer(0, "Sky".into()).unwrap();
        let same = edited(&base, |r| r.rename_layer(0, "Sky".into()).unwrap());
        assert!(matches!(
            reconcile(&base, &d, &same).unwrap(),
            Reconciliation::Same
        ));
        let other = edited(&base, |r| r.rename_layer(0, "Sea".into()).unwrap());
        assert!(matches!(
            reconcile(&base, &d, &other).unwrap(),
            Reconciliation::Conflict
        ));
        // Edits to different layers are not merged either.
        let added = edited(&base, |r| line(r, 10.));
        assert!(matches!(
            reconcile(&base, &d, &added).unwrap(),
            Reconciliation::Conflict
        ));
        assert_eq!(d.layer_name(0), Some("Sky"));
    }

    #[test]
    fn invisible_raster_and_hidden_layer_changes_count() {
        let mut d = Drawing::new(16, 16).unwrap();
        let index = d.add_raster("Paint".into(), vec![0; 1024]).unwrap();
        let base = saved(&d, EARLIER);
        // Color under zero alpha changes the stored layer but no composited pixel.
        let remote = edited(&base, |r| r.strokes[index].raster.as_mut().unwrap()[0] = 9);
        assert_eq!(
            Drawing::decode(&remote).unwrap().pixels(),
            Drawing::decode(&base).unwrap().pixels()
        );
        let Reconciliation::TakeRemote(taken) = reconcile(&base, &d, &remote).unwrap() else {
            panic!("only the remote raster changed");
        };
        assert_eq!(taken.strokes[index].raster.as_ref().unwrap()[0], 9);

        // A hidden layer also leaves the pixels alone.
        d.toggle_layer(index).unwrap();
        assert!(matches!(
            reconcile(&base, &d, &base).unwrap(),
            Reconciliation::KeepLocal
        ));
        assert!(matches!(
            reconcile(&base, &d, &remote).unwrap(),
            Reconciliation::Conflict
        ));
        assert_eq!(d.strokes[index].raster.as_ref().unwrap()[0], 0);
    }

    #[test]
    fn animation_cels_are_compared() {
        let d = animated();
        let base = saved(&d, EARLIER);
        let remote = edited(&base, |r| {
            r.cels.values_mut().next().unwrap()[1].name = "Moon".into();
        });
        assert!(matches!(
            reconcile(&base, &d, &remote).unwrap(),
            Reconciliation::TakeRemote(_)
        ));
    }

    #[test]
    fn unrelated_unreadable_or_unfinished_inputs_are_refused() {
        let mut d = inked();
        let base = saved(&d, EARLIER);
        let stranger = saved(&inked(), LATER);
        assert!(reconcile(&base, &d, &stranger).is_err());
        assert!(reconcile(&stranger, &d, &base).is_err());
        assert!(reconcile(&base, &d, &base[..base.len() - 1]).is_err());
        let mut oversized = base.clone();
        oversized.resize(crow::MAX_BYTES + 1, 0);
        assert!(reconcile(&base, &d, &oversized).is_err());
        assert!(reconcile(&oversized, &d, &base).is_err());

        let revision = d.revision();
        d.begin(3., 9., 1.);
        d.push(12., 9., 1.);
        assert!(reconcile(&base, &d, &base).is_err());
        assert!(d.end());
        assert_eq!(d.revision(), revision + 1);
    }
}
