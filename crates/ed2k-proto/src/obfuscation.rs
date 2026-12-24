//! eMule protocol obfuscation ("crypt layer").
//!
//! Obfuscation makes eD2k traffic look like random bytes to anyone watching
//! the line (an ISP doing protocol detection). It is **not** authenticated
//! encryption: the peer or server at the other end still sees everything, and
//! an active attacker who knows the scheme can decrypt it. Its job is to hide
//! *that* you use eD2k and *what* you transfer from passive observers.
//!
//! Two handshakes exist, both from eMule's `EncryptedStreamSocket.cpp` (the
//! constants below are checked against aMule's copy):
//!
//! **Client → client.** The connecting side knows the target's user hash
//! (from the server's obfuscated source list). Keys are
//! `MD5(target_hash ‖ magic ‖ random_key_part)`, so only someone who knows
//! the target's hash can open the stream.
//!
//! ```text
//! A → B: marker(1, plain) random_key_part(4, plain) | SYNC(4) methods(1) preferred(1) padlen(1) padding
//! B → A: SYNC(4) selected(1) padlen(1) padding
//! ```
//!
//! **Client → server.** No shared secret exists, so the keys come from a
//! 768-bit Diffie–Hellman agreement (g = 2, 128-bit exponents).
//!
//! ```text
//! C → S: marker(1) G^a(96) padlen(1) padding          (all plain)
//! S → C: G^b(96, plain) | SYNC(4) methods(1) preferred(1) padlen(1) padding
//! C → S: SYNC(4) selected(1) padlen(1) padding
//! ```
//!
//! RC4 keystreams discard their first 1024 bytes. This module is sans-IO: it
//! builds and checks handshake bytes and derives keys; the caller moves bytes.

use md5::{Digest, Md5};
use num_bigint::BigUint;

use crate::error::{Error, Result};
use crate::opcodes::Protocol;
use crate::types::UserHash;

/// Key tweak for the requester → receiver direction.
pub const MAGIC_REQUESTER: u8 = 34;
/// Key tweak for the receiver → requester direction.
pub const MAGIC_SERVER: u8 = 203;
/// Value both sides send first to prove the keys match.
pub const MAGIC_SYNC: u32 = 0x835E_6FC4;
/// The only encryption method defined: plain obfuscation.
pub const METHOD_OBFUSCATION: u8 = 0x00;
/// Size of the Diffie–Hellman prime and public values.
pub const DH_BYTES: usize = 96;
/// Size of the secret DH exponent.
pub const DH_SECRET_BYTES: usize = 16;

/// eMule's fixed 768-bit prime (`dh768_p`).
pub const DH768_P: [u8; DH_BYTES] = [
    0xF2, 0xBF, 0x52, 0xC5, 0x5F, 0x58, 0x7A, 0xDD, 0x53, 0x71, 0xA9, 0x36, 0xE8, 0x86, 0xEB, 0x3C,
    0x62, 0x17, 0xA3, 0x3E, 0xC3, 0x4C, 0xB4, 0x0D, 0xC7, 0x3A, 0x41, 0xA6, 0x43, 0xAF, 0xFC, 0xE7,
    0x21, 0xFC, 0x28, 0x63, 0x66, 0x53, 0x5B, 0xDB, 0xCE, 0x25, 0x9F, 0x22, 0x86, 0xDA, 0x4A, 0x91,
    0xB2, 0x07, 0xCB, 0xAA, 0x52, 0x55, 0xD4, 0xF6, 0x1C, 0xCE, 0xAE, 0xD4, 0x5A, 0xD5, 0xE0, 0x74,
    0x7D, 0xF7, 0x78, 0x18, 0x28, 0x10, 0x5F, 0x34, 0x0F, 0x76, 0x23, 0x87, 0xF8, 0x8B, 0x28, 0x91,
    0x42, 0xFB, 0x42, 0x68, 0x8F, 0x05, 0x15, 0x0F, 0x54, 0x8B, 0x5F, 0x43, 0x6A, 0xF7, 0x0D, 0xF3,
];

/// Largest padding we send. eMule accepts up to 255; servers only 15.
pub const MAX_CLIENT_PADDING: u8 = 64;
/// Largest padding servers accept.
pub const MAX_SERVER_PADDING: u8 = 15;

// ---------------------------------------------------------------------------
// RC4
// ---------------------------------------------------------------------------

/// RC4 keystream, already advanced past the 1024 discarded bytes.
#[derive(Clone)]
pub struct Rc4 {
    s: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    /// Builds a keystream from a 16-byte key (an MD5 digest) and discards the
    /// first 1024 bytes, as eMule does.
    #[must_use]
    pub fn new(key: &[u8; 16]) -> Self {
        let mut s = [0u8; 256];
        for (i, v) in s.iter_mut().enumerate() {
            #[expect(clippy::cast_possible_truncation, reason = "i < 256")]
            {
                *v = i as u8;
            }
        }
        let mut j: u8 = 0;
        for i in 0..256 {
            j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
            s.swap(i, usize::from(j));
        }
        let mut rc4 = Self { s, i: 0, j: 0 };
        let mut discard = [0u8; 1024];
        rc4.apply(&mut discard);
        rc4
    }

    /// Builds a keystream without the 1024-byte discard, as eMule does for
    /// obfuscated UDP with servers.
    #[must_use]
    pub fn new_without_discard(key: &[u8; 16]) -> Self {
        let mut s = [0u8; 256];
        for (i, v) in s.iter_mut().enumerate() {
            #[expect(clippy::cast_possible_truncation, reason = "i < 256")]
            {
                *v = i as u8;
            }
        }
        let mut j: u8 = 0;
        for i in 0..256 {
            j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
            s.swap(i, usize::from(j));
        }
        Self { s, i: 0, j: 0 }
    }

    /// XORs the keystream into `data` in place (encrypt and decrypt are the
    /// same operation).
    pub fn apply(&mut self, data: &mut [u8]) {
        for byte in data {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.s[usize::from(self.i)]);
            self.s.swap(usize::from(self.i), usize::from(self.j));
            let k = self.s[usize::from(
                self.s[usize::from(self.i)].wrapping_add(self.s[usize::from(self.j)]),
            )];
            *byte ^= k;
        }
    }
}

impl std::fmt::Debug for Rc4 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print key state.
        f.write_str("Rc4(..)")
    }
}

/// The pair of keystreams for one connection.
#[derive(Debug, Clone)]
pub struct StreamKeys {
    /// Encrypts what we send.
    pub send: Rc4,
    /// Decrypts what we receive.
    pub recv: Rc4,
}

fn md5_key(parts: &[&[u8]]) -> [u8; 16] {
    let mut h = Md5::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

// ---------------------------------------------------------------------------
// Client ⇄ client
// ---------------------------------------------------------------------------

/// Keys for an outgoing connection to a client whose user hash we know.
#[must_use]
pub fn requester_keys(target: &UserHash, random_key_part: u32) -> StreamKeys {
    let rkp = random_key_part.to_le_bytes();
    StreamKeys {
        send: Rc4::new(&md5_key(&[&target.0, &[MAGIC_REQUESTER], &rkp])),
        recv: Rc4::new(&md5_key(&[&target.0, &[MAGIC_SERVER], &rkp])),
    }
}

/// Keys for an incoming connection, derived from *our* user hash.
#[must_use]
pub fn receiver_keys(own: &UserHash, random_key_part: u32) -> StreamKeys {
    let rkp = random_key_part.to_le_bytes();
    StreamKeys {
        send: Rc4::new(&md5_key(&[&own.0, &[MAGIC_SERVER], &rkp])),
        recv: Rc4::new(&md5_key(&[&own.0, &[MAGIC_REQUESTER], &rkp])),
    }
}

/// True for first bytes that mean "this is a plain eD2k packet".
#[must_use]
pub fn is_protocol_marker(byte: u8) -> bool {
    Protocol::from_byte(byte).is_some()
}

/// Turns a random byte into a valid first byte for an obfuscated stream: any
/// value except the three eD2k protocol bytes.
#[must_use]
pub fn semi_random_marker(random: u8) -> u8 {
    if is_protocol_marker(random) {
        random.wrapping_add(1).max(1)
    } else {
        random
    }
}

/// Builds the requester's opening message. The first 5 bytes go out in the
/// clear; the rest is already encrypted with `keys.send`.
#[must_use]
pub fn requester_hello(
    keys: &mut StreamKeys,
    marker: u8,
    random_key_part: u32,
    padding: &[u8],
) -> Vec<u8> {
    let padding = &padding[..padding.len().min(usize::from(MAX_CLIENT_PADDING))];
    let mut out = Vec::with_capacity(12 + padding.len());
    out.push(semi_random_marker(marker));
    out.extend_from_slice(&random_key_part.to_le_bytes());
    let enc_start = out.len();
    out.extend_from_slice(&MAGIC_SYNC.to_le_bytes());
    out.push(METHOD_OBFUSCATION); // supported
    out.push(METHOD_OBFUSCATION); // preferred
    #[expect(
        clippy::cast_possible_truncation,
        reason = "capped at MAX_CLIENT_PADDING"
    )]
    out.push(padding.len() as u8);
    out.extend_from_slice(padding);
    keys.send.apply(&mut out[enc_start..]);
    out
}

/// Builds the encrypted answer a receiver (or a client finishing a server
/// handshake) sends: `SYNC selected padlen padding`.
#[must_use]
pub fn sync_answer(send: &mut Rc4, padding: &[u8], max_padding: u8) -> Vec<u8> {
    let padding = &padding[..padding.len().min(usize::from(max_padding))];
    let mut out = Vec::with_capacity(6 + padding.len());
    out.extend_from_slice(&MAGIC_SYNC.to_le_bytes());
    out.push(METHOD_OBFUSCATION);
    #[expect(clippy::cast_possible_truncation, reason = "capped at max_padding")]
    out.push(padding.len() as u8);
    out.extend_from_slice(padding);
    send.apply(&mut out);
    out
}

/// Checks a decrypted magic value.
///
/// # Errors
///
/// [`Error::Invalid`] when the keys do not match (wrong user hash, not an
/// obfuscated stream, or tampering).
pub fn check_sync(decrypted: [u8; 4]) -> Result<()> {
    if u32::from_le_bytes(decrypted) == MAGIC_SYNC {
        Ok(())
    } else {
        Err(Error::invalid("obfuscation", "handshake magic mismatch"))
    }
}

/// Checks the method byte the other side selected.
///
/// # Errors
///
/// [`Error::Invalid`] for anything but plain obfuscation.
pub fn check_method(method: u8) -> Result<()> {
    if method == METHOD_OBFUSCATION {
        Ok(())
    } else {
        Err(Error::invalid(
            "obfuscation",
            format!("unsupported method {method}"),
        ))
    }
}

// ---------------------------------------------------------------------------
// Client → server (Diffie–Hellman)
// ---------------------------------------------------------------------------

/// Client side of the server DH handshake.
pub struct DhClient {
    secret: BigUint,
}

impl std::fmt::Debug for DhClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DhClient(..)")
    }
}

fn prime() -> BigUint {
    BigUint::from_bytes_be(&DH768_P)
}

fn to_fixed_be(v: &BigUint) -> [u8; DH_BYTES] {
    let bytes = v.to_bytes_be();
    let mut out = [0u8; DH_BYTES];
    // bytes.len() ≤ DH_BYTES because v < p.
    out[DH_BYTES - bytes.len()..].copy_from_slice(&bytes);
    out
}

impl DhClient {
    /// Starts a handshake with a random 128-bit secret.
    #[must_use]
    pub fn new(secret: [u8; DH_SECRET_BYTES]) -> Self {
        let mut s = BigUint::from_bytes_be(&secret);
        if s < BigUint::from(2u8) {
            s = BigUint::from(2u8);
        }
        Self { secret: s }
    }

    /// The opening message: `marker G^a padlen padding`, all in the clear.
    #[must_use]
    pub fn request(&self, marker: u8, padding: &[u8]) -> Vec<u8> {
        let padding = &padding[..padding.len().min(usize::from(MAX_SERVER_PADDING))];
        let public = BigUint::from(2u8).modpow(&self.secret, &prime());
        let mut out = Vec::with_capacity(1 + DH_BYTES + 1 + padding.len());
        out.push(semi_random_marker(marker));
        out.extend_from_slice(&to_fixed_be(&public));
        #[expect(
            clippy::cast_possible_truncation,
            reason = "capped at MAX_SERVER_PADDING"
        )]
        out.push(padding.len() as u8);
        out.extend_from_slice(padding);
        out
    }

    /// Derives the stream keys from the server's public value.
    ///
    /// # Errors
    ///
    /// Rejects degenerate public values (0, 1, p−1 or ≥ p), which would make
    /// the shared secret guessable.
    pub fn finish(self, server_public: &[u8; DH_BYTES]) -> Result<StreamKeys> {
        let p = prime();
        let b = BigUint::from_bytes_be(server_public);
        let one = BigUint::from(1u8);
        if b <= one || b >= &p - &one {
            return Err(Error::invalid("obfuscation", "degenerate DH public value"));
        }
        let shared = to_fixed_be(&b.modpow(&self.secret, &p));
        Ok(StreamKeys {
            send: Rc4::new(&md5_key(&[&shared, &[MAGIC_REQUESTER]])),
            recv: Rc4::new(&md5_key(&[&shared, &[MAGIC_SERVER]])),
        })
    }
}

/// Server side of the DH handshake. Only used by tests and tools (rustmule
/// never acts as a server), but it lets us check the client end to end.
#[derive(Debug)]
pub struct DhServer {
    inner: DhClient,
}

impl DhServer {
    /// New server with a random secret.
    #[must_use]
    pub fn new(secret: [u8; DH_SECRET_BYTES]) -> Self {
        Self {
            inner: DhClient::new(secret),
        }
    }

    /// Our public value.
    #[must_use]
    pub fn public(&self) -> [u8; DH_BYTES] {
        to_fixed_be(&BigUint::from(2u8).modpow(&self.inner.secret, &prime()))
    }

    /// Keys from the client's public value (directions mirrored).
    ///
    /// # Errors
    ///
    /// Same checks as [`DhClient::finish`].
    pub fn finish(self, client_public: &[u8; DH_BYTES]) -> Result<StreamKeys> {
        let k = self.inner.finish(client_public)?;
        Ok(StreamKeys {
            send: k.recv,
            recv: k.send,
        })
    }
}

// -- obfuscated UDP with servers --------------------------------------------

const UDP_SYNC_SERVER: u32 = 0x13EF_24D5;
const UDP_CLIENT_TO_SERVER: u8 = 0x6B;
const UDP_SERVER_TO_CLIENT: u8 = 0xA5;
/// Marker, random key part (2), magic (4), padding length (1).
const UDP_CRYPT_HEADER: usize = 8;

fn server_udp_keystream(base_key: u32, direction: u8, random: [u8; 2]) -> Rc4 {
    let mut key = [0u8; 7];
    key[..4].copy_from_slice(&base_key.to_le_bytes());
    key[4] = direction;
    key[5..].copy_from_slice(&random);
    Rc4::new_without_discard(&Md5::digest(key).into())
}

fn seal_server_udp(
    base_key: u32,
    direction: u8,
    datagram: &[u8],
    random: u16,
    marker: u8,
) -> Vec<u8> {
    // The first byte must not look like a plain eDonkey packet.
    let marker = if marker == 0xE3 { 0x01 } else { marker };
    let random = random.to_le_bytes();
    let mut rc4 = server_udp_keystream(base_key, direction, random);
    let mut out = Vec::with_capacity(datagram.len() + UDP_CRYPT_HEADER);
    out.push(marker);
    out.extend_from_slice(&random);
    out.extend_from_slice(&UDP_SYNC_SERVER.to_le_bytes());
    out.push(0); // no padding, like eMule
    out.extend_from_slice(datagram);
    rc4.apply(&mut out[3..]);
    out
}

/// Obfuscates a datagram (`E3 <opcode> <payload>`) for a server, with the
/// UDP key from its status reply. `random` and `marker` should come from a
/// random source.
#[must_use]
pub fn encrypt_server_udp(base_key: u32, datagram: &[u8], random: u16, marker: u8) -> Vec<u8> {
    seal_server_udp(base_key, UDP_CLIENT_TO_SERVER, datagram, random, marker)
}

/// Undoes a server's UDP obfuscation. Returns the plain datagram, or `None`
/// when `buf` is not obfuscated with this key.
#[must_use]
pub fn decrypt_server_udp(base_key: u32, buf: &[u8]) -> Option<Vec<u8>> {
    open_server_udp(base_key, UDP_SERVER_TO_CLIENT, buf)
}

fn open_server_udp(base_key: u32, direction: u8, buf: &[u8]) -> Option<Vec<u8>> {
    if buf.len() <= UDP_CRYPT_HEADER || buf[0] == 0xE3 || base_key == 0 {
        return None;
    }
    let mut rc4 = server_udp_keystream(base_key, direction, [buf[1], buf[2]]);
    let mut rest = buf[3..].to_vec();
    rc4.apply(&mut rest);
    let magic = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
    if magic != UDP_SYNC_SERVER {
        return None;
    }
    let pad = usize::from(rest[4] & 15);
    let body = rest.get(5 + pad..)?;
    (!body.is_empty()).then(|| body.to_vec())
}

/// The server's side of obfuscated UDP, for test servers and tools.
pub mod server_role {
    /// Decrypts a request a client obfuscated with `base_key`.
    #[must_use]
    pub fn decrypt_request(base_key: u32, buf: &[u8]) -> Option<Vec<u8>> {
        super::open_server_udp(base_key, super::UDP_CLIENT_TO_SERVER, buf)
    }

    /// Obfuscates a reply to a client.
    #[must_use]
    pub fn encrypt_reply(base_key: u32, datagram: &[u8], random: u16, marker: u8) -> Vec<u8> {
        super::seal_server_udp(
            base_key,
            super::UDP_SERVER_TO_CLIENT,
            datagram,
            random,
            marker,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc4_matches_reference_vector() {
        // RFC 6229, key 0x0102030405...10 (16 bytes), keystream at offset 1024.
        let key: [u8; 16] = core::array::from_fn(|i| u8::try_from(i + 1).unwrap());
        let mut rc4 = Rc4::new(&key);
        let mut out = [0u8; 16];
        rc4.apply(&mut out);
        let expected = [
            0xbd, 0xf0, 0x32, 0x4e, 0x60, 0x83, 0xdc, 0xc6, 0xd3, 0xce, 0xdd, 0x3c, 0xa8, 0xc5,
            0x3c, 0x16,
        ];
        assert_eq!(out, expected);
    }

    #[test]
    fn client_handshake_round_trip() {
        let target = UserHash([7; 16]);
        let rkp = 0xDEAD_BEEF;
        let mut a = requester_keys(&target, rkp);
        let hello = requester_hello(&mut a, 0x42, rkp, &[1, 2, 3]);
        assert!(!is_protocol_marker(hello[0]));

        // Receiver reads the plain key part and derives the mirror keys.
        let got_rkp = u32::from_le_bytes(hello[1..5].try_into().unwrap());
        let mut b = receiver_keys(&target, got_rkp);
        let mut rest = hello[5..].to_vec();
        b.recv.apply(&mut rest);
        check_sync(rest[..4].try_into().unwrap()).unwrap();
        assert_eq!(rest[4], METHOD_OBFUSCATION);
        assert_eq!(usize::from(rest[6]), 3);

        let mut answer = sync_answer(&mut b.send, &[9; 5], MAX_CLIENT_PADDING);
        a.recv.apply(&mut answer);
        check_sync(answer[..4].try_into().unwrap()).unwrap();

        // Traffic after the handshake keeps flowing in both directions.
        let mut msg = *b"hello";
        a.send.apply(&mut msg);
        b.recv.apply(&mut msg);
        assert_eq!(&msg, b"hello");
    }

    #[test]
    fn wrong_hash_fails_the_magic_check() {
        let rkp = 1;
        let mut a = requester_keys(&UserHash([1; 16]), rkp);
        let hello = requester_hello(&mut a, 0, rkp, &[]);
        let mut b = receiver_keys(&UserHash([2; 16]), rkp);
        let mut rest = hello[5..].to_vec();
        b.recv.apply(&mut rest);
        assert!(check_sync(rest[..4].try_into().unwrap()).is_err());
    }

    #[test]
    fn markers_avoid_protocol_bytes() {
        for b in 0..=255u8 {
            assert!(!is_protocol_marker(semi_random_marker(b)));
        }
    }

    #[test]
    fn dh_agreement() {
        let client = DhClient::new([0x11; 16]);
        let req = client.request(0x10, &[0; 3]);
        assert_eq!(req.len(), 1 + DH_BYTES + 1 + 3);
        let client_pub: [u8; DH_BYTES] = req[1..=DH_BYTES].try_into().unwrap();

        let server = DhServer::new([0x22; 16]);
        let server_pub = server.public();
        let mut s = server.finish(&client_pub).unwrap();
        let mut c = client.finish(&server_pub).unwrap();

        let mut m = sync_answer(&mut s.send, &[], MAX_SERVER_PADDING);
        c.recv.apply(&mut m);
        check_sync(m[..4].try_into().unwrap()).unwrap();
    }

    #[test]
    fn dh_rejects_degenerate_values() {
        let mut one = [0u8; DH_BYTES];
        one[DH_BYTES - 1] = 1;
        assert!(DhClient::new([3; 16]).finish(&one).is_err());
        assert!(DhClient::new([3; 16]).finish(&[0; DH_BYTES]).is_err());
        assert!(DhClient::new([3; 16]).finish(&DH768_P).is_err());
    }

    #[test]
    fn server_udp_round_trip_and_direction() {
        let plain = [0xE3, 0x99, 1, 2, 3, 4, 5];
        // What a server sends us decrypts with the same key…
        let from_server = seal_server_udp(0xDEAD_BEEF, UDP_SERVER_TO_CLIENT, &plain, 0x1234, 7);
        assert_eq!(
            decrypt_server_udp(0xDEAD_BEEF, &from_server).as_deref(),
            Some(&plain[..])
        );
        // …but not with another key, nor in the other direction.
        assert_eq!(decrypt_server_udp(0xDEAD_BEE0, &from_server), None);
        let to_server = encrypt_server_udp(0xDEAD_BEEF, &plain, 0x1234, 7);
        assert_eq!(decrypt_server_udp(0xDEAD_BEEF, &to_server), None);
        assert_ne!(to_server[0], 0xE3);
        assert_eq!(&to_server[1..3], &[0x34, 0x12]);
        // A plain eDonkey datagram is passed over.
        assert_eq!(decrypt_server_udp(0xDEAD_BEEF, &plain), None);
    }
}
