//! Readers for the first bytes of a flow. Each takes the bytes seen so far in one direction and says whether
//! they are already valid, already wrong, or a valid start of something longer (`More`).

/// The RFC 9150 integrity-only TLS 1.3 suites: TLS_SHA256_SHA256 and TLS_SHA384_SHA384.
pub const TLS_SUITES: [u16; 2] = [0xC0B4, 0xC0B5];

// [@ANCHOR: hams_flow_inspect_check]
/// What the bytes so far say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// A valid start; more bytes are needed to decide.
    More,
    /// Decided: the start is acceptable.
    Ok,
    /// Decided: refused, for this reason.
    Bad(&'static str),
}

// [@ANCHOR: hams_flow_inspect_cursor]
/// A cursor over the bytes seen so far; every read says `More` when the bytes are not there yet.
struct Cur<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Cur<'a> {
    // [@ANCHOR: hams_flow_inspect_cursor_take]
    fn take(&mut self, n: usize) -> Result<&'a [u8], Check> {
        let end = self.at + n;
        if end > self.b.len() {
            return Err(Check::More);
        }
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<usize, Check> {
        Ok(usize::from(self.take(1)?[0]))
    }
    fn u16(&mut self) -> Result<usize, Check> {
        let s = self.take(2)?;
        Ok(usize::from(u16::from_be_bytes([s[0], s[1]])))
    }
    fn u32(&mut self) -> Result<usize, Check> {
        let s = self.take(4)?;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize)
    }
}

// [@ANCHOR: hams_flow_inspect_tls_header]
/// The TLS record and handshake header: returns a cursor at the start of the handshake body.
fn tls_header(b: &[u8], want: u8) -> Result<Cur<'_>, Check> {
    let mut c = Cur { b, at: 0 };
    if c.u8()? != 0x16 {
        return Err(Check::Bad("not a TLS handshake record"));
    }
    let v = c.take(2)?;
    if v[0] != 3 || v[1] > 4 {
        return Err(Check::Bad("not a TLS record version"));
    }
    let _record_len = c.u16()?;
    if c.u8()? != usize::from(want) {
        return Err(Check::Bad("unexpected TLS handshake type"));
    }
    c.take(3)?; // handshake length
    c.take(2 + 32)?; // legacy_version, random
    let sid = c.u8()?;
    c.take(sid)?;
    Ok(c)
}

// [@ANCHOR: hams_flow_inspect_client_hello]
/// A ClientHello must offer only the RFC 9150 suites.
pub fn client_hello(b: &[u8]) -> Check {
    let mut c = match tls_header(b, 1) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let n = match c.u16() {
        Ok(n) => n,
        Err(r) => return r,
    };
    if n == 0 || !n.is_multiple_of(2) {
        return Check::Bad("bad cipher suite list length");
    }
    let list = match c.take(n) {
        Ok(l) => l,
        Err(r) => return r,
    };
    for s in list.chunks(2) {
        if !TLS_SUITES.contains(&u16::from_be_bytes([s[0], s[1]])) {
            return Check::Bad("ClientHello offers a suite that is not RFC 9150");
        }
    }
    Check::Ok
}

// [@ANCHOR: hams_flow_inspect_server_hello]
/// A ServerHello (or HelloRetryRequest) must select an RFC 9150 suite.
pub fn server_hello(b: &[u8]) -> Check {
    let mut c = match tls_header(b, 2) {
        Ok(c) => c,
        Err(r) => return r,
    };
    match c.take(2) {
        Ok(s) if TLS_SUITES.contains(&u16::from_be_bytes([s[0], s[1]])) => Check::Ok,
        Ok(_) => Check::Bad("ServerHello selects a suite that is not RFC 9150"),
        Err(r) => r,
    }
}

// [@ANCHOR: hams_flow_inspect_only_none]
/// One SSH name-list must be exactly "none".
fn only_none(c: &mut Cur<'_>) -> Result<(), Check> {
    let n = c.u32()?;
    if n != 4 {
        return Err(Check::Bad("ssh cipher list is not exactly none"));
    }
    if c.take(4)? != b"none" {
        return Err(Check::Bad("ssh cipher list is not exactly none"));
    }
    Ok(())
}

// [@ANCHOR: hams_flow_inspect_skip_list]
fn skip_list(c: &mut Cur<'_>) -> Result<(), Check> {
    let n = c.u32()?;
    if n > 4096 {
        return Err(Check::Bad("ssh name-list too long"));
    }
    c.take(n)?;
    Ok(())
}

// [@ANCHOR: hams_flow_inspect_ssh_kexinit]
/// The banner `SSH-2.0-...` and then the KEXINIT, whose two cipher lists must each be exactly "none".
pub fn ssh_kexinit(b: &[u8]) -> Check {
    const BANNER: &[u8] = b"SSH-2.0-";
    let head = &b[..b.len().min(BANNER.len())];
    if head != &BANNER[..head.len()] {
        return Check::Bad("not an ssh banner");
    }
    let Some(nl) = b.iter().position(|&x| x == b'\n') else {
        return if b.len() > 255 {
            Check::Bad("ssh banner too long")
        } else {
            Check::More
        };
    };
    let mut c = Cur { b, at: nl + 1 };
    let r = (|| -> Result<(), Check> {
        let len = c.u32()?;
        if !(22..=35000).contains(&len) {
            return Err(Check::Bad("bad ssh packet length"));
        }
        c.u8()?; // padding length
        if c.u8()? != 20 {
            return Err(Check::Bad("first ssh packet is not KEXINIT"));
        }
        c.take(16)?; // cookie
        skip_list(&mut c)?; // kex algorithms
        skip_list(&mut c)?; // host key algorithms
        only_none(&mut c)?; // client to server
        only_none(&mut c)?; // server to client
        Ok(())
    })();
    match r {
        Ok(()) => Check::Ok,
        Err(r) => r,
    }
}

// [@ANCHOR: hams_flow_inspect_plain_start]
/// Plain HTTP must not begin with a TLS record or an ssh banner, and must not be a CONNECT request.
pub fn plain_start(b: &[u8]) -> Check {
    const BANNER: &[u8] = b"SSH-";
    const CONNECT: &[u8] = b"CONNECT ";
    if b.is_empty() {
        return Check::More;
    }
    let pre = |p: &[u8]| -> Option<bool> {
        let n = b.len().min(p.len());
        (b[..n] == p[..n]).then_some(b.len() >= p.len())
    };
    if pre(BANNER) == Some(true) {
        return Check::Bad("ssh banner on a plain port");
    }
    if pre(CONNECT) == Some(true) {
        return Check::Bad("HTTP CONNECT");
    }
    let tls = (0x14..=0x17).contains(&b[0]);
    if tls && b.len() >= 3 && b[1] == 3 && b[2] <= 4 {
        return Check::Bad("TLS record on a plain port");
    }
    let maybe_tls = tls && (b.len() == 1 || (b[1] == 3 && b.len() == 2));
    if maybe_tls || pre(BANNER) == Some(false) || pre(CONNECT) == Some(false) {
        Check::More
    } else {
        Check::Ok
    }
}

// [@ANCHOR: hams_flow_inspect_dns]
/// A DNS datagram: a well-formed query header (opcode 0, one question) that is not an ssh banner.
pub fn dns(b: &[u8]) -> Check {
    if b.len() < 12 {
        return Check::Bad("short DNS datagram");
    }
    if b.starts_with(b"SSH-") {
        return Check::Bad("ssh banner on DNS");
    }
    if (b[2] >> 3) & 0xf != 0 || u16::from_be_bytes([b[4], b[5]]) != 1 {
        return Check::Bad("not a DNS query header");
    }
    Check::Ok
}
