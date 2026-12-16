//! Modbus/TCP framing (MBAP): `tid(2) pid(2) length(2) uid(1) pdu`, where `length` counts the unit id and the PDU. Pure functions on
//! byte slices, shared by the server's state machine and the fuzz target. A PDU is at most 253 bytes, so a length is 2..=254.

/// Largest MBAP `length`: unit id plus a 253 byte PDU.
pub const MAX_LENGTH: usize = 254;
/// Bytes before the PDU: transaction id, protocol id, length, unit id.
pub const HEADER: usize = 7;

#[derive(Debug, PartialEq, Eq)]
pub enum Parse<'a> {
    /// Not a whole frame yet.
    Need,
    /// The stream is not Modbus/TCP (or a hostile frame): close the connection.
    Bad(&'static str),
    /// One frame and the bytes it took from the front of the buffer.
    Frame {
        tid: u16,
        uid: u8,
        pdu: &'a [u8],
        used: usize,
    },
}

/// Split the first frame off `buf`. The header is checked as soon as its six bytes are here, so a bad length never makes the
/// caller wait for (or buffer) the bytes it promises.
pub fn parse(buf: &[u8]) -> Parse<'_> {
    if buf.len() < 6 {
        return Parse::Need;
    }
    if buf[2] != 0 || buf[3] != 0 {
        return Parse::Bad("protocol id is not 0");
    }
    let length = usize::from(u16::from_be_bytes([buf[4], buf[5]]));
    if !(2..=MAX_LENGTH).contains(&length) {
        return Parse::Bad("MBAP length is outside 2..=254");
    }
    let used = 6 + length;
    if buf.len() < used {
        return Parse::Need;
    }
    Parse::Frame {
        tid: u16::from_be_bytes([buf[0], buf[1]]),
        uid: buf[6],
        pdu: &buf[HEADER..used],
        used,
    }
}

/// A reply frame. The server never sends an empty `pdu`; an unserved function is exception 1 (ww-v2tt).
pub fn frame(tid: u16, uid: u8, pdu: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + pdu.len());
    out.extend_from_slice(&tid.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&((pdu.len() + 1) as u16).to_be_bytes());
    out.push(uid);
    out.extend_from_slice(pdu);
    out
}

/// How a connection frames a PDU: Modbus/TCP's MBAP header (stock, also on a serial port), or RTU (`<framing>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    #[default]
    Mbap,
    Rtu,
}

/// The Modbus CRC-16 (polynomial 0xA001 reflected, start 0xFFFF).
pub fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xFFFF, |mut crc, b| {
        crc ^= u16::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                crc >> 1 ^ 0xA001
            } else {
                crc >> 1
            };
        }
        crc
    })
}

/// An RTU frame: `uid pdu crc(lo hi)`.
pub fn rtu_frame(uid: u8, pdu: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pdu.len() + 3);
    out.push(uid);
    out.extend_from_slice(pdu);
    out.extend_from_slice(&crc16(&out).to_le_bytes());
    out
}

/// The slave address and PDU of one whole RTU frame, or why it is not one.
pub fn rtu_parse(frame: &[u8]) -> Result<(u8, &[u8]), &'static str> {
    let Some((body, crc)) = frame.split_last_chunk::<2>().filter(|(b, _)| b.len() >= 2) else {
        return Err("an RTU frame is at least 4 bytes");
    };
    match u16::from_le_bytes(*crc) == crc16(body) {
        true => Ok((body[0], &body[1..])),
        false => Err("bad CRC"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(tid: u16, pid: u16, len: u16, rest: &[u8]) -> Vec<u8> {
        let mut v = [tid.to_be_bytes(), pid.to_be_bytes(), len.to_be_bytes()].concat();
        v.extend_from_slice(rest);
        v
    }

    #[test]
    fn a_whole_frame_is_split_off_with_its_ids() {
        let mut b = req(0x1234, 0, 6, &[7, 3, 0x9c, 0x40, 0, 1]);
        b.extend_from_slice(b"next");
        assert_eq!(
            parse(&b),
            Parse::Frame {
                tid: 0x1234,
                uid: 7,
                pdu: &[3, 0x9c, 0x40, 0, 1],
                used: 12
            }
        );
    }

    #[test]
    fn a_frame_not_yet_complete_needs_more_at_every_cut() {
        let b = req(1, 0, 6, &[1, 3, 0, 0, 0, 1]);
        for n in 0..b.len() {
            assert_eq!(parse(&b[..n]), Parse::Need, "{n} bytes");
        }
        assert!(matches!(parse(&b), Parse::Frame { .. }));
    }

    #[test]
    fn length_bounds_are_checked_from_the_header_alone() {
        for (len, ok) in [
            (0, false),
            (1, false),
            (2, true),
            (254, true),
            (255, false),
            (65535, false),
        ] {
            let b = req(1, 0, len, &[]);
            let p = parse(&b);
            match ok {
                true => assert_eq!(p, Parse::Need, "length {len}"),
                false => assert!(matches!(p, Parse::Bad(_)), "length {len}: {p:?}"),
            }
        }
        let mut full = req(1, 0, 254, &[1]);
        full.resize(6 + 254, 0);
        assert!(matches!(parse(&full), Parse::Frame { used: 260, .. }));
    }

    #[test]
    fn a_protocol_id_other_than_zero_is_bad_in_either_byte() {
        for pid in [1u16, 0x100, 0xFFFF] {
            assert_eq!(
                parse(&req(1, pid, 6, &[1, 3, 0, 0, 0, 1])),
                Parse::Bad("protocol id is not 0")
            );
        }
    }

    #[test]
    fn a_reply_frame_counts_the_unit_id_and_may_have_no_pdu() {
        assert_eq!(
            frame(0xABCD, 7, &[4, 2, 0x40, 0x20]),
            [0xAB, 0xCD, 0, 0, 0, 5, 7, 4, 2, 0x40, 0x20]
        );
        assert_eq!(frame(1, 255, &[]), [0, 1, 0, 0, 0, 1, 255]);
    }

    #[test]
    fn the_crc_matches_the_spec_vectors() {
        // Modbus over Serial Line 1.02 appendix B and the well known read request of 2 registers
        assert_eq!(crc16(&[0x02, 0x07]), 0x1241);
        assert_eq!(crc16(&[0x01, 0x03, 0x00, 0x00, 0x00, 0x0A]), 0xCDC5);
        assert_eq!(crc16(b"123456789"), 0x4B37);
        assert_eq!(crc16(&[]), 0xFFFF);
    }

    #[test]
    fn an_rtu_frame_has_the_address_first_and_the_crc_low_byte_first() {
        assert_eq!(
            rtu_frame(1, &[3, 0, 0, 0, 10]),
            [1, 3, 0, 0, 0, 10, 0xC5, 0xCD]
        );
        assert_eq!(
            rtu_parse(&[1, 3, 0, 0, 0, 10, 0xC5, 0xCD]),
            Ok((1, &[3, 0, 0, 0, 10][..]))
        );
        assert_eq!(rtu_parse(&rtu_frame(9, &[6, 1])), Ok((9, &[6, 1][..])));
    }

    #[test]
    fn an_rtu_frame_with_a_wrong_crc_or_too_short_is_refused() {
        assert_eq!(rtu_parse(&[1, 3, 0, 0, 0, 10, 0xC5, 0xCC]), Err("bad CRC"));
        assert_eq!(rtu_parse(&[1, 3, 0, 0, 0, 10, 0xC4, 0xCD]), Err("bad CRC"));
        let short = "an RTU frame is at least 4 bytes";
        for n in 0..4 {
            assert_eq!(rtu_parse(&[0; 4][..n]), Err(short), "{n} bytes");
        }
        assert!(rtu_parse(&rtu_frame(1, &[3])).is_ok());
    }
}
