//! Offline Art-Net ArtDmx encoding. Port of `lumora/artnet.py`.
//! Pure functions: no sockets, no I/O.

use std::fmt;

pub const ARTNET_ID: &[u8; 8] = b"Art-Net\0";
pub const OP_DMX: u16 = 0x5000;
pub const PROTOCOL_VERSION: u16 = 14;
pub const PACKET_LENGTH: usize = 530;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    PortAddress,
    Sequence,
    Physical,
    Data,
    /// The output buffer is not exactly `PACKET_LENGTH` bytes.
    Buffer,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Error::PortAddress => "port address out of range 0..32767",
            Error::Sequence => "sequence out of range 0..255",
            Error::Physical => "physical out of range 0..255",
            Error::Data => "data must be exactly 512 bytes",
            Error::Buffer => "output buffer must be exactly 530 bytes",
        })
    }
}

impl std::error::Error for Error {}

/// Convert a Lumora universe (counted from 1) to an Art-Net port address:
/// `universe - offset`, which must be in 0..=32767.
pub fn universe_to_port_address(universe: i64, offset: i64) -> Result<u16, Error> {
    universe
        .checked_sub(offset)
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p <= 0x7FFF)
        .ok_or(Error::PortAddress)
}

/// Encode one 512-byte frame into `out` (exactly 530 bytes) without
/// allocating. `out` is left untouched when an error is returned.
pub fn encode_artdmx_into(
    out: &mut [u8],
    data: &[u8],
    port_address: i64,
    sequence: i64,
    physical: i64,
) -> Result<(), Error> {
    if data.len() != 512 {
        return Err(Error::Data);
    }
    let port = u16::try_from(port_address)
        .ok()
        .filter(|p| *p <= 0x7FFF)
        .ok_or(Error::PortAddress)?;
    let sequence = u8::try_from(sequence).map_err(|_| Error::Sequence)?;
    let physical = u8::try_from(physical).map_err(|_| Error::Physical)?;
    let out: &mut [u8; PACKET_LENGTH] = out.try_into().map_err(|_| Error::Buffer)?;
    out[0..8].copy_from_slice(ARTNET_ID);
    out[8..10].copy_from_slice(&OP_DMX.to_le_bytes());
    out[10..12].copy_from_slice(&PROTOCOL_VERSION.to_be_bytes());
    out[12] = sequence;
    out[13] = physical;
    out[14..16].copy_from_slice(&port.to_le_bytes());
    out[16..18].copy_from_slice(&512u16.to_be_bytes());
    out[18..].copy_from_slice(data);
    Ok(())
}

/// Allocating convenience wrapper around [`encode_artdmx_into`].
pub fn encode_artdmx(
    data: &[u8],
    port_address: i64,
    sequence: i64,
    physical: i64,
) -> Result<Vec<u8>, Error> {
    let mut out = vec![0u8; PACKET_LENGTH];
    encode_artdmx_into(&mut out, data, port_address, sequence, physical)?;
    Ok(out)
}
