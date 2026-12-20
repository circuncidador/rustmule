//! Obfuscated TCP streams and their handshakes.
//!
//! [`CryptStream`] wraps a socket and applies RC4 to everything after the
//! handshake. It also carries the "plain" case (no keys) so the rest of the
//! code handles one stream type. Each byte passes through the keystream
//! exactly once: writes are encrypted into an internal buffer before they
//! reach the socket, so partial writes cannot desynchronise the cipher.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Duration;

use ed2k_proto::UserHash;
use ed2k_proto::obfuscation::{
    self, DH_BYTES, DhClient, MAX_CLIENT_PADDING, MAX_SERVER_PADDING, Rc4, StreamKeys,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

/// How long a handshake may take before we give up.
pub(crate) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// Cap on encrypted bytes buffered for writing.
const MAX_PENDING_WRITE: usize = 256 * 1024;

/// A socket with optional RC4 in each direction.
pub(crate) struct CryptStream<S> {
    inner: S,
    send: Option<Rc4>,
    recv: Option<Rc4>,
    /// Bytes already read (and decrypted) during the handshake.
    prefix: Vec<u8>,
    prefix_pos: usize,
    /// Encrypted bytes accepted from the caller but not yet on the wire.
    pending: Vec<u8>,
    pending_pos: usize,
}

impl<S> CryptStream<S> {
    pub(crate) fn plain(inner: S, prefix: Vec<u8>) -> Self {
        Self {
            inner,
            send: None,
            recv: None,
            prefix,
            prefix_pos: 0,
            pending: Vec::new(),
            pending_pos: 0,
        }
    }

    pub(crate) fn encrypted(inner: S, keys: StreamKeys, pending: Vec<u8>) -> Self {
        Self {
            inner,
            send: Some(keys.send),
            recv: Some(keys.recv),
            prefix: Vec::new(),
            prefix_pos: 0,
            pending,
            pending_pos: 0,
        }
    }

    /// True when the stream is obfuscated.
    pub(crate) fn is_obfuscated(&self) -> bool {
        self.send.is_some()
    }
}

impl<S: AsyncWrite + Unpin> CryptStream<S> {
    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.pending_pos < self.pending.len() {
            let n = ready!(
                Pin::new(&mut self.inner).poll_write(cx, &self.pending[self.pending_pos..])
            )?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.pending_pos += n;
        }
        self.pending.clear();
        self.pending_pos = 0;
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for CryptStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if this.prefix_pos < this.prefix.len() {
            let n = (this.prefix.len() - this.prefix_pos).min(buf.remaining());
            buf.put_slice(&this.prefix[this.prefix_pos..this.prefix_pos + n]);
            this.prefix_pos += n;
            if this.prefix_pos == this.prefix.len() {
                this.prefix = Vec::new();
                this.prefix_pos = 0;
            }
            return Poll::Ready(Ok(()));
        }
        let before = buf.filled().len();
        ready!(Pin::new(&mut this.inner).poll_read(cx, buf))?;
        if let Some(rc4) = &mut this.recv {
            rc4.apply(&mut buf.filled_mut()[before..]);
        }
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for CryptStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if this.send.is_none() && this.pending.is_empty() {
            return Pin::new(&mut this.inner).poll_write(cx, data);
        }
        // Only take new data once the previous batch is on the wire, so the
        // buffer stays bounded.
        ready!(this.poll_drain(cx))?;
        let take = data.len().min(MAX_PENDING_WRITE);
        let mut chunk = data[..take].to_vec();
        if let Some(rc4) = &mut this.send {
            rc4.apply(&mut chunk);
        }
        this.pending = chunk;
        this.pending_pos = 0;
        // Try to push it out now; whatever is left goes on the next call.
        match this.poll_drain(cx) {
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            _ => Poll::Ready(Ok(take)),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}

/// Errors from a handshake.
#[derive(Debug, thiserror::Error)]
pub(crate) enum HandshakeError {
    #[error("handshake timed out")]
    Timeout,
    #[error("network error: {0}")]
    Io(#[from] io::Error),
    #[error("obfuscation failed: {0}")]
    Crypt(#[from] ed2k_proto::Error),
    #[error("peer sent a plain (unobfuscated) connection")]
    PlainRefused,
}

fn random_padding(max: u8) -> Vec<u8> {
    let len = rand::random::<u8>() % (max + 1);
    (0..len).map(|_| rand::random::<u8>()).collect()
}

async fn read_decrypted<S: AsyncRead + Unpin>(
    s: &mut S,
    rc4: &mut Rc4,
    n: usize,
) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf).await?;
    rc4.apply(&mut buf);
    Ok(buf)
}

/// Outgoing obfuscated connection to a client whose user hash we know.
pub(crate) async fn connect_peer<S: AsyncRead + AsyncWrite + Unpin>(
    mut s: S,
    target: &UserHash,
) -> Result<CryptStream<S>, HandshakeError> {
    tokio::time::timeout(HANDSHAKE_TIMEOUT, async move {
        let rkp: u32 = rand::random();
        let mut keys = obfuscation::requester_keys(target, rkp);
        let hello = obfuscation::requester_hello(
            &mut keys,
            rand::random(),
            rkp,
            &random_padding(MAX_CLIENT_PADDING),
        );
        s.write_all(&hello).await?;
        s.flush().await?;

        let head = read_decrypted(&mut s, &mut keys.recv, 6).await?;
        obfuscation::check_sync([head[0], head[1], head[2], head[3]])?;
        obfuscation::check_method(head[4])?;
        let _padding = read_decrypted(&mut s, &mut keys.recv, usize::from(head[5])).await?;
        Ok(CryptStream::encrypted(s, keys, Vec::new()))
    })
    .await
    .map_err(|_| HandshakeError::Timeout)?
}

/// Outgoing obfuscated connection to a server (Diffie–Hellman).
pub(crate) async fn connect_server<S: AsyncRead + AsyncWrite + Unpin>(
    mut s: S,
) -> Result<CryptStream<S>, HandshakeError> {
    tokio::time::timeout(HANDSHAKE_TIMEOUT, async move {
        let dh = DhClient::new(rand::random());
        s.write_all(&dh.request(rand::random(), &random_padding(MAX_SERVER_PADDING)))
            .await?;
        s.flush().await?;

        let mut server_pub = [0u8; DH_BYTES];
        s.read_exact(&mut server_pub).await?;
        let mut keys = dh.finish(&server_pub)?;

        let head = read_decrypted(&mut s, &mut keys.recv, 7).await?;
        obfuscation::check_sync([head[0], head[1], head[2], head[3]])?;
        // head[4] = methods supported, head[5] = preferred; we only do 0.
        let _padding = read_decrypted(&mut s, &mut keys.recv, usize::from(head[6])).await?;

        // Our answer travels with the first payload (the login), as eMule does.
        let answer = obfuscation::sync_answer(
            &mut keys.send,
            &random_padding(MAX_SERVER_PADDING),
            MAX_SERVER_PADDING,
        );
        Ok(CryptStream::encrypted(s, keys, answer))
    })
    .await
    .map_err(|_| HandshakeError::Timeout)?
}

/// Incoming connection: detects plain vs obfuscated from the first byte.
/// `allow_plain` decides whether an unobfuscated stream is acceptable.
pub(crate) async fn accept<S: AsyncRead + AsyncWrite + Unpin>(
    mut s: S,
    own: &UserHash,
    allow_plain: bool,
) -> Result<CryptStream<S>, HandshakeError> {
    tokio::time::timeout(HANDSHAKE_TIMEOUT, async move {
        let mut first = [0u8; 1];
        s.read_exact(&mut first).await?;
        if obfuscation::is_protocol_marker(first[0]) {
            return if allow_plain {
                Ok(CryptStream::plain(s, first.to_vec()))
            } else {
                Err(HandshakeError::PlainRefused)
            };
        }

        let mut rkp = [0u8; 4];
        s.read_exact(&mut rkp).await?;
        let mut keys = obfuscation::receiver_keys(own, u32::from_le_bytes(rkp));
        let head = read_decrypted(&mut s, &mut keys.recv, 7).await?;
        obfuscation::check_sync([head[0], head[1], head[2], head[3]])?;
        let _padding = read_decrypted(&mut s, &mut keys.recv, usize::from(head[6])).await?;

        let answer = obfuscation::sync_answer(
            &mut keys.send,
            &random_padding(MAX_CLIENT_PADDING),
            MAX_CLIENT_PADDING,
        );
        s.write_all(&answer).await?;
        s.flush().await?;
        Ok(CryptStream::encrypted(s, keys, Vec::new()))
    })
    .await
    .map_err(|_| HandshakeError::Timeout)?
}

#[cfg(test)]
mod tests {
    use ed2k_proto::obfuscation::DhServer;
    use tokio::io::duplex;

    use super::*;

    #[tokio::test]
    async fn peer_handshake_and_traffic() {
        let hash = UserHash([9; 16]);
        let (a, b) = duplex(4096);
        let server = tokio::spawn(async move {
            let mut s = accept(b, &UserHash([9; 16]), false).await.unwrap();
            assert!(s.is_obfuscated());
            let mut buf = [0u8; 11];
            s.read_exact(&mut buf).await.unwrap();
            s.write_all(b"pong").await.unwrap();
            s.flush().await.unwrap();
            buf
        });
        let mut c = connect_peer(a, &hash).await.unwrap();
        c.write_all(b"hello world").await.unwrap();
        c.flush().await.unwrap();
        let mut pong = [0u8; 4];
        c.read_exact(&mut pong).await.unwrap();
        assert_eq!(&pong, b"pong");
        assert_eq!(&server.await.unwrap(), b"hello world");
    }

    #[tokio::test]
    async fn wrong_hash_is_rejected() {
        let (a, b) = duplex(4096);
        let server =
            tokio::spawn(async move { accept(b, &UserHash([1; 16]), false).await.is_err() });
        let _ =
            tokio::time::timeout(Duration::from_secs(2), connect_peer(a, &UserHash([2; 16]))).await;
        assert!(server.await.unwrap());
    }

    #[tokio::test]
    async fn plain_is_refused_unless_allowed() {
        let (mut a, b) = duplex(64);
        a.write_all(&[0xE3, 1, 0, 0, 0, 1]).await.unwrap();
        assert!(matches!(
            accept(b, &UserHash([1; 16]), false).await,
            Err(HandshakeError::PlainRefused)
        ));

        let (mut a, b) = duplex(64);
        a.write_all(&[0xE3, 1, 0, 0, 0, 1]).await.unwrap();
        let mut s = accept(b, &UserHash([1; 16]), true).await.unwrap();
        assert!(!s.is_obfuscated());
        let mut buf = [0u8; 6];
        s.read_exact(&mut buf).await.unwrap();
        assert_eq!(buf, [0xE3, 1, 0, 0, 0, 1], "first byte is replayed");
    }

    #[tokio::test]
    async fn server_dh_handshake() {
        let (a, mut b) = duplex(4096);
        let server = tokio::spawn(async move {
            // Minimal eserver side, following eMule's description.
            let mut marker = [0u8; 1];
            b.read_exact(&mut marker).await.unwrap();
            let mut client_pub = [0u8; DH_BYTES];
            b.read_exact(&mut client_pub).await.unwrap();
            let mut padlen = [0u8; 1];
            b.read_exact(&mut padlen).await.unwrap();
            let mut pad = vec![0u8; usize::from(padlen[0])];
            b.read_exact(&mut pad).await.unwrap();

            let dh = DhServer::new(rand::random());
            b.write_all(&dh.public()).await.unwrap();
            let mut keys = dh.finish(&client_pub).unwrap();
            let mut head = obfuscation::MAGIC_SYNC.to_le_bytes().to_vec();
            head.extend_from_slice(&[0, 0, 2, 7, 7]);
            keys.send.apply(&mut head);
            b.write_all(&head).await.unwrap();

            let answer = read_decrypted(&mut b, &mut keys.recv, 6).await.unwrap();
            obfuscation::check_sync([answer[0], answer[1], answer[2], answer[3]]).unwrap();
            let _ = read_decrypted(&mut b, &mut keys.recv, usize::from(answer[5]))
                .await
                .unwrap();
            read_decrypted(&mut b, &mut keys.recv, 5).await.unwrap()
        });
        let mut c = connect_server(a).await.unwrap();
        c.write_all(b"login").await.unwrap();
        c.flush().await.unwrap();
        assert_eq!(&server.await.unwrap(), b"login");
    }
}
