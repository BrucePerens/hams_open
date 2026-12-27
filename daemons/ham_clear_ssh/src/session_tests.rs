// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a peer that does not follow the rules gets from our server: only public-key login, only cipher `none` with a MAC, and
//! only with strict key exchange. Throwaway keys and CA, in memory.
// Tests [@ANCHOR: ham_clear_ssh_identity]
// Tests [@ANCHOR: ham_clear_ssh_identity_from_pem]
// Tests [@ANCHOR: ham_clear_ssh_decode_key]
// Tests [@ANCHOR: ham_clear_ssh_error_display]
// Tests [@ANCHOR: ham_clear_ssh_trust]
// Tests [@ANCHOR: ham_clear_ssh_to_pem]
// Tests [@ANCHOR: ham_clear_ssh_cert_parse]
// Tests [@ANCHOR: ham_clear_ssh_trust_from_bundle]
// Tests [@ANCHOR: ham_clear_ssh_trust_add_ca]
// Tests [@ANCHOR: ham_clear_ssh_peer]
// Tests [@ANCHOR: ham_clear_ssh_algorithms]
// Tests [@ANCHOR: ham_clear_ssh_exchange]
// Tests [@ANCHOR: ham_clear_ssh_replay_read]
// Tests [@ANCHOR: ham_clear_ssh_replay_write]
// Tests [@ANCHOR: ham_clear_ssh_accept]
// Tests [@ANCHOR: ham_clear_ssh_server_login_ok]
// Tests [@ANCHOR: ham_clear_ssh_server_identify]

use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair,
};
use russh::client::KeyboardInteractiveAuthResponse;
use russh::{cipher, kex, mac};
use tokio::io::DuplexStream;

use super::*;

fn stations() -> (Trust, Identity, Identity) {
    let mut ca = CertificateParams::default();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.distinguished_name
        .push(DnType::CommonName, "Throwaway Root");
    let ca = CertifiedIssuer::self_signed(ca, KeyPair::generate().unwrap()).unwrap();
    let station = |call: &str| {
        let mut params = CertificateParams::default();
        params.distinguished_name.push(
            DnType::CustomDnType(vec![1, 3, 6, 1, 4, 1, 66926, 1, 1]),
            call,
        );
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        let key = KeyPair::generate().unwrap();
        let cert = params.signed_by(&key, &ca).unwrap();
        Identity::from_pem(&cert.pem(), &key.serialize_pem(), None).unwrap()
    };
    (
        Trust::from_bundle(&ca.pem()).unwrap(),
        station("W1AW"),
        station("K6BP"),
    )
}

/// Starts our server and returns a russh client, offering `preferred`, that has presented a good certificate.
async fn raw_client(
    preferred: Preferred,
) -> (
    Result<client::Handle<ClientHandler>, russh::Error>,
    Identity,
) {
    let (trust, node, member) = stations();
    let (near, mut far): (DuplexStream, DuplexStream) = tokio::io::duplex(65536);
    let key = node.key.public_key().clone();
    tokio::spawn(async move {
        if let Ok(mut connection) = accept(&node, &trust, near, &Config::default()).await {
            while connection.next_session().await.is_some() {}
        }
    });
    let (_, version) = exchange_chains(&mut far, &member.chain_pem).await.unwrap();
    let mut config = client::Config::default();
    config.client_id = russh::SshId::Standard(SSH_ID.into());
    config.preferred = preferred;
    let handle = client::connect_stream(
        Arc::new(config),
        Replay::new(version, far),
        ClientHandler { key },
    )
    .await;
    (handle, member)
}

#[tokio::test]
async fn only_public_key_login_is_accepted() {
    let (handle, member) = raw_client(preferred()).await;
    let mut handle = handle.unwrap();
    let only_public_key = MethodSet::from(&[MethodKind::PublicKey][..]);
    match handle
        .authenticate_password("k6bp", "hunter2")
        .await
        .unwrap()
    {
        client::AuthResult::Failure {
            remaining_methods, ..
        } => assert_eq!(remaining_methods, only_public_key),
        client::AuthResult::Success => panic!("a password logged in"),
    }
    match handle
        .authenticate_keyboard_interactive_start("k6bp", None)
        .await
        .unwrap()
    {
        KeyboardInteractiveAuthResponse::Failure {
            remaining_methods, ..
        } => assert_eq!(remaining_methods, only_public_key),
        other => panic!("keyboard-interactive went further: {other:?}"),
    }
    assert!(!handle.authenticate_none("k6bp").await.unwrap().success());
    // The control: the same connection, with the certificate's key.
    let key = PrivateKeyWithHashAlg::new(Arc::new(member.key.clone()), None);
    assert!(handle
        .authenticate_publickey("k6bp", key)
        .await
        .unwrap()
        .success());
}

#[tokio::test]
async fn an_encrypting_cipher_cannot_be_negotiated() {
    let mut offered = preferred();
    offered.cipher = Cow::Borrowed(&[cipher::CHACHA20_POLY1305, cipher::AES_256_CTR]);
    assert!(raw_client(offered).await.0.is_err());
}

#[tokio::test]
async fn cipher_none_without_a_mac_is_refused() {
    let mut offered = preferred();
    offered.mac = Cow::Borrowed(&[mac::NONE]);
    assert!(raw_client(offered).await.0.is_err());
}

#[tokio::test]
async fn a_peer_without_strict_key_exchange_is_refused() {
    let mut offered = preferred();
    offered.kex = Cow::Borrowed(&[kex::CURVE25519]);
    assert!(raw_client(offered).await.0.is_err());
}

/// The file hams.com downloads: certificate, authorities and key in one PEM. Its root is not sent to the peer.
#[test]
fn one_pem_file_loads_and_its_root_is_not_sent() {
    let mut ca = CertificateParams::default();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca.distinguished_name
        .push(DnType::CommonName, "Throwaway Root");
    let ca = CertifiedIssuer::self_signed(ca, KeyPair::generate().unwrap()).unwrap();
    let mut params = CertificateParams::default();
    params.distinguished_name.push(
        DnType::CustomDnType(vec![1, 3, 6, 1, 4, 1, 66926, 1, 1]),
        "K6BP/7",
    );
    let key = KeyPair::generate().unwrap();
    let cert = params.signed_by(&key, &ca).unwrap();
    let pem = format!("{}{}{}", cert.pem(), ca.pem(), key.serialize_pem());
    let identity = Identity::from_pem(&pem, &pem, None).unwrap();
    assert_eq!(identity.callsign(), "K6BP/7");
    assert_eq!(identity.chain_pem.matches("BEGIN CERTIFICATE").count(), 1);
    assert!(Trust::hams().is_ok());
}
