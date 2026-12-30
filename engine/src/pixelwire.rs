//! LPX1 transactional decoder shared by dry and authenticated sessions.
//! A prepared transaction does not modify ownership until explicitly committed.
//! Live integration must authenticate, bind epoch and dictionary to the current
//! patch, apply atomically to the mixer and ACK, or disconnect/release on failure.
use crate::offer::sha256;

pub const MAX_KEYS: usize = 16_384;
pub const HEADER: usize = 65;
pub const MAX_FRAME: usize = HEADER + 4 * MAX_KEYS;
pub type Key = (String, String);

#[derive(Debug)]
pub struct Dictionary {
    keys: Vec<Key>,
    digest: [u8; 32],
}

impl Dictionary {
    pub fn new(mut keys: Vec<Key>) -> Result<Self, &'static str> {
        if keys.is_empty() || keys.len() > MAX_KEYS {
            return Err("invalid dictionary size");
        }
        keys.sort_unstable();
        if keys.windows(2).any(|p| p[0] == p[1]) {
            return Err("duplicate dictionary key");
        }
        let mut bytes = Vec::new();
        for (fixture, attr) in &keys {
            for part in [fixture, attr] {
                if part.is_empty() || part.len() > 256 {
                    return Err("invalid dictionary key length");
                }
                bytes.extend_from_slice(&(part.len() as u16).to_be_bytes());
                bytes.extend_from_slice(part.as_bytes());
            }
        }
        let digest = sha256(&bytes);
        Ok(Self { keys, digest })
    }

    pub fn keys(&self) -> &[Key] {
        &self.keys
    }

    pub fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

pub struct Receiver {
    dictionary: Dictionary,
    epoch: [u8; 16],
    sequence: u64,
    held: Vec<Option<u16>>,
    count: usize,
    closed: bool,
}

impl Receiver {
    pub fn new(dictionary: Dictionary, epoch: [u8; 16]) -> Self {
        let held = vec![None; dictionary.keys.len()];
        Self {
            dictionary,
            epoch,
            sequence: 0,
            held,
            count: 0,
            closed: false,
        }
    }

    pub fn held(&self) -> &[Option<u16>] {
        &self.held
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    pub fn closed(&self) -> bool {
        self.closed
    }

    /// Offline ownership only; live disconnect must release the actual mixer.
    pub fn disconnect(&mut self) {
        self.held.fill(None);
        self.count = 0;
        self.closed = true;
    }

    /// Validate every byte and slot before creating an exclusive transaction.
    /// No state is mutated. Dropping the transaction (e.g. a mixer reject)
    /// preserves both ownership and sequence. A live caller must then close.
    pub fn prepare(&mut self, frame: &[u8]) -> Result<Transaction<'_>, &'static str> {
        if self.closed || !(HEADER..=MAX_FRAME).contains(&frame.len()) {
            return Err("closed receiver or invalid frame length");
        }
        let kind = frame[4];
        let seq = u64::from_be_bytes(frame[53..61].try_into().unwrap());
        let values = word(&frame[61..63]) as usize;
        let gone = word(&frame[63..65]) as usize;
        let len = self.held.len();
        if &frame[..4] != b"LPX1"
            || frame[5..21] != self.epoch
            || frame[21..53] != self.dictionary.digest
            || self.sequence.checked_add(1) != Some(seq)
            || values + gone > len
        {
            return Err("invalid identity, sequence or count");
        }
        let body = &frame[HEADER..];
        let mut sets = Vec::with_capacity(values);
        let mut releases = Vec::with_capacity(gone);
        let mut count = self.count;
        match kind {
            1 => {
                if values != len || gone != 0 || body.len() != 2 * values {
                    return Err("malformed full frame");
                }
                sets.extend(
                    body.as_chunks::<2>()
                        .0
                        .iter()
                        .enumerate()
                        .map(|(i, v)| (i as u16, word(v))),
                );
                count = len;
            }
            2 => {
                if body.len() != 4 * values + 2 * gone {
                    return Err("malformed delta");
                }
                let mut last = None;
                for row in body[..4 * values].as_chunks::<4>().0 {
                    let slot = word(&row[..2]);
                    let i = slot as usize;
                    if i >= len || last.is_some_and(|p| p >= slot) {
                        return Err("unordered, duplicate or invalid set slot");
                    }
                    if self.held[i].is_none() {
                        count += 1;
                    }
                    sets.push((slot, word(&row[2..])));
                    last = Some(slot);
                }
                last = None;
                // Both lists are strictly ordered: merge-walk instead of a hash set.
                let mut sets_iter = sets.iter().peekable();
                for row in body[4 * values..].as_chunks::<2>().0 {
                    let slot = word(row);
                    let i = slot as usize;
                    while sets_iter.peek().is_some_and(|r| r.0 < slot) {
                        sets_iter.next();
                    }
                    if i >= len
                        || last.is_some_and(|p| p >= slot)
                        || sets_iter.peek().is_some_and(|r| r.0 == slot)
                        || self.held[i].is_none()
                    {
                        return Err("invalid release slot");
                    }
                    releases.push(slot);
                    count -= 1;
                    last = Some(slot);
                }
                if count == 0 {
                    return Err("empty ownership needs terminal release");
                }
            }
            3 => {
                if values != 0 || gone != 0 || !body.is_empty() {
                    return Err("malformed release");
                }
                releases.extend(
                    self.held
                        .iter()
                        .enumerate()
                        .filter_map(|(i, v)| v.map(|_| i as u16)),
                );
                count = 0;
            }
            _ => return Err("unknown frame kind"),
        }
        Ok(Transaction {
            receiver: self,
            seq,
            sets,
            releases,
            count,
            terminal: kind == 3,
        })
    }
}

fn word(bytes: &[u8]) -> u16 {
    u16::from_be_bytes(bytes.try_into().unwrap())
}

/// The exclusive borrow prevents a second transaction or disconnect while
/// this one is prepared. All indices were checked against this dictionary.
pub struct Transaction<'a> {
    receiver: &'a mut Receiver,
    seq: u64,
    sets: Vec<(u16, u16)>,
    releases: Vec<u16>,
    count: usize,
    terminal: bool,
}

impl Transaction<'_> {
    pub fn sets(&self) -> &[(u16, u16)] {
        &self.sets
    }

    /// A FULL packet is a transport optimisation. Reapplying unchanged
    /// slots would steal precedence from another plugin on the same key.
    pub(crate) fn changes(&self) -> impl Iterator<Item = (u16, u16)> + '_ {
        self.sets
            .iter()
            .copied()
            .filter(|&(slot, value)| self.receiver.held[usize::from(slot)] != Some(value))
    }

    pub fn releases(&self) -> &[u16] {
        &self.releases
    }

    pub fn keys(&self) -> &[Key] {
        self.receiver.dictionary.keys()
    }

    /// Publish only after a downstream atomic apply has succeeded.
    pub fn commit(self) {
        for (slot, value) in self.sets {
            self.receiver.held[slot as usize] = Some(value);
        }
        for slot in self.releases {
            self.receiver.held[slot as usize] = None;
        }
        self.receiver.count = self.count;
        self.receiver.sequence = self.seq;
        self.receiver.closed = self.terminal;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Vector {
        keys: Vec<Key>,
        digest: String,
        epoch: String,
        frames: Vec<(String, Vec<Option<u16>>)>,
    }
    fn unhex(s: &str) -> Vec<u8> {
        s.as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
            .collect()
    }
    #[test]
    fn python_vectors_and_rejected_transaction() {
        let vector: Vector =
            serde_json::from_str(include_str!("../../vectors/pixelwire.json")).unwrap();
        let dictionary = Dictionary::new(vector.keys).unwrap();
        assert_eq!(dictionary.digest().as_slice(), unhex(&vector.digest));
        let epoch = unhex(&vector.epoch).try_into().unwrap();
        let mut r = Receiver::new(dictionary, epoch);
        for (i, (frame, held)) in vector.frames.iter().enumerate() {
            let frame = unhex(frame);
            let before = r.held().to_vec();
            let sequence = r.sequence();
            // Every truncated prefix and trailing byte is rejected atomically.
            for n in 0..frame.len() {
                assert!(r.prepare(&frame[..n]).is_err());
            }
            let mut trailing = frame.clone();
            trailing.push(0);
            assert!(r.prepare(&trailing).is_err());
            for offset in [0, 5, 21, 60] {
                let mut corrupt = frame.clone();
                corrupt[offset] ^= 0x80;
                assert!(r.prepare(&corrupt).is_err());
            }
            {
                let _uncommitted = r.prepare(&frame).unwrap();
            }
            assert_eq!(r.held(), before);
            assert_eq!(r.sequence(), sequence);
            r.prepare(&frame).unwrap().commit();
            assert_eq!(r.held(), held);
            assert_eq!(r.sequence(), i as u64 + 1);
            assert!(r.prepare(&frame).is_err()); // replay
        }
        assert!(r.closed());
        assert!(r.held().iter().all(Option::is_none));
    }

    #[test]
    fn rejects_bad_order_overlap_and_unowned_release() {
        let d = Dictionary::new(vec![
            ("a".into(), "x".into()),
            ("b".into(), "x".into()),
            ("c".into(), "x".into()),
        ])
        .unwrap();
        let mut header = b"LPX1".to_vec();
        header.push(1);
        header.extend([7; 16]);
        header.extend(d.digest());
        header.extend(1u64.to_be_bytes());
        header.extend([0, 3, 0, 0]);
        let mut full = header.clone();
        full.extend([0, 1, 0, 2, 0, 3]);
        let mut r = Receiver::new(d, [7; 16]);
        r.prepare(&full).unwrap().commit();
        header[4] = 2;
        header[60] = 2;
        let cases: &[(&[u8], &[u8])] = &[
            (&[0, 2, 0, 0], &[0, 1, 0, 1, 0, 0, 0, 2]), // descending
            (&[0, 2, 0, 0], &[0, 1, 0, 1, 0, 1, 0, 2]), // duplicate
            (&[0, 1, 0, 1], &[0, 1, 0, 1, 0, 1]),       // overlap
            (&[0, 1, 0, 0], &[0, 3, 0, 1]),             // outside dictionary
            (&[0, 0, 0, 2], &[0, 1, 0, 0]),             // descending release
            (&[0, 0, 0, 3], &[0, 0, 0, 1, 0, 2]),       // empty delta
        ];
        for (counts, body) in cases {
            header[61..65].copy_from_slice(counts);
            let mut frame = header.clone();
            frame.extend(*body);
            assert!(r.prepare(&frame).is_err());
            assert_eq!(r.held(), &[Some(1), Some(2), Some(3)]);
            assert_eq!(r.sequence(), 1);
        }
        header[61..65].copy_from_slice(&[0, 0, 0, 1]);
        let mut valid = header.clone();
        valid.extend([0, 1]);
        r.prepare(&valid).unwrap().commit();
        valid[60] = 3;
        assert!(r.prepare(&valid).is_err()); // now unowned
        r.disconnect();
        assert!(r.closed());
        assert_eq!(r.held(), &[None, None, None]);
    }

    #[test]
    fn bounded_dictionary_and_max_full() {
        assert!(Dictionary::new(vec![]).is_err());
        assert!(Dictionary::new(vec![("a".into(), "x".into()); 2]).is_err());
        assert!(Dictionary::new(vec![("a".repeat(257), "x".into())]).is_err());
        assert!(Dictionary::new(vec![("a".into(), "x".into()); MAX_KEYS + 1]).is_err());
        let d = Dictionary::new(
            (0..MAX_KEYS)
                .map(|i| (format!("{i:05}"), "x".into()))
                .collect(),
        )
        .unwrap();
        let mut frame = b"LPX1".to_vec();
        frame.push(1);
        frame.extend([7; 16]);
        frame.extend(d.digest());
        frame.extend(1u64.to_be_bytes());
        frame.extend((MAX_KEYS as u16).to_be_bytes());
        frame.extend(0u16.to_be_bytes());
        for i in 0..MAX_KEYS {
            frame.extend((i as u16 * 4).to_be_bytes());
        }
        let mut r = Receiver::new(d, [7; 16]);
        r.prepare(&frame).unwrap().commit();
        assert_eq!(r.held()[MAX_KEYS - 1], Some(65532));
        assert_eq!(r.held().iter().flatten().count(), MAX_KEYS);
    }
}
