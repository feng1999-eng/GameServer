//! v1 framing. Only the routing header is interpreted on the relay.
use bytes::{BufMut, Bytes, BytesMut};
use prost::Message;

#[derive(Clone, Message)]
#[prost(skip_debug)]
pub struct Hello {
    #[prost(string, tag = "1")]
    pub game: String,
    #[prost(uint32, tag = "2")]
    pub version: u32,
    #[prost(string, tag = "3")]
    pub code: String,
    #[prost(string, tag = "4")]
    pub resume: String,
    #[prost(string, tag = "5")]
    pub access: String,
}

#[derive(Clone, Message)]
#[prost(skip_debug)]
pub struct Welcome {
    #[prost(string, tag = "1")]
    pub code: String,
    #[prost(uint32, tag = "2")]
    pub seat: u32,
    #[prost(uint32, tag = "3")]
    pub epoch: u32,
    #[prost(string, tag = "4")]
    pub resume: String,
    #[prost(uint32, tag = "5")]
    pub mask: u32,
    #[prost(uint32, tag = "6")]
    pub reserved_mask: u32,
}

impl Welcome {
    pub fn frame(&self) -> Bytes {
        let mut buf = BytesMut::with_capacity(self.encoded_len() + 1);
        buf.put_u8(0);
        self.encode(&mut buf).expect("growable protobuf buffer");
        buf.freeze()
    }
}

/// Return a bit mask of intended seats. The WS length supplies the body length.
/// Sequence numbers and the rest of the payload belong to the game.
pub fn recipients(
    frame: &[u8],
    seat: usize,
    epoch: u32,
    capacity: usize,
) -> Result<u32, &'static str> {
    if !(13..=16_384).contains(&frame.len()) {
        return Err("BAD_LENGTH");
    }
    if frame[3] != 0 || usize::from(frame[1]) != seat {
        return Err("BAD_HEADER");
    }
    if frame[4..8] != epoch.to_le_bytes() {
        return Err("STALE_EPOCH");
    }
    match (seat, frame[0], usize::from(frame[2])) {
        (1.., 1, 0) => Ok(1),
        (0, 2 | 3, 255) => Ok((1 << capacity) - 2),
        (0, 2 | 3, to) if to > 0 && to < capacity => Ok(1 << to),
        _ => Err("BAD_ROUTE"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protobuf_fields_and_default_host_seat_are_wire_compatible() {
        let req =
            Hello::decode(&b"\x0a\x07peerlab\x10\x01\x1a\x06123456\x22\x01x\x2a\x01y"[..]).unwrap();
        assert_eq!(req.game, "peerlab");
        assert_eq!(req.version, 1);
        assert_eq!(req.code, "123456");
        assert_eq!(req.resume, "x");
        assert_eq!(req.access, "y");
        let reply = Welcome {
            code: req.code,
            seat: 0,
            epoch: 1,
            resume: req.resume,
            mask: 3,
            reserved_mask: 3,
        };
        assert_eq!(
            &reply.frame()[..],
            b"\x00\x0a\x06123456\x18\x01\x22\x01x\x28\x03\x30\x03"
        );
    }

    #[test]
    fn v1_vector_and_rejected_malformed_frames() {
        let mut msg = [1, 1, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0xaa];
        assert_eq!(recipients(&msg, 1, 1, 4), Ok(1));
        for len in 0..13 {
            assert_eq!(recipients(&msg[..len], 1, 1, 4), Err("BAD_LENGTH"));
        }
        assert_eq!(recipients(&[0; 16_385], 1, 1, 4), Err("BAD_LENGTH"));
        assert_eq!(recipients(&msg, 2, 1, 4), Err("BAD_HEADER"));
        assert_eq!(recipients(&msg, 1, 2, 4), Err("STALE_EPOCH"));
        msg[2] = 2;
        assert_eq!(recipients(&msg, 1, 1, 4), Err("BAD_ROUTE"));
        msg[3] = 1;
        assert_eq!(recipients(&msg, 1, 1, 4), Err("BAD_HEADER"));
    }

    #[test]
    fn routes_depend_on_seat_and_capacity() {
        let mut msg = [2, 0, 255, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1];
        assert_eq!(recipients(&msg, 0, 1, 2), Ok(2));
        assert_eq!(recipients(&msg, 0, 1, 4), Ok(14));
        msg[0] = 3;
        msg[2] = 3;
        assert_eq!(recipients(&msg, 0, 1, 2), Err("BAD_ROUTE"));
        assert_eq!(recipients(&msg, 0, 1, 4), Ok(8));
        msg[0] = 1;
        assert_eq!(recipients(&msg, 0, 1, 4), Err("BAD_ROUTE"));
        msg[0] = 3;
        msg[1] = 1;
        assert_eq!(recipients(&msg, 1, 1, 4), Err("BAD_ROUTE"));
    }
}
