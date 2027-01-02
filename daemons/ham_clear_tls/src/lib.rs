// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 Bruce Perens K6BP

//! Authenticated, **unencrypted** TLS 1.3 for amateur radio: everyone on the channel can read what is sent, nobody can change it or
//! pretend to be another station. Cipher suites: RFC 9150 `TLS_SHA256_SHA256` and `TLS_SHA384_SHA384` only. Certificates: hams.com
//! callsign certificates (HAM-0008). See the README for how to get one and how to use this.
//!
//! ```no_run
//! use ham_clear_tls::{Endpoint, Identity, Trust};
//! let me = Endpoint::new(Identity::from_pem_file("hams-member-certificate.pem")?, Trust::hams()?);
//! let tcp = std::net::TcpStream::connect("192.0.2.1:7373")?;
//! let mut link = me.connect(tcp, Some("W1AW"))?;
//! println!("talking to {}", link.peer_callsign());
//! std::io::Write::write_all(&mut link, b"hello\n")?;
//! # Ok::<(), ham_clear_tls::Error>(())
//! ```
//!
//! **Everything sent is publicly readable and recorded** (hams.com publishes all radio traffic to a public internet firehose).
//! Never send passwords, bearer tokens or session cookies; authenticate with certificates or per-request signatures.

mod suites;
mod verify;

pub use verify::Trust;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{ring as provider, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, DistinguishedName,
};
use rustls::{ServerConfig, ServerConnection, SignatureScheme, StreamOwned};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;

// [@ANCHOR: ham_clear_tls_error]
/// What can go wrong.
#[derive(Debug)]
pub enum Error {
    /// The network failed, or the peer closed during the handshake.
    Io(io::Error),
    /// The TLS handshake failed; the text of a refused certificate is inside.
    Tls(rustls::Error),
    /// A certificate, key, root or list could not be loaded.
    Config(String),
    /// The peer is genuine but is not the station that was asked for.
    WrongStation {
        /// The callsign given to [`Endpoint::connect`].
        wanted: String,
        /// The callsign in the peer's certificate.
        got: String,
    },
}

impl std::fmt::Display for Error {
    // [@ANCHOR: ham_clear_tls_error_text]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "network: {e}"),
            Error::Tls(e) => write!(f, "TLS: {e}"),
            Error::Config(e) => write!(f, "configuration: {e}"),
            Error::WrongStation { wanted, got } => {
                write!(f, "wanted {wanted}, but the peer is {got}")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    // [@ANCHOR: ham_clear_tls_error_from_io]
    fn from(e: io::Error) -> Self {
        // rustls reports its own failures through complete_io as an io::Error.
        match e.get_ref().and_then(|i| i.downcast_ref::<rustls::Error>()) {
            Some(t) => Error::Tls(t.clone()),
            None => Error::Io(e),
        }
    }
}

impl From<rustls::Error> for Error {
    fn from(e: rustls::Error) -> Self {
        Error::Tls(e)
    }
}

// [@ANCHOR: ham_clear_tls_struct_identity]
/// This station's certificate chain and private key.
#[derive(Debug)]
pub struct Identity {
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
}

impl Identity {
    // [@ANCHOR: ham_clear_tls_identity]
    /// From PEM text holding the certificate chain (own certificate first) and the unencrypted private key, in one piece: the file
    /// hams.com downloads.
    pub fn from_pem(pem: &[u8]) -> Result<Self, Error> {
        let chain = CertificateDer::pem_slice_iter(pem)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| Error::Config(format!("certificate: {e:?}")))?;
        if chain.is_empty() {
            return Err(Error::Config("no certificate in the PEM".into()));
        }
        let key = PrivateKeyDer::from_pem_slice(pem)
            .map_err(|e| Error::Config(format!("private key: {e:?}")))?;
        Ok(Identity { chain, key })
    }

    /// From the one file holding chain and key.
    // [@ANCHOR: ham_clear_tls_identity_file]
    pub fn from_pem_file(path: impl AsRef<Path>) -> Result<Self, Error> {
        let path = path.as_ref();
        let pem =
            std::fs::read(path).map_err(|e| Error::Config(format!("{}: {e}", path.display())))?;
        Self::from_pem(&pem)
    }
}

// [@ANCHOR: ham_clear_tls_endpoint]
/// One station, ready to [`connect`](Self::connect) and [`accept`](Self::accept).
#[derive(Debug)]
pub struct Endpoint {
    identity: Identity,
    trust: Trust,
}

// [@ANCHOR: ham_clear_tls_check]
#[derive(Debug)]
struct Check {
    trust: Trust,
    provider: Arc<CryptoProvider>,
}

impl Check {
    // [@ANCHOR: ham_clear_tls_check_peer]
    fn peer(
        &self,
        leaf: &CertificateDer<'_>,
        rest: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<(), rustls::Error> {
        match self.trust.verify(leaf, rest, now) {
            Ok(_) => Ok(()),
            Err(why) => Err(rustls::Error::General(why)),
        }
    }

    fn signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        s: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, s, &self.provider.signature_verification_algorithms)
    }

    fn schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// TLS 1.2 is not offered, so its signatures never arrive.
fn no_tls12() -> Result<HandshakeSignatureValid, rustls::Error> {
    Err(rustls::Error::InvalidCertificate(
        CertificateError::BadSignature,
    ))
}

impl ServerCertVerifier for Check {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        rest: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // Stations are known by callsign, not by host name or address.
        self.peer(leaf, rest, now)
            .map(|()| ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        no_tls12()
    }

    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        s: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.signature(m, c, s)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}

impl ClientCertVerifier for Check {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        leaf: &CertificateDer<'_>,
        rest: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        self.peer(leaf, rest, now)
            .map(|()| ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        no_tls12()
    }

    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        s: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.signature(m, c, s)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}

impl Endpoint {
    /// A station with its own certificate and the certificates it believes. Revocation lists are added to `trust` beforehand.
    pub fn new(identity: Identity, trust: Trust) -> Self {
        Endpoint { identity, trust }
    }

    // [@ANCHOR: ham_clear_tls_provider]
    fn check(&self) -> Arc<Check> {
        // Deprecated by rustls only for lacking post-quantum key exchange, which protects secrecy; this link has none.
        #[allow(deprecated)]
        let mut p = provider::default_provider();
        p.cipher_suites = suites::suites();
        Arc::new(Check {
            trust: self.trust.clone(),
            provider: Arc::new(p),
        })
    }

    // [@ANCHOR: ham_clear_tls_connect]
    /// Make the TLS handshake as the calling side over `io` (usually a `TcpStream`; set its timeouts first). With `station`, the peer's
    /// certificate must carry that callsign. The peer checks *our* certificate after this returns: a refusal appears at the first read.
    pub fn connect<S: Read + Write>(
        &self,
        io: S,
        station: Option<&str>,
    ) -> Result<Stream<S>, Error> {
        let check = self.check();
        let mut config = ClientConfig::builder_with_provider(check.provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(check)
            .with_client_auth_cert(self.identity.chain.clone(), self.identity.key.clone_key())?;
        config.enable_sni = false;
        config.resumption = rustls::client::Resumption::disabled();
        // The name is required by rustls and is neither sent nor checked.
        let name =
            ServerName::try_from("station.invalid").map_err(|e| Error::Config(e.to_string()))?;
        let mut tls = StreamOwned::new(ClientConnection::new(Arc::new(config), name)?, io);
        while tls.conn.is_handshaking() {
            tls.conn.complete_io(&mut tls.sock)?;
        }
        let peer = self.callsign_of(tls.conn.peer_certificates())?;
        if let Some(wanted) = station {
            if !wanted.eq_ignore_ascii_case(&peer) {
                return Err(Error::WrongStation {
                    wanted: wanted.to_ascii_uppercase(),
                    got: peer,
                });
            }
        }
        Ok(Stream {
            peer,
            side: Side::Client(Box::new(tls)),
        })
    }

    // [@ANCHOR: ham_clear_tls_accept]
    /// Make the TLS handshake as the answering side over `io`. The caller must present an acceptable certificate, or this fails before
    /// any of its data is read.
    pub fn accept<S: Read + Write>(&self, io: S) -> Result<Stream<S>, Error> {
        let check = self.check();
        let mut config = ServerConfig::builder_with_provider(check.provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(check)
            .with_single_cert(self.identity.chain.clone(), self.identity.key.clone_key())?;
        config.send_tls13_tickets = 0; // no resumption: every connection checks the certificates
        let mut tls = StreamOwned::new(ServerConnection::new(Arc::new(config))?, io);
        while tls.conn.is_handshaking() {
            tls.conn.complete_io(&mut tls.sock)?;
        }
        let peer = self.callsign_of(tls.conn.peer_certificates())?;
        Ok(Stream {
            peer,
            side: Side::Server(Box::new(tls)),
        })
    }

    fn callsign_of(&self, chain: Option<&[CertificateDer<'_>]>) -> Result<String, Error> {
        let (leaf, rest) = chain
            .and_then(<[_]>::split_first)
            .ok_or(Error::Tls(rustls::Error::NoCertificatesPresented))?;
        self.trust
            .verify(leaf, rest, UnixTime::now())
            .map_err(|why| Error::Tls(rustls::Error::General(why)))
    }
}

// [@ANCHOR: ham_clear_tls_side]
#[derive(Debug)]
enum Side<S: Read + Write> {
    Client(Box<StreamOwned<ClientConnection, S>>),
    Server(Box<StreamOwned<ServerConnection, S>>),
}

// [@ANCHOR: ham_clear_tls_stream]
/// An open link to a verified station. Read and write it like a `TcpStream`; what is written is readable by anyone listening.
#[derive(Debug)]
pub struct Stream<S: Read + Write> {
    peer: String,
    side: Side<S>,
}

impl<S: Read + Write> Stream<S> {
    /// The callsign in the peer's verified certificate.
    pub fn peer_callsign(&self) -> &str {
        &self.peer
    }

    /// The negotiated suite number: 0xC0B4 or 0xC0B5.
    // [@ANCHOR: ham_clear_tls_suite_number]
    pub fn suite(&self) -> u16 {
        let suite = match &self.side {
            Side::Client(t) => t.conn.negotiated_cipher_suite(),
            Side::Server(t) => t.conn.negotiated_cipher_suite(),
        };
        suite.map_or(0, |s| u16::from(s.suite()))
    }

    /// The transport underneath, for timeouts and the peer address.
    // [@ANCHOR: ham_clear_tls_get_ref]
    pub fn get_ref(&self) -> &S {
        match &self.side {
            Side::Client(t) => &t.sock,
            Side::Server(t) => &t.sock,
        }
    }

    // [@ANCHOR: ham_clear_tls_close]
    /// Say goodbye (TLS `close_notify`), so that the peer can tell a finished stream from a cut one. Call it before dropping.
    pub fn close(&mut self) -> io::Result<()> {
        match &mut self.side {
            Side::Client(t) => {
                t.conn.send_close_notify();
                t.conn.complete_io(&mut t.sock)?;
            }
            Side::Server(t) => {
                t.conn.send_close_notify();
                t.conn.complete_io(&mut t.sock)?;
            }
        }
        Ok(())
    }
}

impl<S: Read + Write> Read for Stream<S> {
    // [@ANCHOR: ham_clear_tls_stream_read]
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &mut self.side {
            Side::Client(t) => t.read(buf),
            Side::Server(t) => t.read(buf),
        }
    }
}

impl<S: Read + Write> Write for Stream<S> {
    // [@ANCHOR: ham_clear_tls_stream_write]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &mut self.side {
            Side::Client(t) => t.write(buf),
            Side::Server(t) => t.write(buf),
        }
    }

    // [@ANCHOR: ham_clear_tls_stream_flush]
    fn flush(&mut self) -> io::Result<()> {
        match &mut self.side {
            Side::Client(t) => t.flush(),
            Side::Server(t) => t.flush(),
        }
    }
}

// [@ANCHOR: ham_clear_tls_readme_doctests]
// Compile the Rust examples in the README as part of the documentation tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
