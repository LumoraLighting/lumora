//! Dry LPX1-to-Stage bridge. No server, worker, output or authentication changes.
//! Exclusive Stage borrow prevents out-of-band patch/ownership changes while active.
use super::Stage;
use crate::pixelwire::{Dictionary, Receiver};
use crate::wire::{Answer, Do};

pub struct DryPixelSession<'a> {
    stage: &'a mut Stage,
    receiver: Receiver,
    id: u64,
    name: String,
}

impl<'a> DryPixelSession<'a> {
    /// Register only direct, settable rig attributes on a dry stage.
    /// The caller supplies a connection-local id and fresh epoch; this prototype
    /// does not negotiate them or authorize a remote client.
    pub fn register(
        stage: &'a mut Stage,
        id: u64,
        name: String,
        dictionary: Dictionary,
        epoch: [u8; 16],
    ) -> Result<Self, String> {
        if stage.output.is_some() || stage.patch.is_none() || stage.plugins.contains_key(&id) {
            return Err("dry patched stage and unused plugin id required".into());
        }
        for (unit, attribute) in dictionary.keys() {
            if stage
                .playback
                .renderer()
                .default_of(unit, attribute)
                .is_none()
            {
                return Err(format!(
                    "not a direct profile attribute: {unit} {attribute}"
                ));
            }
            stage
                .playback
                .can_set(unit, attribute)
                .map_err(|e| format!("{unit} {attribute}: {e}"))?;
        }
        Ok(Self {
            stage,
            receiver: Receiver::new(dictionary, epoch),
            id,
            name,
        })
    }

    pub fn closed(&self) -> bool {
        self.receiver.closed()
    }

    pub fn sequence(&self) -> u64 {
        self.receiver.sequence()
    }

    /// One call applies at most one validated mixer transaction, then commits
    /// decoder state. Any protocol or mixer failure closes and releases.
    pub fn apply(&mut self, frame: &[u8]) -> Result<(), String> {
        fn apply_inner(
            stage: &mut Stage,
            receiver: &mut Receiver,
            id: u64,
            name: &str,
            frame: &[u8],
        ) -> Result<(), String> {
            let tx = receiver.prepare(frame).map_err(str::to_string)?;
            let keys = tx.keys();
            if frame[4] == 3 {
                // A terminal release removes the plugin itself, not just its keys.
                stage.leave(id)?;
            } else if !tx.sets().is_empty() || !tx.releases().is_empty() {
                let set = tx
                    .sets()
                    .iter()
                    .map(|(slot, v)| {
                        let (u, a) = &keys[*slot as usize];
                        (u.clone(), a.clone(), *v)
                    })
                    .collect();
                let gone = tx
                    .releases()
                    .iter()
                    .map(|slot| keys[*slot as usize].clone())
                    .collect();
                stage.set(id, name, set, gone)?;
            }
            tx.commit();
            Ok(())
        }
        if let Err(why) = apply_inner(self.stage, &mut self.receiver, self.id, &self.name, frame) {
            return match self.disconnect() {
                Ok(()) => Err(why),
                Err(release) => Err(format!("{why}; release failed: {release}")),
            };
        }
        Ok(())
    }

    /// Cues and programmer edits remain usable. A patch/show replacement or
    /// Stop closes the epoch BEFORE the action, even if the edit is rejected.
    pub fn act(&mut self, what: Do, now_us: i64) -> Result<Answer, String> {
        let invalidates = matches!(&what, Do::Stop)
            || matches!(&what, Do::Edit(e) if e.patch.is_some() || e.whole || e.fresh || e.show.is_some());
        if invalidates {
            self.disconnect()?;
        }
        self.stage.act(what, now_us)
    }

    pub fn tick(&mut self, now_us: i64) -> Result<(), String> {
        self.stage.tick(now_us)
    }

    pub fn frames(&self) -> &[crate::profile::Frame] {
        self.stage.frames()
    }

    /// Fail-closed even if an unexpected mixer release error is reported.
    pub fn disconnect(&mut self) -> Result<(), String> {
        self.receiver.disconnect();
        self.stage.leave(self.id)
    }
}

impl Drop for DryPixelSession<'_> {
    fn drop(&mut self) {
        let _ = self.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cues::CueList;
    use crate::pixelwire::MAX_KEYS;
    use crate::profile::{Attribute, Profile, Transition};
    use crate::rig::{Types, Unit, Units};
    use crate::wire::{Edit, ListEdit, Patched, MAIN};

    fn patch(universes: u64, channels: u64) -> Patched {
        let attrs = (0..channels)
            .map(|i| Attribute {
                name: format!("red.{i:03}"),
                coarse: i + 1,
                fine: None,
                default: 0,
                transition: if channels == 2 && i == 1 {
                    Transition::Locked
                } else {
                    Transition::Fade
                },
            })
            .collect::<Vec<_>>();
        let profile = Profile::new("test", "pixel", "test", channels, &attrs).unwrap();
        Patched {
            types: Types::from([("pixel".into(), profile)]),
            units: (1..=universes)
                .map(|i| {
                    (
                        i,
                        Unit {
                            fixture: format!("strip-{i:02}"),
                            kind: "pixel".into(),
                            universe: i,
                            address: 1,
                            more: vec![],
                        },
                    )
                })
                .collect::<Units>(),
        }
    }

    fn packet(
        digest: &[u8; 32],
        epoch: [u8; 16],
        kind: u8,
        seq: u64,
        values: u16,
        gone: u16,
    ) -> Vec<u8> {
        let mut f = b"LPX1".to_vec();
        f.push(kind);
        f.extend(epoch);
        f.extend(digest);
        f.extend(seq.to_be_bytes());
        f.extend(values.to_be_bytes());
        f.extend(gone.to_be_bytes());
        f
    }

    fn setup(patch: Patched) -> Stage {
        let mut stage = Stage::new().unwrap();
        stage
            .act(
                Do::Edit(Box::new(Edit {
                    whole: true,
                    patch: Some(patch),
                    ..Edit::default()
                })),
                0,
            )
            .unwrap();
        stage
    }

    #[test]
    fn full_scale_delta_and_terminal_release() {
        let mut stage = setup(patch(32, 512));
        let d = Dictionary::new(
            (1..=32)
                .flat_map(|u| {
                    (0..512).map(move |a| (format!("strip-{u:02}"), format!("red.{a:03}")))
                })
                .collect(),
        )
        .unwrap();
        let digest = *d.digest();
        let epoch = [1; 16];
        let mut original = setup(patch(32, 512));
        let rows = d
            .keys()
            .iter()
            .cloned()
            .map(|(u, a)| (u, a, 0x4400))
            .collect();
        original.set(1, "pixel", rows, vec![]).unwrap();
        original.tick(0).unwrap();
        let mut session =
            DryPixelSession::register(&mut stage, 1, "pixel".into(), d, epoch).unwrap();
        let mut full = packet(&digest, epoch, 1, 1, MAX_KEYS as u16, 0);
        for _ in 0..MAX_KEYS {
            full.extend(0x4400u16.to_be_bytes());
        }
        session.apply(&full).unwrap();
        session.tick(0).unwrap();
        assert_eq!(session.frames(), original.frames());
        assert_eq!(session.frames().len(), 32);
        assert!(session.frames().iter().flatten().all(|v| *v == 0x44));
        let mut sparse = packet(&digest, epoch, 2, 2, 1, 1);
        sparse.extend([0, 0, 0x66, 0, 0, 1]);
        session.apply(&sparse).unwrap();
        session.tick(25000).unwrap();
        original
            .set(
                1,
                "pixel",
                vec![("strip-01".into(), "red.000".into(), 0x6600)],
                vec![("strip-01".into(), "red.001".into())],
            )
            .unwrap();
        original.tick(25000).unwrap();
        assert_eq!(session.frames(), original.frames());
        assert_eq!(&session.frames()[0][..3], &[0x66, 0, 0x44]);
        session.apply(&packet(&digest, epoch, 3, 3, 0, 0)).unwrap();
        session.tick(50000).unwrap();
        original.leave(1).unwrap();
        original.tick(50000).unwrap();
        assert_eq!(session.frames(), original.frames());
        assert!(session.closed());
        assert_eq!(session.sequence(), 3);
        assert!(session.frames().iter().flatten().all(|v| *v == 0));
        assert!(session.apply(&full).is_err());
    }

    #[test]
    fn malformed_frame_releases_to_underlying_plugin_and_cue() {
        let mut stage = setup(patch(1, 2));
        let key = ("strip-01".to_string(), "red.000".to_string());
        let mut cues = CueList::new();
        cues.add_cue("a", "1", &[(&key.0, &key.1, Some(0x1100))])
            .unwrap();
        stage
            .act(
                Do::Edit(Box::new(Edit {
                    lists: vec![ListEdit {
                        number: MAIN,
                        cues,
                        ..ListEdit::default()
                    }],
                    ..Edit::default()
                })),
                0,
            )
            .unwrap();
        stage.act(Do::Go, 0).unwrap();
        stage
            .set(
                8,
                "under",
                vec![(key.0.clone(), key.1.clone(), 0x2200)],
                vec![],
            )
            .unwrap();
        let d = Dictionary::new(vec![key.clone()]).unwrap();
        let digest = *d.digest();
        let epoch = [3; 16];
        {
            let mut s = DryPixelSession::register(&mut stage, 9, "pixel".into(), d, epoch).unwrap();
            let mut full = packet(&digest, epoch, 1, 1, 1, 0);
            full.extend([0x55, 0]);
            s.apply(&full).unwrap();
            s.tick(0).unwrap();
            assert_eq!(s.frames()[0][0], 0x55);
            let mut bad = packet(&digest, epoch, 2, 2, 1, 0);
            bad.extend([0, 1, 0x99, 0]);
            assert!(s.apply(&bad).is_err());
            s.tick(25000).unwrap();
            assert!(s.closed());
            assert_eq!(s.sequence(), 1);
            assert_eq!(s.frames()[0][0], 0x22);
        }
        stage.leave(8).unwrap();
        stage.tick(50000).unwrap();
        assert_eq!(stage.frames()[0][0], 0x11);
    }

    #[test]
    fn patch_change_and_drop_release_and_stale_epoch_is_rejected() {
        let mut stage = setup(patch(1, 2));
        let key = ("strip-01".into(), "red.000".into());
        let d = Dictionary::new(vec![key.clone()]).unwrap();
        let digest = *d.digest();
        let epoch = [1; 16];
        let mut full = packet(&digest, epoch, 1, 1, 1, 0);
        full.extend([0x44, 0]);
        {
            let mut s = DryPixelSession::register(&mut stage, 1, "pixel".into(), d, epoch).unwrap();
            s.apply(&full).unwrap();
            s.act(
                Do::Edit(Box::new(Edit {
                    patch: Some(patch(1, 2)),
                    ..Edit::default()
                })),
                0,
            )
            .unwrap();
            assert!(s.closed());
            assert!(s.apply(&full).is_err());
            s.tick(0).unwrap();
            assert_eq!(s.frames()[0][0], 0);
        }
        let d = Dictionary::new(vec![key.clone()]).unwrap();
        {
            let mut s =
                DryPixelSession::register(&mut stage, 2, "pixel".into(), d, [2; 16]).unwrap();
            assert!(s.apply(&full).is_err());
            assert!(s.closed());
        }
        let d = Dictionary::new(vec![key]).unwrap();
        {
            let mut s =
                DryPixelSession::register(&mut stage, 3, "pixel".into(), d, [3; 16]).unwrap();
            let mut fresh = packet(&digest, [3; 16], 1, 1, 1, 0);
            fresh.extend([0x44, 0]);
            s.apply(&fresh).unwrap();
        }
        stage.tick(0).unwrap();
        assert_eq!(stage.frames()[0][0], 0);
        let locked = Dictionary::new(vec![("strip-01".into(), "red.001".into())]).unwrap();
        assert!(DryPixelSession::register(&mut stage, 4, "pixel".into(), locked, [4; 16]).is_err());
    }
}
