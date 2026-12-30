// SPDX-License-Identifier: AGPL-3.0-or-later
//! The smallest server and client.
//!   clear_ssh serve  CERT KEY CA_BUNDLE CRL LISTEN_ADDR:PORT
//!   clear_ssh run    CERT KEY CA_BUNDLE CRL HOST PORT COMMAND
//!   clear_ssh call   CERT KEY CA_BUNDLE CRL HOST PORT SERVER_CALLSIGN COMMAND
//! CERT and KEY may both be the one PEM file hams.com downloads; CA_BUNDLE may be `hams`; CRL may name a file that is absent.
//! The server runs no programs: it answers each command with a greeting that names the caller.

use std::path::Path;

use ham_clear_ssh::{accept, connect, connect_stream, Config, ExpectedServer, Identity, Trust};
use tokio::io::AsyncWriteExt;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let [mode, cert, key, bundle, crl, rest @ ..] = args.as_slice() else {
        return Err("usage: clear_ssh serve|run|call CERT KEY CA_BUNDLE CRL ...".into());
    };
    let identity = Identity::load(cert, key, None)?;
    let mut trust = if *bundle == "hams" {
        Trust::hams()?
    } else {
        Trust::load(bundle, None)?
    };
    if Path::new(crl).exists() {
        trust.add_crls(&std::fs::read_to_string(crl)?)?;
    }
    let mut config = Config::default();
    if let Ok(seconds) = std::env::var("HAMS_SSH_ID_SECONDS") {
        config.id_interval = std::time::Duration::from_secs(seconds.parse()?);
    }
    match (*mode, rest) {
        ("serve", [listen]) => {
            let listener = tokio::net::TcpListener::bind(listen).await?;
            eprintln!("{} listening on {listen}", identity.callsign());
            loop {
                let (stream, from) = listener.accept().await?;
                let (identity, trust, config) = (identity.clone(), trust.clone(), config.clone());
                tokio::spawn(async move {
                    let mut connection = match accept(&identity, &trust, stream, &config).await {
                        Ok(c) => c,
                        Err(e) => return eprintln!("{from}: {e}"),
                    };
                    let call = connection.client().callsign.clone();
                    while let Some(mut session) = connection.next_session().await {
                        let command = String::from_utf8_lossy(
                            session.command.as_deref().unwrap_or(b"(shell)"),
                        )
                        .into_owned();
                        eprintln!("{call} from {from}: {command}");
                        let reply = format!("Hello {call}, you asked for: {command}\n");
                        if session.stream.write_all(reply.as_bytes()).await.is_ok() {
                            let _ = session.exit(0).await;
                        }
                    }
                });
            }
        }
        ("run", [host, port, command]) => {
            let client = connect(&identity, &trust, host, port.parse()?, &config).await?;
            run(client, command).await
        }
        ("call", [host, port, callsign, command]) => {
            let stream = tokio::net::TcpStream::connect((*host, port.parse()?)).await?;
            let expect = ExpectedServer::Callsign(callsign.to_string());
            run(
                connect_stream(&identity, &trust, stream, expect, &config).await?,
                command,
            )
            .await
        }
        _ => Err("usage: see the top of examples/clear_ssh.rs".into()),
    }
}

async fn run(
    client: ham_clear_ssh::Client,
    command: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    eprintln!("connected to {}", client.server().callsign);
    let out = client.exec(command).await?;
    let (mut stdout, mut stderr) = (tokio::io::stdout(), tokio::io::stderr());
    stdout.write_all(&out.stdout).await?;
    stderr.write_all(&out.stderr).await?;
    client.close().await?;
    // tokio writes on another thread and `exit` does not wait for it: without the flush the output can be lost.
    stdout.flush().await?;
    stderr.flush().await?;
    std::process::exit(out.status.unwrap_or(255) as i32)
}
