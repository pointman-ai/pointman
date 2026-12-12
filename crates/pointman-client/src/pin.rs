//! A board on your Wi-Fi: its core made its own certificate, so no authority vouches for it. Its pairing link carries
//! the key's pin (`sha256/` + base64 of SHA-256 over the certificate's DER SubjectPublicKeyInfo). A pinned client
//! trusts that key and no other: not the system's roots, not the address's name (it's an IP). A certificate renewed on
//! the same key keeps working. Another key is refused before anything is sent, as [`Error::KeyChanged`], and stays
//! refused: only pairing again trusts a new one.

use std::fmt;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout, TcpConnector, Transport,
};

use crate::Error;

/// `sha256/<base64>` of a DER certificate's key; None if it isn't shaped as a certificate.
pub fn pin_of(cert_der: &[u8]) -> Option<String> {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, spki(cert_der)?);
    Some(format!("sha256/{}", base64::engine::general_purpose::STANDARD.encode(digest.as_ref())))
}

/// The DER SubjectPublicKeyInfo inside a certificate: tbsCertificate's seventh field (after an optional version, the
/// serial, signature, issuer, validity and subject).
fn spki(d: &[u8]) -> Option<&[u8]> {
    let (_, cert) = element(d, 0, Some(0x30))?;
    let (_, tbs) = element(d, cert.start, Some(0x30))?;
    let mut i = tbs.start;
    if d.get(i) == Some(&0xA0) {
        i = element(d, i, Some(0xA0))?.0.end;
    }
    for _ in 0..5 {
        i = element(d, i, None)?.0.end;
    }
    let (all, _) = element(d, i, Some(0x30))?;
    (all.end <= tbs.end).then(|| &d[all])
}

/// The DER element at `i`: all of it and its contents. None if it runs past the end or isn't `tag`.
fn element(d: &[u8], i: usize, tag: Option<u8>) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let (&t, &first) = (d.get(i)?, d.get(i + 1)?);
    if tag.is_some_and(|want| want != t) {
        return None;
    }
    let (mut len, mut at) = (first as usize, i + 2);
    if first & 0x80 != 0 {
        let n = (first & 0x7f) as usize;
        if !(1..=4).contains(&n) {
            return None;
        }
        len = d.get(at..at + n)?.iter().fold(0, |l, &b| l << 8 | b as usize);
        at += n;
    }
    let end = at.checked_add(len).filter(|&e| e <= d.len())?;
    Some((i..end, at..end))
}

/// The verifier [`crate::Client::pinned`] uses, for a TLS config of the caller's own (the node's, which wraps it: the pin
/// for core's host, the system's roots for others). It trusts only `pin`'s key and checks the handshake's signature
/// with it (aws-lc-rs); another key fails the handshake with `InvalidCertificate(ApplicationVerificationFailure)`.
pub fn verifier(pin: &str) -> Arc<dyn ServerCertVerifier> {
    Pinned::new(pin)
}

/// Trusts the one key whose pin it holds, checking the handshake's signature with it; remembers another key it was
/// shown, so the caller can say the key changed rather than that the network failed.
pub(crate) struct Pinned {
    pin: String,
    provider: Arc<CryptoProvider>,
    seen: Mutex<Option<String>>,
}

impl fmt::Debug for Pinned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pinned").field("pin", &self.pin).finish()
    }
}

impl Pinned {
    pub(crate) fn new(pin: &str) -> Arc<Pinned> {
        Arc::new(Pinned {
            pin: pin.trim().to_string(),
            provider: Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
            seen: Mutex::new(None),
        })
    }

    /// The TLS settings that trust only this key (TLS 1.2 and 1.3, the post-quantum key exchange first).
    pub(crate) fn config(self: &Arc<Self>) -> Result<Arc<ClientConfig>, Error> {
        let config = ClientConfig::builder_with_provider(self.provider.clone())
            .with_safe_default_protocol_versions()
            .map_err(|e| Error::Request(e.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(self.clone())
            .with_no_client_auth();
        Ok(Arc::new(config))
    }

    /// [`Error::KeyChanged`] if `base` has shown another key than the pinned one.
    pub(crate) fn changed(&self, base: &str) -> Option<Error> {
        let seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner).clone()?;
        Some(Error::KeyChanged(format!(
            "{base} answered with another key ({seen}) than the one it was paired with ({}): nothing was sent. Pair again.",
            self.pin
        )))
    }
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let got = pin_of(end_entity).unwrap_or_else(|| "an unreadable certificate".into());
        if got == self.pin {
            return Ok(ServerCertVerified::assertion());
        }
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(got);
        Err(rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure))
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct)
        -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct)
        -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// A ureq agent whose https trusts only `pinned`'s key (ureq's own TLS settings take no verifier of ours).
pub(crate) fn agent(pinned: &Arc<Pinned>, config: ureq::config::Config) -> Result<ureq::Agent, Error> {
    let tls = TlsOnly(pinned.config()?);
    Ok(ureq::Agent::with_parts(config, ().chain(TcpConnector::default()).chain(tls), DefaultResolver::default()))
}

/// The same for a caller holding only the pin (the node's CLI `Core`, which talks to core's host alone).
pub fn agent_for(pin: &str, config: ureq::config::Config) -> Result<ureq::Agent, Error> {
    agent(&Pinned::new(pin), config)
}

/// TLS over the TCP connection with `0`'s settings (ureq's RustlsConnector, with our verifier).
struct TlsOnly(Arc<ClientConfig>);

impl fmt::Debug for TlsOnly {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TlsOnly")
    }
}

impl<In: Transport> Connector<In> for TlsOnly {
    type Out = Either<In, TlsTransport>;

    fn connect(&self, details: &ConnectionDetails, chained: Option<In>) -> Result<Option<Self::Out>, ureq::Error> {
        let Some(transport) = chained else { return Ok(None) };
        if !details.needs_tls() || transport.is_tls() {
            return Ok(Some(Either::A(transport)));
        }
        let host = details.uri.host().unwrap_or_default().trim_start_matches('[').trim_end_matches(']');
        let name = ServerName::try_from(host.to_string()).map_err(|_| ureq::Error::Tls("not a host TLS can name"))?;
        let mut conn = ClientConnection::new(self.0.clone(), name)?;
        let mut sock = Io { t: transport.boxed(), timeout: details.timeout };
        conn.complete_io(&mut sock)?;
        let buffers = LazyBuffers::new(details.config.input_buffer_size(), details.config.output_buffer_size());
        Ok(Some(Either::B(TlsTransport { buffers, stream: StreamOwned { conn, sock } })))
    }
}

struct TlsTransport {
    buffers: LazyBuffers,
    stream: StreamOwned<ClientConnection, Io>,
}

/// The TCP transport as Read and Write for rustls (ureq's TransportAdapter, whose constructor differs between the
/// ureq versions the workspaces lock).
struct Io {
    t: Box<dyn Transport>,
    timeout: NextTimeout,
}

impl Read for Io {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.t.maybe_await_input(self.timeout).map_err(|e| e.into_io())?;
        let input = self.t.buffers().input();
        let n = buf.len().min(input.len());
        buf[..n].copy_from_slice(&input[..n]);
        self.t.buffers().input_consume(n);
        Ok(n)
    }
}

impl Write for Io {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let output = self.t.buffers().output();
        let n = buf.len().min(output.len());
        output[..n].copy_from_slice(&buf[..n]);
        self.t.transmit_output(n, self.timeout).map_err(|e| e.into_io())?;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl fmt::Debug for TlsTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TlsTransport")
    }
}

impl Transport for TlsTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.stream.sock.timeout = timeout;
        let output = &self.buffers.output()[..amount];
        self.stream.write_all(output)?;
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.stream.sock.timeout = timeout;
        let input = self.buffers.input_append_buf();
        let amount = self.stream.read(input)?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        self.stream.sock.t.is_open()
    }

    fn is_tls(&self) -> bool {
        true
    }
}
