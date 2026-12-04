//! Minimal DNS wire codec (RFC 1035, RFC 6891) for a stub answerer.
//!
//! Why hand-written (evidence, see the crate docs): `simple-dns` 0.13 rejects questions with an
//! unknown QTYPE or QCLASS at parse time (`TryFrom<u16> for QTYPE/QCLASS` errors), which would
//! turn a legitimate query for e.g. type 65 (HTTPS) or an unassigned class into FORMERR instead
//! of a proper NODATA/NOTIMP/REFUSED; it also reinterprets the top bit of QCLASS (mDNS).
//! `hickory-proto` 0.26 is correct but pulls a large dependency tree (new `rand`, `url`, `idna`,
//! `ipnet`, ...) for what is a 12-byte header plus one question. The subset needed here is small
//! and fully specified, so it is implemented directly, `#![forbid(unsafe_code)]`, and
//! cross-checked in tests against `simple-dns` as an independent parser/oracle.
//!
//! Everything here is total: no function panics on any input (slice access is bounds-checked
//! through [`Cursor`]); property tests feed arbitrary bytes.

pub const HEADER_LEN: usize = 12;
/// Largest message we accept at all (a 64 KiB TCP frame is the protocol maximum; no sane query
/// is anywhere near this).
pub const MAX_QUERY_LEN: usize = 4096;
/// Largest UDP payload we ever send, regardless of what the client advertises (DNS flag day 2020).
pub const MAX_UDP_PAYLOAD: usize = 1232;
/// Classic UDP limit without EDNS0.
pub const CLASSIC_UDP_PAYLOAD: usize = 512;
/// Per-section record count we are willing to walk in a query (a real query has 0-2).
const MAX_RR_PER_SECTION: u16 = 16;

pub const TYPE_A: u16 = 1;
pub const TYPE_PTR: u16 = 12;
pub const TYPE_SOA: u16 = 6;
pub const TYPE_AAAA: u16 = 28;
pub const TYPE_OPT: u16 = 41;
pub const CLASS_IN: u16 = 1;

pub const RCODE_NOERROR: u16 = 0;
pub const RCODE_FORMERR: u16 = 1;
pub const RCODE_SERVFAIL: u16 = 2;
pub const RCODE_NXDOMAIN: u16 = 3;
pub const RCODE_NOTIMP: u16 = 4;
pub const RCODE_REFUSED: u16 = 5;
pub const RCODE_BADVERS: u16 = 16;

const FLAG_QR: u16 = 0x8000;
const FLAG_TC: u16 = 0x0200;
const FLAG_RD: u16 = 0x0100;
const FLAG_RA: u16 = 0x0080;

/// Why a datagram could not be turned into a [`Query`].
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Reject {
    /// Fewer than 12 bytes or over [`MAX_QUERY_LEN`]: not DNS. No reply (nothing to echo the id of).
    Garbage,
    /// QR=1: someone sent us a response. Never answer responses (reflection/loop protection).
    IsResponse,
    /// Valid header but not a query we support: reply with this RCODE, header only.
    /// `id`, `opcode`, `rd` come from the header.
    Error {
        id: u16,
        opcode: u8,
        rd: bool,
        rcode: u16,
    },
}

/// EDNS0 data of the query (RFC 6891). Options are ignored (we do not forward, cache by client
/// subnet, pad, or use cookies); `flags` carries DO but is only exposed, never echoed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edns {
    pub udp_size: u16,
    pub ext_rcode: u8,
    pub version: u8,
    pub flags: u16,
}

/// A validated single-question standard query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub id: u16,
    pub rd: bool,
    pub cd: bool,
    /// Question name in wire format (labels + terminating zero), exactly as received
    /// (case preserved: it is echoed back verbatim, which keeps 0x20 randomisation working).
    pub qname_wire: Vec<u8>,
    pub qtype: u16,
    pub qclass: u16,
    pub edns: Option<Edns>,
}

impl Query {
    /// The question name as a dotted ASCII string without the trailing dot, lower-cased, or
    /// `None` if any label contains a byte outside letters, digits, `-` and `_`
    /// (the caller treats that as "not a resolvable host name").
    pub fn qname_ascii(&self) -> Option<String> {
        let mut out = String::new();
        let mut i = 0;
        while let Some(&len) = self.qname_wire.get(i) {
            if len == 0 {
                break;
            }
            let label = self.qname_wire.get(i + 1..i + 1 + len as usize)?;
            if !label
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
            {
                return None;
            }
            if !out.is_empty() {
                out.push('.');
            }
            out.extend(label.iter().map(|b| b.to_ascii_lowercase() as char));
            i += 1 + len as usize;
        }
        Some(out)
    }
    /// True for the root name (`.`).
    pub fn is_root(&self) -> bool {
        self.qname_wire.first() == Some(&0)
    }
}

struct Cursor<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.p..self.p.checked_add(n)?)?;
        self.p += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_be_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
}

/// Parse the question name: uncompressed labels only (a compression pointer in the sole
/// question of a query has nothing to point at). Returns the wire bytes incl. the final zero.
fn question_name(c: &mut Cursor<'_>) -> Option<Vec<u8>> {
    let start = c.p;
    loop {
        let len = c.u8()?;
        match len {
            0 => break,
            1..=63 => {
                c.take(len as usize)?;
            }
            _ => return None, // pointer (0xC0..) or reserved label type (0x40/0x80)
        }
        if c.p - start > 255 {
            return None;
        }
    }
    if c.p - start > 255 {
        return None;
    }
    Some(c.b[start..c.p].to_vec())
}

/// Skip an owner name inside a resource record: labels, optionally ending in a pointer.
fn skip_name(c: &mut Cursor<'_>) -> Option<()> {
    let start = c.p;
    loop {
        let len = c.u8()?;
        match len {
            0 => return Some(()),
            1..=63 => {
                c.take(len as usize)?;
            }
            0xC0..=0xFF => {
                c.u8()?;
                return Some(());
            }
            _ => return None,
        }
        if c.p - start > 512 {
            return None;
        }
    }
}

/// Parse a datagram/TCP message into a [`Query`]. Never panics.
pub fn parse_query(buf: &[u8]) -> Result<Query, Reject> {
    if buf.len() < HEADER_LEN || buf.len() > MAX_QUERY_LEN {
        return Err(Reject::Garbage);
    }
    let id = u16::from_be_bytes([buf[0], buf[1]]);
    let flags = u16::from_be_bytes([buf[2], buf[3]]);
    if flags & FLAG_QR != 0 {
        return Err(Reject::IsResponse);
    }
    let opcode = ((flags >> 11) & 0xF) as u8;
    let rd = flags & FLAG_RD != 0;
    let err = |rcode| Reject::Error {
        id,
        opcode,
        rd,
        rcode,
    };
    if opcode != 0 {
        return Err(err(RCODE_NOTIMP));
    }
    let qd = u16::from_be_bytes([buf[4], buf[5]]);
    let an = u16::from_be_bytes([buf[6], buf[7]]);
    let ns = u16::from_be_bytes([buf[8], buf[9]]);
    let ar = u16::from_be_bytes([buf[10], buf[11]]);
    if qd != 1 || an > MAX_RR_PER_SECTION || ns > MAX_RR_PER_SECTION || ar > MAX_RR_PER_SECTION {
        return Err(err(RCODE_FORMERR));
    }
    let mut c = Cursor {
        b: buf,
        p: HEADER_LEN,
    };
    let formerr = || err(RCODE_FORMERR);
    let qname_wire = question_name(&mut c).ok_or_else(formerr)?;
    let qtype = c.u16().ok_or_else(formerr)?;
    let qclass = c.u16().ok_or_else(formerr)?;
    let mut edns = None;
    for section in 0..3 {
        let count = [an, ns, ar][section];
        for _ in 0..count {
            let owner_start = c.p;
            skip_name(&mut c).ok_or_else(formerr)?;
            let owner_is_root = c.p == owner_start + 1 && buf.get(owner_start) == Some(&0);
            let rtype = c.u16().ok_or_else(formerr)?;
            let class = c.u16().ok_or_else(formerr)?;
            let ttl = c.u32().ok_or_else(formerr)?;
            let rdlen = c.u16().ok_or_else(formerr)?;
            c.take(rdlen as usize).ok_or_else(formerr)?;
            if rtype == TYPE_OPT {
                // Exactly one OPT, only in the additional section, owner = root (RFC 6891 6.1.1).
                if section != 2 || edns.is_some() || !owner_is_root {
                    return Err(formerr());
                }
                edns = Some(Edns {
                    udp_size: class,
                    ext_rcode: (ttl >> 24) as u8,
                    version: (ttl >> 16) as u8,
                    flags: ttl as u16,
                });
            }
        }
    }
    Ok(Query {
        id,
        rd,
        cd: flags & 0x0010 != 0,
        qname_wire,
        qtype,
        qclass,
        edns,
    })
}

/// Which transport the answer goes out on (decides the size limit and truncation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Udp,
    Tcp,
}

/// One answer record body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rdata {
    A([u8; 4]),
    Aaaa([u8; 16]),
    /// Target name, dotted ASCII (already validated by the caller).
    Ptr(String),
}

/// Encode a dotted name as uncompressed wire labels. `None` if it is not encodable.
pub fn encode_name(name: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(name.len() + 2);
    if !name.is_empty() {
        for label in name.trim_end_matches('.').split('.') {
            if label.is_empty() || label.len() > 63 || !label.is_ascii() {
                return None;
            }
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
        }
    }
    out.push(0);
    if out.len() > 255 {
        return None;
    }
    Some(out)
}

/// What to put in the response (besides the echoed question and the OPT record).
#[derive(Debug, Clone, Default)]
pub struct Body {
    pub rcode: u16,
    pub answers: Vec<(Rdata, u32)>,
    /// Synthetic SOA in the authority section (RFC 2308 negative caching) with this TTL/minimum.
    pub negative_ttl: Option<u32>,
}

fn put_u16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn put_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

/// Size limit for a response to `q` over `transport`.
pub fn size_limit(q: &Query, transport: Transport) -> usize {
    match transport {
        Transport::Tcp => 65_535,
        Transport::Udp => match q.edns {
            Some(e) => (e.udp_size as usize).clamp(CLASSIC_UDP_PAYLOAD, MAX_UDP_PAYLOAD),
            None => CLASSIC_UDP_PAYLOAD,
        },
    }
}

fn assemble(q: &Query, body: &Body, truncated: bool) -> Vec<u8> {
    let mut v = Vec::with_capacity(128);
    put_u16(&mut v, q.id);
    let mut flags = FLAG_QR | FLAG_RA;
    if q.rd {
        flags |= FLAG_RD;
    }
    if truncated {
        flags |= FLAG_TC;
    }
    // CD is copied (we neither validate nor ever set AD).
    if q.cd {
        flags |= 0x0010;
    }
    flags |= body.rcode & 0xF;
    put_u16(&mut v, flags);
    let answers: &[(Rdata, u32)] = if truncated { &[] } else { &body.answers };
    let soa = !truncated && body.negative_ttl.is_some();
    put_u16(&mut v, 1);
    put_u16(&mut v, answers.len() as u16);
    put_u16(&mut v, u16::from(soa));
    put_u16(&mut v, u16::from(q.edns.is_some()));
    v.extend_from_slice(&q.qname_wire);
    put_u16(&mut v, q.qtype);
    put_u16(&mut v, q.qclass);
    for (rd, ttl) in answers {
        v.extend_from_slice(&[0xC0, 0x0C]); // pointer to the question name
        let (t, data): (u16, Vec<u8>) = match rd {
            Rdata::A(a) => (TYPE_A, a.to_vec()),
            Rdata::Aaaa(a) => (TYPE_AAAA, a.to_vec()),
            Rdata::Ptr(n) => (TYPE_PTR, encode_name(n).unwrap_or_else(|| vec![0])),
        };
        put_u16(&mut v, t);
        put_u16(&mut v, CLASS_IN);
        put_u32(&mut v, *ttl);
        put_u16(&mut v, data.len() as u16);
        v.extend_from_slice(&data);
    }
    if let (true, Some(ttl)) = (soa, body.negative_ttl) {
        v.push(0); // owner: root
        put_u16(&mut v, TYPE_SOA);
        put_u16(&mut v, CLASS_IN);
        put_u32(&mut v, ttl);
        let mname = encode_name("cirquora.invalid").unwrap_or_default();
        let rname = encode_name("hostmaster.invalid").unwrap_or_default();
        put_u16(&mut v, (mname.len() + rname.len() + 20) as u16);
        v.extend_from_slice(&mname);
        v.extend_from_slice(&rname);
        put_u32(&mut v, 1); // serial
        put_u32(&mut v, 3600); // refresh
        put_u32(&mut v, 600); // retry
        put_u32(&mut v, 86_400); // expire
        put_u32(&mut v, ttl); // minimum (negative TTL, RFC 2308)
    }
    if q.edns.is_some() {
        v.push(0); // root owner
        put_u16(&mut v, TYPE_OPT);
        put_u16(&mut v, MAX_UDP_PAYLOAD as u16); // our payload size
        let ext = ((body.rcode >> 4) & 0xFF) as u32;
        put_u32(&mut v, ext << 24); // version 0, no flags: DO is NOT echoed (see crate docs)
        put_u16(&mut v, 0); // no options
    }
    v
}

/// Build a full response for `q`; sets TC and drops the answer/authority sections if the
/// message does not fit the size limit of `transport`.
pub fn build_response(q: &Query, body: &Body, transport: Transport) -> Vec<u8> {
    let full = assemble(q, body, false);
    if full.len() <= size_limit(q, transport) {
        full
    } else {
        assemble(q, body, true)
    }
}

/// Header-only error response (FORMERR / NOTIMP / REFUSED / SERVFAIL ...), for queries we could
/// not or would not parse further.
pub fn build_error(id: u16, opcode: u8, rd: bool, rcode: u16) -> Vec<u8> {
    let mut v = Vec::with_capacity(HEADER_LEN);
    put_u16(&mut v, id);
    let mut flags = FLAG_QR | FLAG_RA | (u16::from(opcode & 0xF) << 11) | (rcode & 0xF);
    if rd {
        flags |= FLAG_RD;
    }
    put_u16(&mut v, flags);
    v.extend_from_slice(&[0; 8]);
    v
}

/// Frame a message for DNS over TCP (RFC 1035 4.2.2): 2-byte big-endian length prefix.
/// `None` if the message exceeds 65535 bytes.
pub fn frame_tcp(msg: &[u8]) -> Option<Vec<u8>> {
    let len = u16::try_from(msg.len()).ok()?;
    let mut v = Vec::with_capacity(msg.len() + 2);
    v.extend_from_slice(&len.to_be_bytes());
    v.extend_from_slice(msg);
    Some(v)
}

/// Take one complete frame off the front of `buf` (an accumulating TCP read buffer).
/// `Ok(None)`: need more bytes. `Err(())`: a zero-length frame, which is a protocol violation
/// (the connection should be closed).
#[allow(clippy::result_unit_err)]
pub fn take_frame(buf: &mut Vec<u8>) -> Result<Option<Vec<u8>>, ()> {
    if buf.len() < 2 {
        return Ok(None);
    }
    let len = u16::from_be_bytes([buf[0], buf[1]]) as usize;
    if len == 0 {
        return Err(());
    }
    if buf.len() < 2 + len {
        return Ok(None);
    }
    let msg = buf[2..2 + len].to_vec();
    buf.drain(..2 + len);
    Ok(Some(msg))
}

/// Read one length-prefixed message from `r`. `Ok(None)` on a clean EOF between messages.
/// `max` bounds the accepted frame (use [`MAX_QUERY_LEN`] for queries).
pub async fn read_frame<R>(r: &mut R, max: usize) -> std::io::Result<Option<Vec<u8>>>
where
    R: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncReadExt;
    let mut l = [0u8; 2];
    match r.read_exact(&mut l).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u16::from_be_bytes(l) as usize;
    if len == 0 || len > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "dns tcp frame length out of range",
        ));
    }
    let mut m = vec![0u8; len];
    r.read_exact(&mut m).await?;
    Ok(Some(m))
}

/// Write one length-prefixed message to `w`.
pub async fn write_frame<W>(w: &mut W, msg: &[u8]) -> std::io::Result<()>
where
    W: tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::AsyncWriteExt;
    let f = frame_tcp(msg).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "dns message over 65535")
    })?;
    w.write_all(&f).await
}
