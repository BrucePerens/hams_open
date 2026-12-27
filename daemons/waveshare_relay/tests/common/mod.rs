// SPDX-License-Identifier: AGPL-3.0-or-later
//! A fake 30CH board: a real TCP server on 127.0.0.1 that keeps 30 relay states and answers the requests of the
//! development protocol in RTU-over-TCP or Modbus TCP framing, so the library and binary run their production
//! network path against it.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

use waveshare_relay::{crc16, Mode};

/// How the fake misbehaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    None,
    /// Answer every request with this Modbus exception code.
    Exception(u8),
    /// Corrupt the CRC of RTU replies.
    BadCrc,
    /// Never answer.
    Silent,
    /// Answer correctly except for one thing.
    Tamper(Tamper),
}

/// What a misbehaving board gets wrong in an otherwise good reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tamper {
    /// The unit id (RTU address byte, MBAP unit byte) is not the one asked.
    WrongUnit,
    /// The MBAP transaction id is not the request's (Modbus TCP only).
    WrongTransaction,
    /// The MBAP protocol id is not zero (Modbus TCP only).
    ProtocolId,
    /// A write is echoed with its last byte changed.
    EchoDiffers,
    /// The reply carries the next function code.
    NextFunction,
    /// A read reply's byte-count byte is one short while the frame length is unchanged (Modbus TCP only).
    CountByte,
    /// A read reply is one data byte short while its byte-count byte is unchanged (Modbus TCP only).
    ShortData,
}

#[derive(Default)]
pub struct State {
    pub relays: [bool; 30],
    /// Request PDUs received, in order.
    pub requests: Vec<Vec<u8>>,
}

pub struct FakeBoard {
    pub port: u16,
    pub state: Arc<Mutex<State>>,
}

impl FakeBoard {
    pub fn start(mode: Mode, fault: Fault) -> FakeBoard {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = shared.clone();
                thread::spawn(move || serve(stream, mode, fault, shared));
            }
        });
        FakeBoard { port, state }
    }

    pub fn relays(&self) -> [bool; 30] {
        self.state.lock().unwrap().relays
    }

    pub fn set_relays(&self, on: &[usize]) {
        let mut s = self.state.lock().unwrap();
        for ch in on {
            s.relays[ch - 1] = true;
        }
    }

    pub fn requests(&self) -> Vec<Vec<u8>> {
        self.state.lock().unwrap().requests.clone()
    }
}

fn serve(mut stream: TcpStream, mode: Mode, fault: Fault, state: Arc<Mutex<State>>) {
    loop {
        let (unit, txn, request) = match mode {
            Mode::Rtu => {
                // Every request this tool sends (functions 0x01, 0x03, 0x05) is 8 bytes in RTU.
                let mut buf = [0u8; 8];
                if stream.read_exact(&mut buf).is_err() {
                    return;
                }
                assert_eq!(
                    crc16(&buf[..6]).to_le_bytes(),
                    [buf[6], buf[7]],
                    "request CRC"
                );
                (buf[0], 0, buf[1..6].to_vec())
            }
            Mode::Tcp => {
                let mut head = [0u8; 7];
                if stream.read_exact(&mut head).is_err() {
                    return;
                }
                let len = usize::from(u16::from_be_bytes([head[4], head[5]]));
                let mut body = vec![0u8; len - 1];
                if stream.read_exact(&mut body).is_err() {
                    return;
                }
                (head[6], u16::from_be_bytes([head[0], head[1]]), body)
            }
        };
        let reply = {
            let mut s = state.lock().unwrap();
            s.requests.push(request.clone());
            match fault {
                Fault::Silent => continue,
                Fault::Exception(code) => vec![request[0] | 0x80, code],
                _ => answer(&mut s.relays, &request),
            }
        };
        let mut reply = reply;
        let mut unit = unit;
        let mut txn = txn;
        let mut protocol = [0u8, 0];
        if let Fault::Tamper(t) = fault {
            match t {
                Tamper::WrongUnit => unit = unit.wrapping_add(1),
                Tamper::WrongTransaction => txn = txn.wrapping_add(1),
                Tamper::ProtocolId => protocol = [0, 1],
                Tamper::EchoDiffers => {
                    let last = reply.len() - 1;
                    reply[last] ^= 1;
                }
                Tamper::NextFunction => reply[0] += 1,
                Tamper::CountByte => reply[1] -= 1,
                Tamper::ShortData => {
                    reply.pop();
                }
            }
        }
        let mut out = Vec::new();
        match mode {
            Mode::Rtu => {
                out.push(unit);
                out.extend_from_slice(&reply);
                let mut crc = crc16(&out);
                if fault == Fault::BadCrc {
                    crc ^= 1;
                }
                out.extend_from_slice(&crc.to_le_bytes());
            }
            Mode::Tcp => {
                out.extend_from_slice(&txn.to_be_bytes());
                out.extend_from_slice(&protocol);
                out.extend_from_slice(&u16::try_from(reply.len() + 1).unwrap().to_be_bytes());
                out.push(unit);
                out.extend_from_slice(&reply);
            }
        }
        if stream.write_all(&out).is_err() {
            return;
        }
    }
}

fn answer(relays: &mut [bool; 30], request: &[u8]) -> Vec<u8> {
    let function = request[0];
    let a = usize::from(u16::from_be_bytes([request[1], request[2]]));
    let b = u16::from_be_bytes([request[3], request[4]]);
    let apply = |old: bool| match b {
        0xFF00 => Some(true),
        0x0000 => Some(false),
        0x5500 => Some(!old),
        _ => None,
    };
    match function {
        0x01 => {
            let count = usize::from(b);
            if a + count > 30 {
                return vec![0x81, 2];
            }
            let mut bytes = vec![0u8; count.div_ceil(8)];
            for i in 0..count {
                if relays[a + i] {
                    bytes[i / 8] |= 1 << (i % 8);
                }
            }
            let mut out = vec![0x01, u8::try_from(bytes.len()).unwrap()];
            out.extend_from_slice(&bytes);
            out
        }
        0x03 if a == 0x8000 => vec![0x03, 2, 0x00, 0xC8],
        0x05 if a < 30 => match apply(relays[a]) {
            Some(v) => {
                relays[a] = v;
                request.to_vec()
            }
            None => vec![0x85, 3],
        },
        0x05 if a == 0xFF => {
            for r in relays.iter_mut() {
                match apply(*r) {
                    Some(v) => *r = v,
                    None => return vec![0x85, 3],
                }
            }
            request.to_vec()
        }
        // Flash on/off: the fake shows the state at the start of the interval.
        0x05 if (0x200..0x21E).contains(&a) => {
            relays[a - 0x200] = true;
            request.to_vec()
        }
        0x05 if (0x400..0x41E).contains(&a) => {
            relays[a - 0x400] = false;
            request.to_vec()
        }
        0x05 => vec![0x85, 2],
        _ => vec![function | 0x80, 1],
    }
}
