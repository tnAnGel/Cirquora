//! Test doubles: an in-process fake of tor's ControlPort AND SocksPort (one `FakeTor`) plus a
//! `FakeLauncher`. They speak the real wire protocols over loopback TCP so the engine, attacher,
//! control client, SOCKS client and auth code run unmodified, offline.

use crate::auth::{client_hash, ct_eq, server_hash};
use crate::process::{LaunchPlan, Launched, Launcher, LogTail, TorChild};
use crate::proto::{hex_decode, hex_encode};
use async_trait::async_trait;
use cirquora_core::Result;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};

/// Process-wide test CA; the fake exit serves the probe hosts' HTTPS with certs it signs.
pub fn test_pki() -> &'static cirquora_engine::probe::testing::TestPki {
    static PKI: std::sync::OnceLock<cirquora_engine::probe::testing::TestPki> =
        std::sync::OnceLock::new();
    PKI.get_or_init(cirquora_engine::probe::testing::TestPki::new)
}

fn probe_tls() -> Arc<tokio_rustls::rustls::ServerConfig> {
    static CFG: std::sync::OnceLock<Arc<tokio_rustls::rustls::ServerConfig>> =
        std::sync::OnceLock::new();
    CFG.get_or_init(|| test_pki().server(&["api.ipify.org", "check.torproject.org", "example.com"]))
        .clone()
}

fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Clone, Debug)]
pub struct FakeRelay {
    pub fp: String,
    pub ip: String,
    pub cc: &'static str,
    /// Carries the `Guard` flag in `ns/all`.
    pub guard: bool,
    pub authority: bool,
    pub orport: u16,
}

pub fn relay(n: u8, ip: &str, cc: &'static str) -> FakeRelay {
    FakeRelay {
        fp: format!("{:02X}", n).repeat(20),
        ip: ip.to_string(),
        cc,
        guard: false,
        authority: false,
        orport: 9001,
    }
}

/// Standard base64 (no padding) of the 20 identity bytes in the hex fingerprint.
fn fp_b64(fp: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = (0..20)
        .map(|i| u8::from_str_radix(&fp[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let mut s = String::new();
    for c in bytes.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for i in 0..4 {
            s.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    s.truncate(27);
    s
}

#[derive(Clone)]
pub struct FakeOpts {
    pub cookie: [u8; 32],
    /// Event bodies (after `650 `) pushed after `SETEVENTS`.
    pub bootstrap_script: Vec<String>,
    pub relays: Vec<FakeRelay>,
    /// Simulate a misbehaving tor that ignores ExitNodes.
    pub ignore_exit_nodes: bool,
    /// `SIGNAL SHUTDOWN` makes the fake process exit.
    pub shutdown_exits: bool,
    /// Number of upcoming EXTENDCIRCUITs that answer FAILED.
    pub fail_circuits: usize,
    /// Fake tor answers AUTHCHALLENGE with a wrong server hash (impostor).
    pub impostor: bool,
    /// Scripted SOCKS RESOLVE answers `(name, ip)`; the ip `NX` makes Tor answer "host
    /// unreachable" (0x04). Unscripted names resolve to the IP of the attached circuit's exit.
    pub dns: Vec<(String, String)>,
    /// `GETINFO entry-guards` text (empty: reply with an empty block).
    pub entry_guards: String,
    /// `GETINFO orconn-status` text.
    pub orconn_status: String,
}

impl Default for FakeOpts {
    fn default() -> Self {
        Self {
            cookie: std::array::from_fn(|i| i as u8),
            bootstrap_script: vec![
                r#"STATUS_CLIENT NOTICE BOOTSTRAP PROGRESS=10 TAG=conn_done SUMMARY="Connected to a relay""#.into(),
                r#"STATUS_CLIENT NOTICE BOOTSTRAP PROGRESS=50 TAG=loading_descriptors SUMMARY="Loading relay descriptors""#.into(),
                r#"STATUS_CLIENT NOTICE BOOTSTRAP PROGRESS=100 TAG=done SUMMARY="Done""#.into(),
            ],
            relays: vec![
                relay(0xA1, "192.0.2.11", "DE"),
                relay(0xA2, "192.0.2.12", "NL"),
                relay(0xA3, "192.0.2.13", "US"),
                relay(0xA4, "192.0.2.14", "RU"),
            ],
            ignore_exit_nodes: false,
            shutdown_exits: true,
            fail_circuits: 0,
            impostor: false,
            dns: vec![],
            entry_guards: String::new(),
            orconn_status: String::new(),
        }
    }
}

enum AttachOutcome {
    Attached(String),
    Closed,
}

#[derive(Default)]
struct St {
    commands: Vec<String>,
    exit_nodes: Option<String>,
    exclude_nodes: Option<String>,
    strict: bool,
    next_circ: u64,
    next_stream: u64,
    circuits: HashMap<String, usize>, // circuit id -> relay index
    attached: Vec<(String, String)>,
    closed_streams: Vec<String>,
    closed_circuits: Vec<String>,
    socks_seen: Vec<(String, String, String)>, // user, pass, target
    events: Option<mpsc::UnboundedSender<String>>,
    waiters: HashMap<String, oneshot::Sender<AttachOutcome>>,
    fail_circuits: usize,
    progress: u8,
    /// Replaces `opts.relays` in `ns/all` (consensus change injection).
    consensus: Option<Vec<FakeRelay>>,
    entry_guards: Option<String>,
}

pub struct FakeTor {
    pub control: SocketAddr,
    pub socks: SocketAddr,
    opts: FakeOpts,
    st: StdMutex<St>,
    exit_tx: watch::Sender<Option<String>>,
    pub killed: AtomicBool,
    tasks: StdMutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Drop for FakeTor {
    fn drop(&mut self) {
        for t in lock(&self.tasks).iter() {
            t.abort();
        }
    }
}

type Tx = mpsc::UnboundedSender<String>;

impl FakeTor {
    pub async fn start(opts: FakeOpts) -> Arc<Self> {
        let cl = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sl = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (exit_tx, _) = watch::channel(None);
        let fail = opts.fail_circuits;
        let me = Arc::new(Self {
            control: cl.local_addr().unwrap(),
            socks: sl.local_addr().unwrap(),
            opts,
            st: StdMutex::new(St {
                fail_circuits: fail,
                ..Default::default()
            }),
            exit_tx,
            killed: AtomicBool::new(false),
            tasks: StdMutex::new(Vec::new()),
        });
        let m1 = Arc::downgrade(&me);
        let t1 = tokio::spawn(async move {
            loop {
                let Ok((s, _)) = cl.accept().await else {
                    return;
                };
                let Some(me) = m1.upgrade() else { return };
                let h = tokio::spawn(async move { me.control_conn(s).await });
                if let Some(me) = m1.upgrade() {
                    lock(&me.tasks).push(h);
                }
            }
        });
        let m2 = Arc::downgrade(&me);
        let t2 = tokio::spawn(async move {
            loop {
                let Ok((s, _)) = sl.accept().await else {
                    return;
                };
                let Some(me) = m2.upgrade() else { return };
                let h = tokio::spawn(async move { me.socks_conn(s).await });
                if let Some(me) = m2.upgrade() {
                    lock(&me.tasks).push(h);
                }
            }
        });
        lock(&me.tasks).extend([t1, t2]);
        me
    }

    // ---- inspection helpers for tests ----
    pub fn commands(&self) -> Vec<String> {
        lock(&self.st).commands.clone()
    }
    pub fn commands_starting(&self, p: &str) -> Vec<String> {
        self.commands()
            .into_iter()
            .filter(|c| c.starts_with(p))
            .collect()
    }
    pub fn attached(&self) -> Vec<(String, String)> {
        lock(&self.st).attached.clone()
    }
    pub fn closed_streams(&self) -> Vec<String> {
        lock(&self.st).closed_streams.clone()
    }
    /// (username, password, target) seen by the SOCKS side.
    pub fn socks_seen(&self) -> Vec<(String, String, String)> {
        lock(&self.st).socks_seen.clone()
    }
    pub fn circuit_exit(&self, circ: &str) -> Option<FakeRelay> {
        let i = *lock(&self.st).circuits.get(circ)?;
        Some(self.opts.relays[i].clone())
    }
    pub fn crash(&self, desc: &str) {
        self.exit_tx.send_replace(Some(desc.to_string()));
    }
    /// Close every control connection (tor "vanishes" from the controller's point of view).
    pub fn drop_control_connections(&self) {
        lock(&self.st).events = None;
        for t in lock(&self.tasks).iter() {
            t.abort();
        }
    }
    /// Swap the consensus served by `ns/all` and announce it like tor does.
    pub fn new_consensus(&self, relays: Vec<FakeRelay>) {
        let ev = {
            let mut st = lock(&self.st);
            st.consensus = Some(relays);
            st.events.clone()
        };
        if let Some(tx) = ev {
            let _ = tx.send("650 NEWCONSENSUS".into());
        }
    }
    /// Change the sampled guards and announce it with a `GUARD` event.
    pub fn set_entry_guards(&self, text: &str) {
        let ev = {
            let mut st = lock(&self.st);
            st.entry_guards = Some(text.to_string());
            st.events.clone()
        };
        if let Some(tx) = ev {
            let _ = tx.send("650 GUARD ENTRY $00 NEW".into());
        }
    }
    /// Push one raw event body (after `650 `).
    pub fn push_event(&self, body: &str) {
        let ev = lock(&self.st).events.clone();
        if let Some(tx) = ev {
            let _ = tx.send(format!("650 {body}"));
        }
    }
    pub fn exited(&self) -> bool {
        self.exit_tx.borrow().is_some()
    }

    // ---- control port ----
    async fn control_conn(self: Arc<Self>, s: TcpStream) {
        let (r, mut w) = s.into_split();
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let writer = tokio::spawn(async move {
            while let Some(l) = rx.recv().await {
                if w.write_all(format!("{l}\r\n").as_bytes()).await.is_err() {
                    return;
                }
            }
        });
        let mut lines = BufReader::new(r).lines();
        let mut authed = false;
        let mut chal: Option<(Vec<u8>, Vec<u8>)> = None; // client nonce, server nonce
        while let Ok(Some(line)) = lines.next_line().await {
            lock(&self.st).commands.push(line.clone());
            let (cmd, args) = line.split_once(' ').unwrap_or((line.as_str(), ""));
            if !authed && !matches!(cmd, "AUTHCHALLENGE" | "AUTHENTICATE") {
                let _ = tx.send("514 Authentication required.".into());
                continue;
            }
            match cmd {
                "AUTHCHALLENGE" => {
                    let cn = args
                        .strip_prefix("SAFECOOKIE ")
                        .and_then(hex_decode)
                        .unwrap_or_default();
                    let sn = vec![0xBB; 32];
                    let mut sh = server_hash(&self.opts.cookie, &cn, &sn);
                    if self.opts.impostor {
                        sh[0] ^= 1;
                    }
                    let _ = tx.send(format!(
                        "250 AUTHCHALLENGE SERVERHASH={} SERVERNONCE={}",
                        hex_encode(&sh),
                        hex_encode(&sn)
                    ));
                    chal = Some((cn, sn));
                }
                "AUTHENTICATE" => {
                    let ok = chal.as_ref().is_some_and(|(cn, sn)| {
                        hex_decode(args)
                            .is_some_and(|h| ct_eq(&h, &client_hash(&self.opts.cookie, cn, sn)))
                    });
                    if ok {
                        authed = true;
                        lock(&self.st).events = Some(tx.clone());
                        let _ = tx.send("250 OK".into());
                    } else {
                        let _ = tx.send("515 Authentication failed: bad hash".into());
                    }
                }
                "TAKEOWNERSHIP" => {
                    let _ = tx.send("250 OK".into());
                }
                "SETEVENTS" => {
                    let _ = tx.send("250 OK".into());
                    for body in self.opts.bootstrap_script.clone() {
                        if let Some(p) = body.split("PROGRESS=").nth(1) {
                            lock(&self.st).progress = p
                                .split(' ')
                                .next()
                                .and_then(|x| x.parse().ok())
                                .unwrap_or(0);
                        }
                        let _ = tx.send(format!("650 {body}"));
                    }
                }
                "GETINFO" => self.getinfo(args, &tx),
                "SETCONF" => {
                    {
                        let mut st = lock(&self.st);
                        let (mut en, mut ex, mut strict) = (None, None, false);
                        for tok in crate::proto::tokenize(args) {
                            match tok.key.as_deref() {
                                Some("ExitNodes") => en = Some(tok.value),
                                Some("ExcludeExitNodes") => ex = Some(tok.value),
                                Some("StrictNodes") => strict = tok.value == "1",
                                _ => {}
                            }
                        }
                        st.exit_nodes = en;
                        st.exclude_nodes = ex;
                        st.strict = strict;
                    }
                    let _ = tx.send("250 OK".into());
                }
                "EXTENDCIRCUIT" => self.extend(&tx),
                "ATTACHSTREAM" => {
                    let mut it = args.split(' ');
                    let (sid, cid) = (
                        it.next().unwrap_or("").to_string(),
                        it.next().unwrap_or("").to_string(),
                    );
                    let waiter = {
                        let mut st = lock(&self.st);
                        st.attached.push((sid.clone(), cid.clone()));
                        st.waiters.remove(&sid)
                    };
                    match waiter {
                        Some(w) => {
                            let _ = w.send(AttachOutcome::Attached(cid));
                            let _ = tx.send("250 OK".into());
                        }
                        None => {
                            let _ = tx.send("552 Unknown stream".into());
                        }
                    }
                }
                "CLOSESTREAM" => {
                    let sid = args.split(' ').next().unwrap_or("").to_string();
                    let w = {
                        let mut st = lock(&self.st);
                        st.closed_streams.push(sid.clone());
                        st.waiters.remove(&sid)
                    };
                    if let Some(w) = w {
                        let _ = w.send(AttachOutcome::Closed);
                    }
                    let _ = tx.send("250 OK".into());
                }
                "CLOSECIRCUIT" => {
                    let cid = args.split(' ').next().unwrap_or("").to_string();
                    lock(&self.st).closed_circuits.push(cid);
                    let _ = tx.send("250 OK".into());
                }
                "SIGNAL" => {
                    let _ = tx.send("250 OK".into());
                    if args == "SHUTDOWN" && self.opts.shutdown_exits {
                        self.exit_tx.send_replace(Some("exit status: 0".into()));
                        break;
                    }
                }
                _ => {
                    let _ = tx.send("510 Unrecognized command".into());
                }
            }
        }
        drop(tx);
        writer.abort();
    }

    fn data_reply(tx: &Tx, key: &str, body: &str) {
        let _ = tx.send(format!("250+{key}="));
        for l in body.lines() {
            let _ = tx.send(if l.starts_with('.') {
                format!(".{l}")
            } else {
                l.to_string()
            });
        }
        let _ = tx.send(".".into());
    }

    fn ns_text(&self, relays: &[&FakeRelay]) -> String {
        let mut s = String::new();
        for r in relays {
            s.push_str(&format!(
                "r nick{} {} BBBBBBBBBBBBBBBBBBBBBBBBBBB 2026-01-01 00:00:00 {} {} 0\ns Exit Fast Running Stable Valid{}{}\np accept 80,443\n",
                &r.fp[..2],
                fp_b64(&r.fp),
                r.ip,
                r.orport,
                if r.guard { " Guard" } else { "" },
                if r.authority { " Authority" } else { "" }
            ));
        }
        s
    }

    fn getinfo(&self, args: &str, tx: &Tx) {
        for key in args.split(' ').filter(|k| !k.is_empty()) {
            if key == "status/bootstrap-phase" {
                let p = lock(&self.st).progress;
                let _ = tx.send(format!(
                    "250-{key}=NOTICE BOOTSTRAP PROGRESS={p} TAG=x SUMMARY=\"s\""
                ));
            } else if key == "net/listeners/socks" {
                let _ = tx.send(format!("250-{key}=\"{}\"", self.socks));
            } else if key == "version" {
                let _ = tx.send(format!("250-{key}=0.4.8.12"));
            } else if key == "ns/all" {
                let cons = lock(&self.st).consensus.clone();
                let src = cons.as_ref().unwrap_or(&self.opts.relays);
                let all: Vec<&FakeRelay> = src.iter().collect();
                Self::data_reply(tx, key, &self.ns_text(&all));
            } else if key == "orconn-status" {
                Self::data_reply(tx, key, &self.opts.orconn_status);
            } else if key == "entry-guards" {
                let eg = lock(&self.st).entry_guards.clone();
                Self::data_reply(tx, key, eg.as_deref().unwrap_or(&self.opts.entry_guards));
            } else if let Some(fp) = key.strip_prefix("ns/id/") {
                match self
                    .opts
                    .relays
                    .iter()
                    .find(|r| r.fp.eq_ignore_ascii_case(fp))
                {
                    Some(r) => Self::data_reply(tx, key, &self.ns_text(&[r])),
                    None => {
                        let _ = tx.send(format!("552 Unrecognized key \"{key}\""));
                        return;
                    }
                }
            } else if let Some(ip) = key.strip_prefix("ip-to-country/") {
                let cc = self
                    .opts
                    .relays
                    .iter()
                    .find(|r| r.ip == ip)
                    .map(|r| r.cc.to_ascii_lowercase())
                    .unwrap_or_else(|| "??".into());
                let _ = tx.send(format!("250-{key}={cc}"));
            } else {
                let _ = tx.send(format!("552 Unrecognized key \"{key}\""));
                return;
            }
        }
        let _ = tx.send("250 OK".into());
    }

    fn extend(&self, tx: &Tx) {
        enum Pick {
            Refuse,
            Relay(usize, String),
        }
        let pick = {
            let mut st = lock(&self.st);
            if st.fail_circuits > 0 {
                st.fail_circuits -= 1;
                st.next_circ += 1;
                Pick::Relay(usize::MAX, st.next_circ.to_string())
            } else {
                let has = |set: &Option<String>, cc: &str| {
                    set.as_ref()
                        .is_some_and(|s| s.contains(&format!("{{{}}}", cc.to_ascii_lowercase())))
                };
                let mut cands: Vec<usize> = (0..self.opts.relays.len()).collect();
                if !self.opts.ignore_exit_nodes {
                    cands.retain(|&i| !has(&st.exclude_nodes, self.opts.relays[i].cc));
                    if st.exit_nodes.is_some() {
                        let m: Vec<usize> = cands
                            .iter()
                            .copied()
                            .filter(|&i| has(&st.exit_nodes, self.opts.relays[i].cc))
                            .collect();
                        if m.is_empty() && st.strict {
                            cands.clear();
                        } else if !m.is_empty() {
                            cands = m;
                        }
                    }
                }
                if cands.is_empty() {
                    Pick::Refuse
                } else {
                    st.next_circ += 1;
                    let idx = cands[(st.next_circ as usize) % cands.len()];
                    let id = st.next_circ.to_string();
                    st.circuits.insert(id.clone(), idx);
                    Pick::Relay(idx, id)
                }
            }
        };
        match pick {
            Pick::Refuse => {
                let _ = tx.send("551 Couldn't start circuit".into());
            }
            Pick::Relay(idx, id) => {
                let _ = tx.send(format!("250 EXTENDED {id}"));
                if idx == usize::MAX {
                    let _ = tx.send(format!(
                        "650 CIRC {id} FAILED PURPOSE=GENERAL REASON=NOPATH"
                    ));
                } else {
                    let r = &self.opts.relays[idx];
                    let _ = tx.send(format!(
                        "650 CIRC {id} BUILT ${}~guard,${}~mid,${}~{} PURPOSE=GENERAL",
                        "11".repeat(20),
                        "22".repeat(20),
                        r.fp,
                        r.cc
                    ));
                }
            }
        }
    }

    // ---- socks port ----
    async fn socks_conn(self: Arc<Self>, mut s: TcpStream) {
        let mut g = [0u8; 3];
        if s.read_exact(&mut g).await.is_err() || g != [5, 1, 2] {
            return;
        }
        let _ = s.write_all(&[5, 2]).await;
        let mut h = [0u8; 2];
        if s.read_exact(&mut h).await.is_err() {
            return;
        }
        let mut u = vec![0u8; h[1] as usize];
        let _ = s.read_exact(&mut u).await;
        let mut pl = [0u8; 1];
        let _ = s.read_exact(&mut pl).await;
        let mut p = vec![0u8; pl[0] as usize];
        let _ = s.read_exact(&mut p).await;
        let _ = s.write_all(&[1, 0]).await;
        let mut req = [0u8; 4];
        if s.read_exact(&mut req).await.is_err() {
            return;
        }
        let cmd = req[1];
        let host = match req[3] {
            3 => {
                let mut l = [0u8; 1];
                let _ = s.read_exact(&mut l).await;
                let mut d = vec![0u8; l[0] as usize];
                let _ = s.read_exact(&mut d).await;
                String::from_utf8_lossy(&d).into_owned()
            }
            1 => {
                let mut d = [0u8; 4];
                let _ = s.read_exact(&mut d).await;
                std::net::Ipv4Addr::from(d).to_string()
            }
            4 => {
                let mut d = [0u8; 16];
                let _ = s.read_exact(&mut d).await;
                std::net::Ipv6Addr::from(d).to_string()
            }
            _ => return,
        };
        let mut pb = [0u8; 2];
        let _ = s.read_exact(&mut pb).await;
        let target = format!("{host}:{}", u16::from_be_bytes(pb));
        let user = String::from_utf8_lossy(&u).into_owned();
        let pass = String::from_utf8_lossy(&p).into_owned();

        let (sid, rx, ev) = {
            let mut st = lock(&self.st);
            st.socks_seen
                .push((user.clone(), pass.clone(), target.clone()));
            st.next_stream += 1;
            let sid = (1000 + st.next_stream).to_string();
            let (wtx, wrx) = oneshot::channel();
            st.waiters.insert(sid.clone(), wtx);
            (sid, wrx, st.events.clone())
        };
        let Some(ev) = ev else {
            let _ = s.write_all(&[5, 1, 0, 1, 0, 0, 0, 0, 0, 0]).await;
            return;
        };
        let resolve = cmd == 0xF0 || cmd == 0xF1;
        let ev_kind = if resolve { "NEWRESOLVE" } else { "NEW" };
        let _ = ev.send(format!(
            "650 STREAM {sid} {ev_kind} 0 {target} SOURCE_ADDR=127.0.0.1:1 PURPOSE=USER SOCKS_USERNAME=\"{user}\" SOCKS_PASSWORD=\"{pass}\" CLIENT_PROTOCOL=SOCKS5"
        ));
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(10), rx).await;
        if resolve {
            if let Ok(Ok(AttachOutcome::Attached(circ))) = outcome {
                let exit_ip = self
                    .circuit_exit(&circ)
                    .map(|r| r.ip)
                    .unwrap_or_else(|| "0.0.0.0".into());
                if cmd == 0xF1 {
                    let name = format!("ptr-{host}.test");
                    let mut r = vec![5, 0, 0, 3, name.len() as u8];
                    r.extend(name.as_bytes());
                    r.extend([0, 0]);
                    let _ = s.write_all(&r).await;
                } else {
                    let scripted = self
                        .opts
                        .dns
                        .iter()
                        .find(|(n, _)| *n == host)
                        .map(|(_, v)| v.clone());
                    match scripted.as_deref() {
                        Some("NX") => {
                            let _ = s.write_all(&[5, 4, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                        }
                        other => {
                            let ip: std::net::IpAddr = other
                                .unwrap_or(exit_ip.as_str())
                                .parse()
                                .unwrap_or_else(|_| [0, 0, 0, 0].into());
                            let mut r = vec![5, 0, 0];
                            match ip {
                                std::net::IpAddr::V4(a) => {
                                    r.push(1);
                                    r.extend(a.octets());
                                }
                                std::net::IpAddr::V6(a) => {
                                    r.push(4);
                                    r.extend(a.octets());
                                }
                            }
                            r.extend([0, 0]);
                            let _ = s.write_all(&r).await;
                        }
                    }
                }
            } else {
                let _ = s.write_all(&[5, 1, 0, 1, 0, 0, 0, 0, 0, 0]).await;
            }
            return;
        }
        match outcome {
            Ok(Ok(AttachOutcome::Attached(circ))) => {
                let _ = s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                let exit_ip = self
                    .circuit_exit(&circ)
                    .map(|r| r.ip)
                    .unwrap_or_else(|| "0.0.0.0".into());
                if u16::from_be_bytes(pb) == 443 {
                    // HTTPS probe target: terminate TLS (cert chained to `test_pki`) and answer
                    // with the circuit's exit IP in the JSON shape of the Tor Project check.
                    let Ok(mut t) = tokio_rustls::TlsAcceptor::from(probe_tls()).accept(s).await
                    else {
                        return;
                    };
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = t.read(&mut buf).await else {
                        return;
                    };
                    if buf[..n].starts_with(b"GET ") {
                        let body = format!("{{\"IsTor\":true,\"IP\":\"{exit_ip}\"}}\n");
                        let _ = t
                            .write_all(
                                format!(
                                    "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                                    body.len()
                                )
                                .as_bytes(),
                            )
                            .await;
                        let _ = t.shutdown().await;
                    }
                    return;
                }
                let mut buf = vec![0u8; 4096];
                loop {
                    let Ok(n) = s.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    if buf[..n].starts_with(b"GET ") {
                        let body = format!("{exit_ip}\n");
                        let _ = s
                            .write_all(
                                format!(
                                    "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                                    body.len()
                                )
                                .as_bytes(),
                            )
                            .await;
                        return;
                    }
                    let _ = s.write_all(&buf[..n]).await; // echo
                }
            }
            _ => {
                let _ = s.write_all(&[5, 1, 0, 1, 0, 0, 0, 0, 0, 0]).await;
            }
        }
    }
}

/// Child handle backed by a `FakeTor`.
pub struct FakeChild {
    fake: Arc<FakeTor>,
    rx: watch::Receiver<Option<String>>,
}

#[async_trait]
impl TorChild for FakeChild {
    fn id(&self) -> Option<u32> {
        Some(1)
    }
    async fn wait(&mut self) -> String {
        match self.rx.wait_for(|v| v.is_some()).await {
            Ok(v) => v.clone().unwrap_or_default(),
            Err(_) => "fake gone".into(),
        }
    }
    async fn kill(&mut self) {
        self.fake.killed.store(true, Ordering::SeqCst);
        self.fake.exit_tx.send_replace(Some("killed".into()));
    }
}

/// Launches a fresh `FakeTor` per call (so restarts get new ports) and writes the cookie file.
pub struct FakeLauncher {
    pub opts: StdMutex<FakeOpts>,
    pub launches: AtomicUsize,
    last: StdMutex<Option<Arc<FakeTor>>>,
    pub torrcs: StdMutex<Vec<String>>,
}

impl FakeLauncher {
    pub fn new(opts: FakeOpts) -> Arc<Self> {
        Arc::new(Self {
            opts: StdMutex::new(opts),
            launches: AtomicUsize::new(0),
            last: StdMutex::new(None),
            torrcs: StdMutex::new(Vec::new()),
        })
    }
    pub fn current(&self) -> Arc<FakeTor> {
        lock(&self.last).clone().expect("not launched")
    }
}

#[async_trait]
impl Launcher for FakeLauncher {
    async fn launch(&self, plan: &LaunchPlan) -> Result<Launched> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        let opts = lock(&self.opts).clone();
        let fake = FakeTor::start(opts.clone()).await;
        tokio::fs::write(plan.data_dir.join("control_auth_cookie"), opts.cookie).await?;
        if let Ok(t) = tokio::fs::read_to_string(&plan.torrc).await {
            lock(&self.torrcs).push(t);
        }
        *lock(&self.last) = Some(fake.clone());
        let rx = fake.exit_tx.subscribe();
        Ok(Launched {
            control_addr: fake.control,
            child: Box::new(FakeChild { fake, rx }),
            log: Arc::new(LogTail::default()),
        })
    }
}
