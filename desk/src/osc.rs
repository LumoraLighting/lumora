//! Reading OSC 1.0 messages, one in each datagram. There is no socket here.

use crate::controls::check_input;

/// The most bytes in a datagram: what fits in one Ethernet frame over IPv4.
pub const MAX_DATAGRAM: usize = 1472;

/// The path and the value of the message in one datagram, or nothing when it is
/// not a message that is taken.
///
/// - The path is one that `osc:` takes as an input, see [`crate::controls`].
/// - The value is that of the first argument, which is of type `f`, `i`, `T` or
///   `F`, and is kept in 0 to 1: a number outside it, an infinity too, becomes
///   the nearest end. NaN is refused. There is no value without arguments.
/// - Further arguments are not used, but the message has to be whole: each of
///   them is all there, and nothing follows the last.
/// - The type tag string is needed, also without arguments, so that a message
///   that was cut short is not taken for one without them.
/// - Each string and blob is filled with zero bytes to a multiple of four.
/// - Bundles are not taken.
pub fn read(data: &[u8]) -> Option<(&str, Option<f32>)> {
    if data.len() > MAX_DATAGRAM {
        return None;
    }
    let (path, rest) = string(data)?;
    let path = std::str::from_utf8(path).ok()?;
    check_input(&format!("osc:{path}")).ok()?;
    let (tags, mut rest) = string(rest)?;
    let tags = tags.strip_prefix(b",")?;
    let value = match tags.first() {
        None => None,
        Some(b'f') => {
            let number = f32::from_be_bytes(*rest.first_chunk()?);
            if number.is_nan() {
                return None;
            }
            Some(number.clamp(0.0, 1.0))
        }
        Some(b'i') => Some(i32::from_be_bytes(*rest.first_chunk()?).clamp(0, 1) as f32),
        Some(b'T') => Some(1.0),
        Some(b'F') => Some(0.0),
        Some(_) => return None,
    };
    // How deep in arrays.
    let mut depth = 0_usize;
    for tag in tags {
        rest = match tag {
            b'T' | b'F' | b'N' | b'I' => rest,
            b'i' | b'f' | b'c' | b'r' | b'm' => rest.get(4..)?,
            b'h' | b't' | b'd' => rest.get(8..)?,
            b's' | b'S' => string(rest)?.1,
            b'b' => blob(rest)?,
            b'[' => {
                depth += 1;
                rest
            }
            b']' => {
                depth = depth.checked_sub(1)?;
                rest
            }
            _ => return None,
        };
    }
    (depth == 0 && rest.is_empty()).then_some((path, value))
}

/// The string at the start, without its end, and what follows it.
fn string(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let length = data.iter().position(|&b| b == 0)?;
    // At least one zero byte ends it.
    let rest = padded(data, length, length + 1)?;
    Some((&data[..length], rest))
}

/// What follows the blob at the start: its length and then its bytes.
fn blob(data: &[u8]) -> Option<&[u8]> {
    let length = i32::from_be_bytes(*data.first_chunk()?);
    let length = usize::try_from(length).ok()?;
    let data = &data[4..];
    if length > data.len() {
        return None;
    }
    padded(data, length, length)
}

/// What follows `used` bytes, of which those after `length` are zeros, and
/// more zeros up to a multiple of four.
fn padded(data: &[u8], length: usize, used: usize) -> Option<&[u8]> {
    let end = used.next_multiple_of(4);
    let zeros = data.get(length..end)?.iter().all(|&b| b == 0);
    zeros.then(|| &data[end..])
}
