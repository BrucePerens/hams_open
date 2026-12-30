//! The Linux socket calls: a packet socket on a radio interface and a TCP connection held to the uplink interface.
#![allow(unsafe_code)]
use std::cell::Cell;
use std::ffi::CString;
use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

// [@ANCHOR: hams_rf_tap_check]
fn check(r: libc::c_int) -> io::Result<libc::c_int> {
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(r)
    }
}

fn socket(domain: i32, kind: i32, protocol: i32) -> io::Result<OwnedFd> {
    // SAFETY: socket() takes no pointers.
    let fd = check(unsafe { libc::socket(domain, kind | libc::SOCK_CLOEXEC, protocol) })?;
    // SAFETY: fd was just returned by socket() and nothing else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn set<T>(fd: &OwnedFd, level: i32, name: i32, value: &T) -> io::Result<()> {
    // SAFETY: the pointer and the length describe `value`, which lives across the call.
    check(unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            level,
            name,
            std::ptr::from_ref(value).cast(),
            size_of::<T>() as libc::socklen_t,
        )
    })
    .map(drop)
}

// [@ANCHOR: hams_rf_tap_struct_capture]
/// A packet socket that gets a copy of what an interface receives and sends. It only reads: when it falls behind, the
/// kernel drops copies and the radio traffic itself is not held up.
pub struct Capture {
    fd: OwnedFd,
    lost: Cell<u64>,
}

impl Capture {
    /// Opens the interface `name`, seeing packets from their IP header on (SOCK_DGRAM removes the link header).
    // [@ANCHOR: hams_rf_tap_open]
    pub fn open(name: &str) -> io::Result<Capture> {
        let c = CString::new(name)?;
        // SAFETY: c is a NUL-terminated string.
        let index = unsafe { libc::if_nametoindex(c.as_ptr()) };
        if index == 0 {
            return Err(io::Error::last_os_error());
        }
        // Protocol 0 until bound, so nothing from other interfaces is queued.
        let fd = socket(libc::AF_PACKET, libc::SOCK_DGRAM, 0)?;
        // SAFETY: sockaddr_ll is plain data; all zeroes is valid.
        let mut addr: libc::sockaddr_ll = unsafe { std::mem::zeroed() };
        addr.sll_family = libc::AF_PACKET as u16;
        addr.sll_protocol = (libc::ETH_P_ALL as u16).to_be();
        addr.sll_ifindex = index as i32;
        // SAFETY: addr is a sockaddr_ll of the stated length.
        check(unsafe {
            libc::bind(
                fd.as_raw_fd(),
                std::ptr::from_ref(&addr).cast(),
                size_of::<libc::sockaddr_ll>() as libc::socklen_t,
            )
        })?;
        Ok(Capture {
            fd,
            lost: Cell::new(0),
        })
    }

    /// The next frame: its length in `buf` and whether this node sent it, or None when it is not IP.
    // [@ANCHOR: hams_rf_tap_recv]
    pub fn recv(&self, buf: &mut [u8]) -> io::Result<Option<(usize, bool)>> {
        // SAFETY: sockaddr_ll is plain data; all zeroes is valid.
        let mut addr: libc::sockaddr_ll = unsafe { std::mem::zeroed() };
        let mut len = size_of::<libc::sockaddr_ll>() as libc::socklen_t;
        // SAFETY: buf and addr are valid for the lengths passed.
        let n = unsafe {
            libc::recvfrom(
                self.fd.as_raw_fd(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
                std::ptr::from_mut(&mut addr).cast(),
                &mut len,
            )
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        let protocol = i32::from(u16::from_be(addr.sll_protocol));
        let ip = protocol == libc::ETH_P_IP || protocol == libc::ETH_P_IPV6;
        Ok(ip.then_some((n as usize, addr.sll_pkttype == libc::PACKET_OUTGOING)))
    }

    /// Copies the kernel has dropped since the last call that returned a number above zero was counted.
    // [@ANCHOR: hams_rf_tap_lost]
    pub fn lost(&self) -> u64 {
        // SAFETY: tpacket_stats is plain data; all zeroes is valid.
        let mut stats: libc::tpacket_stats = unsafe { std::mem::zeroed() };
        let mut len = size_of::<libc::tpacket_stats>() as libc::socklen_t;
        // SAFETY: stats and len are valid for the call. Reading resets the kernel's counters.
        let r = unsafe {
            libc::getsockopt(
                self.fd.as_raw_fd(),
                libc::SOL_PACKET,
                libc::PACKET_STATISTICS,
                std::ptr::from_mut(&mut stats).cast(),
                &mut len,
            )
        };
        let new = if r == 0 { u64::from(stats.tp_drops) } else { 0 };
        self.lost.set(self.lost.get() + new);
        self.lost.replace(0)
    }
}

// [@ANCHOR: hams_rf_tap_connect_one]
fn connect_one(addr: SocketAddr, uplink: &str) -> io::Result<TcpStream> {
    let domain = if addr.is_ipv4() {
        libc::AF_INET
    } else {
        libc::AF_INET6
    };
    let fd = socket(domain, libc::SOCK_STREAM, 0)?;
    // Held to the uplink: with the wired link gone, nothing is routed over the radio instead.
    let name = CString::new(uplink)?;
    // SAFETY: the pointer and length describe the interface name, which lives across the call.
    check(unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            name.as_ptr().cast(),
            name.as_bytes().len() as libc::socklen_t,
        )
    })?;
    // Also bounds connect() on Linux.
    let timeout = libc::timeval {
        tv_sec: 10,
        tv_usec: 0,
    };
    set(&fd, libc::SOL_SOCKET, libc::SO_SNDTIMEO, &timeout)?;
    set(&fd, libc::SOL_SOCKET, libc::SO_RCVTIMEO, &timeout)?;
    let (family, port) = (domain as libc::sa_family_t, addr.port().to_be());
    let r = match addr {
        SocketAddr::V4(a) => {
            // SAFETY: sockaddr_in is plain data; all zeroes is valid.
            let mut s: libc::sockaddr_in = unsafe { std::mem::zeroed() };
            s.sin_family = family;
            s.sin_port = port;
            s.sin_addr.s_addr = u32::from_ne_bytes(a.ip().octets());
            // SAFETY: s is a sockaddr_in of the stated length.
            unsafe {
                libc::connect(
                    fd.as_raw_fd(),
                    std::ptr::from_ref(&s).cast(),
                    size_of::<libc::sockaddr_in>() as libc::socklen_t,
                )
            }
        }
        SocketAddr::V6(a) => {
            // SAFETY: sockaddr_in6 is plain data; all zeroes is valid.
            let mut s: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
            s.sin6_family = family;
            s.sin6_port = port;
            s.sin6_addr.s6_addr = a.ip().octets();
            s.sin6_scope_id = a.scope_id();
            // SAFETY: s is a sockaddr_in6 of the stated length.
            unsafe {
                libc::connect(
                    fd.as_raw_fd(),
                    std::ptr::from_ref(&s).cast(),
                    size_of::<libc::sockaddr_in6>() as libc::socklen_t,
                )
            }
        }
    };
    check(r)?;
    Ok(TcpStream::from(fd))
}

/// Connects to `HOST:PORT` through the interface `uplink` only.
// [@ANCHOR: hams_rf_tap_connect]
pub fn connect(collector: &str, uplink: &str) -> io::Result<TcpStream> {
    let mut last = io::Error::other("the name has no address");
    for addr in collector.to_socket_addrs()? {
        match connect_one(addr, uplink) {
            Ok(s) => return Ok(s),
            Err(e) => last = e,
        }
    }
    Err(last)
}
