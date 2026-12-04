//! SAFECOOKIE authentication (control-spec 3.24) with a hand-rolled HMAC-SHA256.
//!
//! SAFECOOKIE never sends the cookie over the socket and authenticates the *server* too, so a
//! foreign process that grabbed the loopback control port number cannot impersonate our Tor
//! (it does not know the cookie, which lives in our 0700 data directory).

use crate::control::ControlConn;
use crate::proto::{hex_decode, hex_encode, kv, tokenize};
use cirquora_core::{CirquoraError, Result};
use sha2::{Digest, Sha256};
use std::path::Path;

const SERVER_KEY: &[u8] = b"Tor safe cookie authentication server-to-controller hash";
const CLIENT_KEY: &[u8] = b"Tor safe cookie authentication controller-to-server hash";

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner);
    outer.finalize().into()
}

/// Constant-time equality.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn material(cookie: &[u8], client_nonce: &[u8], server_nonce: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(cookie.len() + client_nonce.len() + server_nonce.len());
    m.extend_from_slice(cookie);
    m.extend_from_slice(client_nonce);
    m.extend_from_slice(server_nonce);
    m
}

/// `HMAC(server key, cookie | cnonce | snonce)`: what Tor must prove.
pub fn server_hash(cookie: &[u8], cn: &[u8], sn: &[u8]) -> [u8; 32] {
    hmac_sha256(SERVER_KEY, &material(cookie, cn, sn))
}

/// `HMAC(client key, cookie | cnonce | snonce)`: what we send in `AUTHENTICATE`.
pub fn client_hash(cookie: &[u8], cn: &[u8], sn: &[u8]) -> [u8; 32] {
    hmac_sha256(CLIENT_KEY, &material(cookie, cn, sn))
}

/// Run `AUTHCHALLENGE SAFECOOKIE` + `AUTHENTICATE` on `ctl` using the cookie file.
pub async fn authenticate(ctl: &ControlConn, cookie_path: &Path) -> Result<()> {
    // Tor creates the cookie when it opens the control listener; tolerate a short lag.
    let mut cookie = Vec::new();
    let mut last_err = String::new();
    for _ in 0..50 {
        match tokio::fs::read(cookie_path).await {
            Ok(c) if c.len() == 32 => {
                cookie = c;
                break;
            }
            Ok(c) => last_err = format!("unexpected length {}", c.len()),
            Err(e) => last_err = e.to_string(),
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    if cookie.len() != 32 {
        return Err(CirquoraError::Engine(format!(
            "cannot read tor control cookie {}: {last_err}",
            cookie_path.display()
        )));
    }
    let nonce: [u8; 32] = rand::random();
    let reply = ctl
        .command(&format!("AUTHCHALLENGE SAFECOOKIE {}", hex_encode(&nonce)))
        .await?
        .into_ok()?;
    let toks = tokenize(reply.first());
    let sh = kv(&toks, "SERVERHASH").and_then(hex_decode);
    let sn = kv(&toks, "SERVERNONCE").and_then(hex_decode);
    let (Some(sh), Some(sn)) = (sh, sn) else {
        return Err(CirquoraError::Engine(
            "malformed AUTHCHALLENGE reply".into(),
        ));
    };
    if !ct_eq(&sh, &server_hash(&cookie, &nonce, &sn)) {
        return Err(CirquoraError::Engine(
            "control port failed to prove knowledge of the cookie (not our tor?); refusing".into(),
        ));
    }
    let ch = client_hash(&cookie, &nonce, &sn);
    ctl.command(&format!("AUTHENTICATE {}", hex_encode(&ch)))
        .await?
        .into_ok()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_known_vectors() {
        // Reference values computed with Python's hmac/hashlib.
        assert_eq!(
            hex_encode(&hmac_sha256(
                b"key",
                b"The quick brown fox jumps over the lazy dog"
            )),
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
        assert_eq!(
            hex_encode(&hmac_sha256(&[b'k'; 100], b"msg")),
            "bd56a1782c2830e8abc6ed866a57a1230661e650b84c62f7ee3accc5fa5af491"
        );
    }

    #[test]
    fn safecookie_vectors() {
        let cookie: Vec<u8> = (0..32).collect();
        let cn = [0xaa; 32];
        let sn = [0xbb; 32];
        assert_eq!(
            hex_encode(&server_hash(&cookie, &cn, &sn)),
            "7780ba467c566548b61da5b927043df643cc6fb18e6258718f47591a09909213"
        );
        assert_eq!(
            hex_encode(&client_hash(&cookie, &cn, &sn)),
            "ecd5845c1ed9b11354fed620d989e9f34243606e0f7f97c0f3c8a9303a06d468"
        );
    }

    #[test]
    fn ct_eq_works() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
    }
}
