//! An ID is the SHA-256 fingerprint of the complete public key (DER SPKI).
//! The expected ID comes from the operator, never from the connection.

use console_core_filesystem_contract::{LinkResolution, open_nonblocking_read};
use console_operating_system_unix::LocalFileDescriptors;
use console_core_atomic_writes::{LocalFiles, create_private, filesystem, run_shared};
use console_core_bounded_reads::{bytes, run};
use ring::digest::{SHA256, digest};
use ring::rand::SystemRandom;
use ring::signature::Ed25519KeyPair;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{ring::sign::any_eddsa_type, verify_tls13_signature_with_raw_key};
use rustls::pki_types::{
  CertificateDer, PrivatePkcs8KeyDer, ServerName, SubjectPublicKeyInfoDer, UnixTime,
};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::sign::CertifiedKey;
use rustls::{
  CertificateError, DigitallySignedStruct, DistinguishedName, Error, SignatureScheme,
};
use std::fmt::{self, Write};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::str::FromStr;

use crate::Failure;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Fingerprint(String);

impl FromStr for Fingerprint {
  type Err = io::Error;

  fn from_str(text: &str) -> io::Result<Self> {
    (text.len() == 64).then_some(()).ok_or_else(|| {
      io::Error::new(io::ErrorKind::InvalidInput, "expected a 64-digit peer ID")
    })?;
    text
      .bytes()
      .all(|byte| byte.is_ascii_hexdigit())
      .then(|| Self(text.to_ascii_lowercase()))
      .ok_or_else(|| {
        io::Error::new(
          io::ErrorKind::InvalidInput,
          "expected a 64-digit hexadecimal peer ID",
        )
      })
  }
}

impl fmt::Display for Fingerprint {
  fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    out.write_str(&self.0)
  }
}

impl Fingerprint {
  fn of(public: &[u8]) -> Result<Self, Error> {
    let mut text = String::with_capacity(64);

    for byte in digest(&SHA256, public).as_ref() {
      write!(text, "{byte:02x}")
        .map_err(|_| Error::General(String::from("cannot format peer ID")))?;
    }

    Ok(Self(text))
  }

  fn check(&self, key: &CertificateDer<'_>, chain: &[CertificateDer<'_>]) -> Result<(), Error> {
    let actual = Self::of(key.as_ref())?;

    chain
      .is_empty()
      .then_some(())
      .ok_or(Error::InvalidCertificate(
        CertificateError::ApplicationVerificationFailure,
      ))?;
    (*self == actual)
      .then_some(())
      .ok_or(Error::InvalidCertificate(
        CertificateError::ApplicationVerificationFailure,
      ))
  }
}

pub struct Identity {
  pub id: Fingerprint,
  pub key: CertifiedKey,
}

impl Identity {
  pub fn check_payload(data: &[u8]) -> io::Result<()> {
    match Ed25519KeyPair::from_pkcs8(data) {
      Ok(_private_key) => Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "refusing to send a private device key",
      )),
      Err(_not_a_device_key) => Ok(()),
    }
  }

  pub fn create(at: &Path) -> Result<Self, Failure> {
    let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
      .map_err(|_| io::Error::other("could not generate a device key"))?;
    let identity = Self::from_key(PrivatePkcs8KeyDer::from(document.as_ref()))?;
    LocalFiles::run(create_private(at, document.as_ref()))?;

    Ok(identity)
  }

  pub fn load(at: &Path) -> Result<Self, Failure> {
    let file = LocalFileDescriptors::run(open_nonblocking_read(at, LinkResolution::Follow))?;
    let metadata = run_shared(filesystem::file_metadata(), &file)?;
    metadata
      .is_file()
      .then_some(())
      .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    (metadata.permissions().mode() & 0o077 == 0)
      .then_some(())
      .ok_or_else(|| {
        io::Error::new(
          io::ErrorKind::PermissionDenied,
          "expected an owner-only device key file",
        )
      })?;
    let encoded = run(file, bytes(512))?;

    Self::from_key(PrivatePkcs8KeyDer::from(encoded))
  }

  fn from_key(encoded: PrivatePkcs8KeyDer<'_>) -> Result<Self, Failure> {
    let signing = any_eddsa_type(&encoded)?;
    let public = signing.public_key().ok_or(Error::NoCertificatesPresented)?;
    let id = Fingerprint::of(public.as_ref())?;
    let raw = CertificateDer::from(public.as_ref().to_vec());

    Ok(Self {
      id,
      key: CertifiedKey::new(vec![raw], signing),
    })
  }
}

impl ServerCertVerifier for Fingerprint {
  fn requires_raw_public_keys(&self) -> bool {
    true
  }

  #[cfg_attr(
    dylint_lib = "explicit113_function_size",
    allow(
      explicit113_function_size,
      reason = "rustls requires all six parameters on ServerCertVerifier::verify_server_cert"
    )
  )]
  fn verify_server_cert(
    &self,
    key: &CertificateDer<'_>,
    chain: &[CertificateDer<'_>],
    _address: &ServerName<'_>,
    _ocsp: &[u8],
    _now: UnixTime,
  ) -> Result<ServerCertVerified, Error> {
    self.check(key, chain)?;

    Ok(ServerCertVerified::assertion())
  }

  fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
    vec![SignatureScheme::ED25519]
  }

  fn verify_tls12_signature(
    &self,
    _message: &[u8],
    _key: &CertificateDer<'_>,
    _signed: &DigitallySignedStruct,
  ) -> Result<HandshakeSignatureValid, Error> {
    Err(Error::General(String::from("Console requires TLS 1.3")))
  }

  fn verify_tls13_signature(
    &self,
    message: &[u8],
    key: &CertificateDer<'_>,
    signed: &DigitallySignedStruct,
  ) -> Result<HandshakeSignatureValid, Error> {
    let public = SubjectPublicKeyInfoDer::from(key.as_ref());
    let algorithms = rustls::crypto::ring::default_provider().signature_verification_algorithms;

    verify_tls13_signature_with_raw_key(message, &public, signed, &algorithms)
  }
}

impl ClientCertVerifier for Fingerprint {
  fn requires_raw_public_keys(&self) -> bool {
    true
  }

  fn root_hint_subjects(&self) -> &[DistinguishedName] {
    &[]
  }

  fn verify_client_cert(
    &self,
    key: &CertificateDer<'_>,
    chain: &[CertificateDer<'_>],
    _now: UnixTime,
  ) -> Result<ClientCertVerified, Error> {
    self.check(key, chain)?;

    Ok(ClientCertVerified::assertion())
  }

  fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
    ServerCertVerifier::supported_verify_schemes(self)
  }

  fn verify_tls12_signature(
    &self,
    message: &[u8],
    key: &CertificateDer<'_>,
    signed: &DigitallySignedStruct,
  ) -> Result<HandshakeSignatureValid, Error> {
    ServerCertVerifier::verify_tls12_signature(self, message, key, signed)
  }

  fn verify_tls13_signature(
    &self,
    message: &[u8],
    key: &CertificateDer<'_>,
    signed: &DigitallySignedStruct,
  ) -> Result<HandshakeSignatureValid, Error> {
    ServerCertVerifier::verify_tls13_signature(self, message, key, signed)
  }
}
