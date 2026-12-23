//! Offline sACN (ANSI E1.31) data packet encoding. Port of `lumora/sacn.py`.
//! Encoding only: this crate must not open sockets in tests.

use std::fmt;

pub const PACKET_SIZE: usize = 638;
pub const UNIVERSE_SIZE: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Universe,
    Priority,
    Sequence,
    Options,
    Cid,
    Data,
    SourceName,
    /// The output buffer is not exactly `PACKET_SIZE` bytes.
    Buffer,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::Universe => "universe must be 1..63999",
            Error::Priority => "priority must be 0..200",
            Error::Sequence => "sequence must be 0..255",
            Error::Options => "options must be 0..255",
            Error::Cid => "cid must be 16 bytes",
            Error::Data => "data must be exactly 512 bytes",
            Error::SourceName => "source name must fit 63 UTF-8 bytes plus null",
            Error::Buffer => "output buffer must be exactly 638 bytes",
        })
    }
}

impl std::error::Error for Error {}

fn universe_ok(universe: i64) -> Result<u16, Error> {
    u16::try_from(universe)
        .ok()
        .filter(|u| (1..=63999).contains(u))
        .ok_or(Error::Universe)
}

/// Standard multicast group for a universe: `239.255.<hi>.<lo>`.
pub fn multicast_address(universe: i64) -> Result<String, Error> {
    let u = universe_ok(universe)?;
    Ok(format!("239.255.{}.{}", u >> 8, u & 0xFF))
}

fn flags_len(offset: usize) -> [u8; 2] {
    // PACKET_SIZE - offset is always below 0x1000.
    (0x7000u16 | (PACKET_SIZE - offset) as u16).to_be_bytes()
}

/// Encode one 512-slot frame into `out` (exactly 638 bytes) without
/// allocating. `out` is left untouched when an error is returned.
#[allow(clippy::too_many_arguments)]
pub fn encode_data_packet_into(
    out: &mut [u8],
    universe: i64,
    data: &[u8],
    cid: &[u8],
    source_name: &str,
    priority: i64,
    sequence: i64,
    options: i64,
) -> Result<(), Error> {
    let universe = universe_ok(universe)?;
    let priority = u8::try_from(priority)
        .ok()
        .filter(|p| *p <= 200)
        .ok_or(Error::Priority)?;
    let sequence = u8::try_from(sequence).map_err(|_| Error::Sequence)?;
    let options = u8::try_from(options).map_err(|_| Error::Options)?;
    if cid.len() != 16 {
        return Err(Error::Cid);
    }
    if data.len() != UNIVERSE_SIZE {
        return Err(Error::Data);
    }
    let name = source_name.as_bytes();
    if name.len() > 63 {
        return Err(Error::SourceName);
    }
    let out: &mut [u8; PACKET_SIZE] = out.try_into().map_err(|_| Error::Buffer)?;

    out[0..2].copy_from_slice(&[0x00, 0x10]);
    out[2..4].copy_from_slice(&[0x00, 0x00]);
    out[4..16].copy_from_slice(b"ASC-E1.17\0\0\0");
    out[16..18].copy_from_slice(&flags_len(16));
    out[18..22].copy_from_slice(&4u32.to_be_bytes());
    out[22..38].copy_from_slice(cid);
    out[38..40].copy_from_slice(&flags_len(38));
    out[40..44].copy_from_slice(&2u32.to_be_bytes());
    out[44..108].fill(0);
    out[44..44 + name.len()].copy_from_slice(name);
    out[108] = priority;
    out[109..111].copy_from_slice(&[0, 0]);
    out[111] = sequence;
    out[112] = options;
    out[113..115].copy_from_slice(&universe.to_be_bytes());
    out[115..117].copy_from_slice(&flags_len(115));
    out[117] = 0x02;
    out[118] = 0xa1;
    out[119..121].copy_from_slice(&[0, 0]);
    out[121..123].copy_from_slice(&[0, 1]);
    out[123..125].copy_from_slice(&513u16.to_be_bytes());
    out[125] = 0;
    out[126..].copy_from_slice(data);
    Ok(())
}

/// Allocating convenience wrapper around [`encode_data_packet_into`].
pub fn encode_data_packet(
    universe: i64,
    data: &[u8],
    cid: &[u8],
    source_name: &str,
    priority: i64,
    sequence: i64,
    options: i64,
) -> Result<Vec<u8>, Error> {
    let mut out = vec![0u8; PACKET_SIZE];
    encode_data_packet_into(
        &mut out,
        universe,
        data,
        cid,
        source_name,
        priority,
        sequence,
        options,
    )?;
    Ok(out)
}
