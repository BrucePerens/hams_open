//! A minimal nfnetlink_queue client over a raw netlink socket (no libnetfilter_queue), so a static musl build runs anywhere.
#![allow(unsafe_code)]
use std::io;

const NETLINK_NETFILTER: i32 = 12;
const SUBSYS_QUEUE: u16 = 3;
const MSG_PACKET: u16 = 0;
const MSG_VERDICT: u16 = 1;
const MSG_CONFIG: u16 = 2;
const NLM_F_REQUEST: u16 = 1;
const NLM_F_ACK: u16 = 4;
const NLMSG_ERROR: u16 = 2;
const CFG_CMD: u16 = 1;
const CFG_PARAMS: u16 = 2;
const CFG_MAXLEN: u16 = 3;
const A_PACKET_HDR: u16 = 1;
const A_VERDICT_HDR: u16 = 2;
const A_MARK: u16 = 3;
const A_PAYLOAD: u16 = 10;
/// Verdict values: NF_DROP and NF_ACCEPT.
const NF_DROP: u32 = 0;
const NF_ACCEPT: u32 = 1;

// [@ANCHOR: hams_flow_inspect_queued]
/// One queued packet.
#[derive(Debug)]
pub struct Queued<'a> {
    /// The id to answer with.
    pub id: u32,
    /// The packet's mark when queued (0 if none).
    pub mark: u32,
    /// The IP packet.
    pub ip: &'a [u8],
}

// [@ANCHOR: hams_flow_inspect_queue]
/// A bound queue.
pub struct Queue {
    fd: i32,
    num: u16,
}

// [@ANCHOR: hams_flow_inspect_nl_attr]
fn attr(out: &mut Vec<u8>, kind: u16, data: &[u8]) {
    out.extend_from_slice(&((data.len() + 4) as u16).to_ne_bytes());
    out.extend_from_slice(&kind.to_ne_bytes());
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

// [@ANCHOR: hams_flow_inspect_nl_message]
/// A netlink message: header, nfgenmsg (family 0, version 0, queue number), then the attributes.
fn message(kind: u16, flags: u16, num: u16, attrs: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(20 + attrs.len());
    m.extend_from_slice(&((20 + attrs.len()) as u32).to_ne_bytes());
    m.extend_from_slice(&((SUBSYS_QUEUE << 8) | kind).to_ne_bytes());
    m.extend_from_slice(&flags.to_ne_bytes());
    m.extend_from_slice(&[0; 8]); // sequence, port id
    m.extend_from_slice(&[0, 0]);
    m.extend_from_slice(&num.to_be_bytes());
    m.extend_from_slice(attrs);
    m
}

impl Queue {
    // [@ANCHOR: hams_flow_inspect_queue_open]
    /// Open and bind queue `num`, copying whole packets. Without a listener the kernel drops queued packets (fail closed).
    pub fn open(num: u16) -> io::Result<Queue> {
        // SAFETY: plain libc socket calls with checked results; the structs are fully initialised.
        let fd = unsafe {
            libc::socket(
                libc::AF_NETLINK,
                libc::SOCK_RAW | libc::SOCK_CLOEXEC,
                NETLINK_NETFILTER,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let q = Queue { fd, num };
        let mut sa: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
        sa.nl_family = libc::AF_NETLINK as u16;
        let r = unsafe {
            libc::bind(
                fd,
                (&sa as *const libc::sockaddr_nl).cast(),
                std::mem::size_of::<libc::sockaddr_nl>() as u32,
            )
        };
        if r < 0 {
            return Err(io::Error::last_os_error());
        }
        let tv = libc::timeval {
            tv_sec: 1,
            tv_usec: 0,
        };
        let r = unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_RCVTIMEO,
                (&tv as *const libc::timeval).cast(),
                std::mem::size_of::<libc::timeval>() as u32,
            )
        };
        if r < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut a = Vec::new();
        attr(&mut a, CFG_CMD, &[1, 0, 0, 0]); // bind
        q.config(&a)?;
        let mut a = Vec::new();
        let mut params = 0xffff_u32.to_be_bytes().to_vec();
        params.push(2); // copy the whole packet
        attr(&mut a, CFG_PARAMS, &params);
        q.config(&a)?;
        let mut a = Vec::new();
        attr(&mut a, CFG_MAXLEN, &4096_u32.to_be_bytes());
        q.config(&a)?;
        Ok(q)
    }

    // [@ANCHOR: hams_flow_inspect_queue_config]
    /// Send a config message and read its acknowledgement; an error is returned as the OS error.
    fn config(&self, attrs: &[u8]) -> io::Result<()> {
        self.send(&message(
            MSG_CONFIG,
            NLM_F_REQUEST | NLM_F_ACK,
            self.num,
            attrs,
        ))?;
        let mut buf = [0u8; 256];
        let n = self.recv(&mut buf)?;
        if n >= 20 && u16::from_ne_bytes([buf[4], buf[5]]) == NLMSG_ERROR {
            let e = i32::from_ne_bytes([buf[16], buf[17], buf[18], buf[19]]);
            if e != 0 {
                return Err(io::Error::from_raw_os_error(-e));
            }
        }
        Ok(())
    }

    // [@ANCHOR: hams_flow_inspect_queue_send]
    fn send(&self, m: &[u8]) -> io::Result<()> {
        // SAFETY: m is a valid buffer of its length.
        let r = unsafe { libc::send(self.fd, m.as_ptr().cast(), m.len(), 0) };
        if r < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    // [@ANCHOR: hams_flow_inspect_queue_recv]
    /// Wait up to one second for netlink data; `Ok(0)` means the wait timed out.
    pub fn recv(&self, buf: &mut [u8]) -> io::Result<usize> {
        // SAFETY: buf is a valid writable buffer of its length.
        let r = unsafe { libc::recv(self.fd, buf.as_mut_ptr().cast(), buf.len(), 0) };
        if r < 0 {
            let e = io::Error::last_os_error();
            return match e.raw_os_error() {
                Some(libc::EAGAIN) | Some(libc::EINTR) | Some(libc::ENOBUFS) => Ok(0),
                _ => Err(e),
            };
        }
        Ok(r as usize)
    }

    // [@ANCHOR: hams_flow_inspect_queue_verdict]
    /// Answer a packet: accept (with the pass bit set in its mark, if `mark` is given) or drop.
    pub fn verdict(&self, id: u32, accept: bool, mark: Option<u32>) -> io::Result<()> {
        let mut hdr = (if accept { NF_ACCEPT } else { NF_DROP })
            .to_be_bytes()
            .to_vec();
        hdr.extend_from_slice(&id.to_be_bytes());
        let mut a = Vec::new();
        attr(&mut a, A_VERDICT_HDR, &hdr);
        if let Some(m) = mark {
            attr(&mut a, A_MARK, &m.to_be_bytes());
        }
        self.send(&message(MSG_VERDICT, NLM_F_REQUEST, self.num, &a))
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        // SAFETY: fd is ours and closed once.
        unsafe { libc::close(self.fd) };
    }
}

// [@ANCHOR: hams_flow_inspect_parse_queued]
/// The queued packets in one netlink datagram.
pub fn parse_queued(buf: &[u8]) -> Vec<Queued<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 20 <= buf.len() {
        let len = u32::from_ne_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]]) as usize;
        let kind = u16::from_ne_bytes([buf[at + 4], buf[at + 5]]);
        if len < 20 || at + len > buf.len() {
            break;
        }
        if kind == (SUBSYS_QUEUE << 8) | MSG_PACKET {
            let (mut id, mut mark, mut ip) = (None, 0, None);
            let mut a = at + 20;
            while a + 4 <= at + len {
                let alen = usize::from(u16::from_ne_bytes([buf[a], buf[a + 1]]));
                let akind = u16::from_ne_bytes([buf[a + 2], buf[a + 3]]) & 0x3fff;
                if alen < 4 || a + alen > at + len {
                    break;
                }
                let d = &buf[a + 4..a + alen];
                match akind {
                    A_PACKET_HDR if d.len() >= 4 => {
                        id = Some(u32::from_be_bytes([d[0], d[1], d[2], d[3]]))
                    }
                    A_MARK if d.len() >= 4 => mark = u32::from_be_bytes([d[0], d[1], d[2], d[3]]),
                    A_PAYLOAD => ip = Some(d),
                    _ => {}
                }
                a += (alen + 3) & !3;
            }
            if let (Some(id), Some(ip)) = (id, ip) {
                out.push(Queued { id, mark, ip });
            }
        }
        at += (len + 3) & !3;
    }
    out
}
