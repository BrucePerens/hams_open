// SPDX-License-Identifier: AGPL-3.0-or-later
//! Connections: the certificate exchange before the SSH version strings, then russh with cipher `none` only, then the
//! station identification (47 CFR 97.119).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use russh::keys::{
    Algorithm, EcdsaCurve, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
};
use russh::{
    client, server, Channel, ChannelId, ChannelMsg, ChannelStream, Disconnect, MethodKind,
    MethodSet, Preferred,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::trust::{account, Peer, Role, Trust, MAX_CHAIN};
use crate::{Error, Identity};

// [@ANCHOR: ham_clear_ssh_config]
/// Settings. The defaults are what HAM-0004 asks for.
#[derive(Clone, Debug)]
pub struct Config {
    /// How often `DE <call>` is sent. 540 s (nine minutes) by default; longer than 600 s is cut to 600 s.
    pub id_interval: Duration,
    /// The call sent in `DE <call>` when it is not the certificate's: a club station's call (HAM-0004 "Station
    /// identification"). `None` uses the certificate's.
    pub station_call: Option<String>,
    /// Limit on the whole connection setup. Raise it for a very slow radio link.
    pub handshake_timeout: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            id_interval: Duration::from_secs(540),
            station_call: None,
            handshake_timeout: Duration::from_secs(120),
        }
    }
}

// [@ANCHOR: ham_clear_ssh_expected_server]
/// Which certificate the server must present.
#[derive(Clone, Debug)]
pub enum ExpectedServer {
    /// HAM-0004: a server certificate (server authentication) naming this host name or IP address. What a hams node presents.
    Name(String),
    /// Station to station: any verified certificate, member or server, carrying this callsign. For a program that serves with
    /// its operator's member certificate. An extension to HAM-0004; the `hams-ssh` client does not accept such a server.
    Callsign(String),
}

// [@ANCHOR: ham_clear_ssh_algorithms]
fn preferred() -> Preferred {
    use russh::{cipher, compression, kex, mac};
    let mut p = Preferred::DEFAULT;
    p.kex = Cow::Borrowed(&[
        kex::CURVE25519,
        kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
        kex::EXTENSION_OPENSSH_STRICT_KEX_AS_SERVER,
    ]);
    p.key = Cow::Borrowed(&[
        Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        },
        Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP384,
        },
    ]);
    p.cipher = Cow::Borrowed(&[cipher::NONE]);
    p.mac = Cow::Borrowed(&[mac::HMAC_SHA256]);
    p.compression = Cow::Borrowed(&[compression::NONE]);
    p
}

/// Our SSH version line. It is sent with the chain, in one write: two ends that each waited for the other's version line before
/// sending their own would wait for ever.
const SSH_ID: &str = "SSH-2.0-ham_clear_ssh_0.1";

// [@ANCHOR: ham_clear_ssh_exchange]
/// Sends our chain as lines before the SSH version string (RFC 4253 4.2), collects the peer's, and returns it with the peer's
/// version line, which the SSH layer still has to read. Reads one byte at a time so that nothing after that line is consumed.
async fn exchange_chains<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    own: &str,
) -> Result<(String, Vec<u8>), Error> {
    stream
        .write_all(format!("{own}{SSH_ID}\r\n").as_bytes())
        .await?;
    stream.flush().await?;
    let mut chain = String::new();
    for _ in 0..200 {
        let mut line = Vec::new();
        loop {
            let b = stream.read_u8().await?;
            line.push(b);
            if b == b'\n' {
                break;
            }
            if line.len() > 255 {
                return Err(Error::Refused(
                    "over-long line before the SSH version".into(),
                ));
            }
        }
        if line.starts_with(b"SSH-") {
            return Ok((chain, line));
        }
        let text = String::from_utf8_lossy(&line);
        chain.push_str(text.trim_end());
        chain.push('\n');
        if chain.len() > MAX_CHAIN {
            return Err(Error::Refused(
                "the presented certificate chain is too long".into(),
            ));
        }
    }
    Err(Error::Refused(
        "too many lines before the SSH version".into(),
    ))
}

// [@ANCHOR: ham_clear_ssh_replay]
/// Reads `replay` (the peer's version line) and then the stream. Writes drop the version line that russh sends first, since
/// [`exchange_chains`] already sent it.
struct Replay<S> {
    replay: std::io::Cursor<Vec<u8>>,
    sent: std::io::Cursor<Vec<u8>>,
    stream: S,
}

impl<S> Replay<S> {
    fn new(version: Vec<u8>, stream: S) -> Self {
        Replay {
            replay: std::io::Cursor::new(version),
            sent: std::io::Cursor::new(format!("{SSH_ID}\r\n").into_bytes()),
            stream,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Replay<S> {
    // [@ANCHOR: ham_clear_ssh_replay_read]
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let at = self.replay.position() as usize;
        let rest = self.replay.get_ref().get(at..).unwrap_or_default();
        if !rest.is_empty() {
            let n = rest.len().min(buf.remaining());
            buf.put_slice(&rest[..n]);
            self.replay.set_position((at + n) as u64);
            return std::task::Poll::Ready(Ok(()));
        }
        std::pin::Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Replay<S> {
    // [@ANCHOR: ham_clear_ssh_replay_write]
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        let at = self.sent.position() as usize;
        let rest = self.sent.get_ref().get(at..).unwrap_or_default();
        if !rest.is_empty() && !buf.is_empty() {
            let n = rest.len().min(buf.len());
            if rest[..n] != buf[..n] {
                return std::task::Poll::Ready(Err(std::io::Error::other(
                    "unexpected SSH version line",
                )));
            }
            self.sent.set_position((at + n) as u64);
            return std::task::Poll::Ready(Ok(n));
        }
        std::pin::Pin::new(&mut self.stream).poll_write(cx, buf)
    }
    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

fn id_interval(config: &Config) -> Duration {
    config
        .id_interval
        .clamp(Duration::from_secs(1), Duration::from_secs(600))
}

fn identification(identity: &Identity, config: &Config) -> String {
    format!(
        "DE {}",
        config
            .station_call
            .as_deref()
            .unwrap_or(identity.callsign())
    )
}

// ---------------------------------------------------------------------------------------------- client

// [@ANCHOR: ham_clear_ssh_client_handler]
struct ClientHandler {
    key: PublicKey,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        offered: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(
            matches!(offered, PublicKeyOrCertificate::PublicKey { key, .. } if key.key_data() == self.key.key_data()),
        )
    }
}

// [@ANCHOR: ham_clear_ssh_client]
/// A connection to a server whose certificate and callsign have been verified.
pub struct Client {
    handle: Arc<client::Handle<ClientHandler>>,
    server: Peer,
    message: String,
    identify: tokio::task::JoinHandle<()>,
}

// [@ANCHOR: ham_clear_ssh_output]
/// The result of [`Client::exec`].
#[derive(Debug, Default)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// `None` when the server sent no exit status.
    pub status: Option<u32>,
}

// [@ANCHOR: ham_clear_ssh_connect]
/// Connects over TCP to `host`, which must be a name or address in the server's certificate. `port` is usually [`crate::PORT`].
pub async fn connect(
    identity: &Identity,
    trust: &Trust,
    host: &str,
    port: u16,
    config: &Config,
) -> Result<Client, Error> {
    let stream = tokio::time::timeout(
        config.handshake_timeout,
        tokio::net::TcpStream::connect((host, port)),
    )
    .await
    .map_err(|_| Error::Io(std::io::ErrorKind::TimedOut.into()))??;
    connect_stream(
        identity,
        trust,
        stream,
        ExpectedServer::Name(host.to_string()),
        config,
    )
    .await
}

// [@ANCHOR: ham_clear_ssh_connect_stream]
/// Connects over any reliable byte stream (TCP, a serial link, an AX.25 connection, a pipe).
pub async fn connect_stream<S>(
    identity: &Identity,
    trust: &Trust,
    mut stream: S,
    expect: ExpectedServer,
    config: &Config,
) -> Result<Client, Error>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let trust = trust.with_helpers(&identity.authorities);
    let setup = async {
        let (chain, version) = exchange_chains(&mut stream, &identity.chain_pem).await?;
        let server = match &expect {
            ExpectedServer::Name(name) => {
                let peer = trust.verify(&chain, Role::Server)?;
                if !peer.names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                    return Err(Error::Refused(format!(
                        "{name} is not a name of the certificate of {}",
                        peer.callsign
                    )));
                }
                peer
            }
            ExpectedServer::Callsign(call) => {
                let peer = trust
                    .verify(&chain, Role::Server)
                    .or_else(|_| trust.verify(&chain, Role::Client))?;
                if !peer.callsign.eq_ignore_ascii_case(call) {
                    return Err(Error::Refused(format!(
                        "expected {call}, the server is {}",
                        peer.callsign
                    )));
                }
                peer
            }
        };
        let mut russh_config = client::Config::default();
        russh_config.client_id = russh::SshId::Standard(SSH_ID.into());
        russh_config.preferred = preferred();
        russh_config.inactivity_timeout = None;
        russh_config.nodelay = true;
        let handler = ClientHandler {
            key: server.key.clone(),
        };
        let replay = Replay::new(version, stream);
        let mut handle = client::connect_stream(Arc::new(russh_config), replay, handler).await?;
        let key = PrivateKeyWithHashAlg::new(Arc::new(identity.key.clone()), None);
        if !handle
            .authenticate_publickey(account(identity.callsign()), key)
            .await?
            .success()
        {
            return Err(Error::Refused("the server refused our certificate".into()));
        }
        Ok((Arc::new(handle), server))
    };
    let (handle, server) = tokio::time::timeout(config.handshake_timeout, setup)
        .await
        .map_err(|_| Error::Io(std::io::ErrorKind::TimedOut.into()))??;
    let (sender, interval, message) = (
        handle.clone(),
        id_interval(config),
        identification(identity, config),
    );
    let ours = message.clone();
    let identify = tokio::spawn(async move {
        let mut tick = tokio::time::interval(interval);
        loop {
            tick.tick().await;
            if sender.send_debug(message.clone()).await.is_err() {
                break;
            }
        }
    });
    Ok(Client {
        handle,
        server,
        message: ours,
        identify,
    })
}

impl Client {
    /// The verified server.
    pub fn server(&self) -> &Peer {
        &self.server
    }

    async fn channel(&self) -> Result<Channel<client::Msg>, Error> {
        Ok(self.handle.channel_open_session().await?)
    }

    // [@ANCHOR: ham_clear_ssh_client_exec]
    /// Runs one command and collects its output.
    pub async fn exec(&self, command: &str) -> Result<Output, Error> {
        let mut channel = self.channel().await?;
        channel.exec(true, command).await?;
        let mut out = Output::default();
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => out.stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => out.stderr.extend_from_slice(&data),
                ChannelMsg::ExitStatus { exit_status } => out.status = Some(exit_status),
                ChannelMsg::Failure => {
                    return Err(Error::Refused(
                        "the server would not run the command".into(),
                    ))
                }
                _ => {}
            }
        }
        Ok(out)
    }

    // [@ANCHOR: ham_clear_ssh_client_shell]
    /// Opens a session with no command (the server's shell, or whatever the server does with it) as a byte stream.
    pub async fn shell(&self) -> Result<ChannelStream<client::Msg>, Error> {
        let channel = self.channel().await?;
        channel.request_shell(true).await?;
        Ok(channel.into_stream())
    }

    // [@ANCHOR: ham_clear_ssh_client_close]
    /// Ends the connection; the disconnect message carries `DE <call>`.
    pub async fn close(self) -> Result<(), Error> {
        self.handle
            .disconnect(Disconnect::ByApplication, &self.message, "")
            .await?;
        // Give the connection task the chance to write it before the caller's runtime ends.
        for _ in 0..500 {
            if self.handle.is_closed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.identify.abort();
    }
}

// ---------------------------------------------------------------------------------------------- server

// [@ANCHOR: ham_clear_ssh_server_handler]
struct ServerHandler {
    peer: Peer,
    message: String,
    interval: Duration,
    channels: HashMap<ChannelId, Channel<server::Msg>>,
    open: Arc<AtomicUsize>,
    sessions: mpsc::UnboundedSender<Session>,
}

impl ServerHandler {
    // [@ANCHOR: ham_clear_ssh_server_login_ok]
    fn login_ok(&self, user: &str, key: &PublicKey) -> server::Auth {
        if user == self.peer.account() && key.key_data() == self.peer.key.key_data() {
            server::Auth::Accept
        } else {
            server::Auth::reject()
        }
    }

    // [@ANCHOR: ham_clear_ssh_server_start]
    fn start(
        &mut self,
        id: ChannelId,
        command: Option<Vec<u8>>,
        session: &mut server::Session,
    ) -> Result<(), russh::Error> {
        let Some(channel) = self.channels.remove(&id) else {
            return session.channel_failure(id);
        };
        session.channel_success(id)?;
        self.open.fetch_add(1, Ordering::SeqCst);
        let _ = self.sessions.send(Session {
            command,
            stream: channel.into_stream(),
            id,
            handle: session.handle(),
            open: self.open.clone(),
            message: self.message.clone(),
        });
        Ok(())
    }
}

impl server::Handler for ServerHandler {
    type Error = russh::Error;

    async fn auth_publickey_offered(
        &mut self,
        user: &str,
        offer: server::PublicKeyOffer<'_>,
    ) -> Result<server::Auth, Self::Error> {
        Ok(self.login_ok(user, offer.public_key))
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth, Self::Error> {
        Ok(self.login_ok(user, key.public_key))
    }

    // [@ANCHOR: ham_clear_ssh_server_identify]
    async fn auth_succeeded(&mut self, session: &mut server::Session) -> Result<(), Self::Error> {
        let (handle, message, interval) = (session.handle(), self.message.clone(), self.interval);
        // Ends by itself when the connection is gone.
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(interval);
            loop {
                tick.tick().await;
                if handle.send_debug(message.clone()).await.is_err() {
                    break;
                }
            }
        });
        Ok(())
    }

    // [@ANCHOR: ham_clear_ssh_server_channel_open]
    async fn channel_open_session(
        &mut self,
        channel: Channel<server::Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        id: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        // No terminal is allocated here; an application that needs one has to provide it.
        session.channel_failure(id)
    }

    async fn shell_request(
        &mut self,
        id: ChannelId,
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.start(id, None, session)
    }

    async fn exec_request(
        &mut self,
        id: ChannelId,
        data: &[u8],
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.start(id, Some(data.to_vec()), session)
    }
}

// [@ANCHOR: ham_clear_ssh_session]
/// One session a client asked for. This library runs no program: `command` and `stream` are the application's to serve.
pub struct Session {
    /// The command line the client sent, or `None` for a shell request.
    pub command: Option<Vec<u8>>,
    /// What the client types (read) and what it sees (write).
    pub stream: ChannelStream<server::Msg>,
    id: ChannelId,
    handle: server::Handle,
    open: Arc<AtomicUsize>,
    message: String,
}

impl Session {
    // [@ANCHOR: ham_clear_ssh_session_exit]
    /// Sends the exit status and closes the session. When it was the last one open, the connection ends with `DE <call>`,
    /// as `hams-dropbear` does.
    pub async fn exit(mut self, status: u32) -> Result<(), Error> {
        self.stream.flush().await?;
        let gone = |_| Error::Ssh(russh::Error::SendError);
        self.handle
            .exit_status_request(self.id, status)
            .await
            .map_err(|()| gone(()))?;
        self.handle.eof(self.id).await.map_err(|()| gone(()))?;
        self.handle.close(self.id).await.map_err(|()| gone(()))?;
        if self.open.fetch_sub(1, Ordering::SeqCst) == 1 {
            let _ = self
                .handle
                .disconnect(
                    Disconnect::ByApplication,
                    self.message.clone(),
                    String::new(),
                )
                .await;
        }
        Ok(())
    }
}

// [@ANCHOR: ham_clear_ssh_connection]
/// An accepted connection from a verified, logged-in client.
pub struct Connection {
    client: Peer,
    sessions: mpsc::UnboundedReceiver<Session>,
    handle: server::Handle,
    message: String,
}

// [@ANCHOR: ham_clear_ssh_accept]
/// Serves one connection on any reliable byte stream. Accept it from your own listener and call this in its own task. A client
/// whose certificate does not verify is refused here, before any SSH traffic.
pub async fn accept<S>(
    identity: &Identity,
    trust: &Trust,
    mut stream: S,
    config: &Config,
) -> Result<Connection, Error>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let trust = trust.with_helpers(&identity.authorities);
    let setup = async {
        let (chain, version) = exchange_chains(&mut stream, &identity.chain_pem).await?;
        let peer = trust.verify(&chain, Role::Client)?;
        let mut russh_config = server::Config::default();
        russh_config.server_id = russh::SshId::Standard(SSH_ID.into());
        russh_config.preferred = preferred();
        russh_config.keys = vec![identity.key.clone()];
        russh_config.methods = MethodSet::from(&[MethodKind::PublicKey][..]);
        russh_config.auth_rejection_time = Duration::from_secs(1);
        russh_config.auth_rejection_time_initial = Some(Duration::ZERO);
        russh_config.inactivity_timeout = None;
        russh_config.nodelay = true;
        let (tx, rx) = mpsc::unbounded_channel();
        let message = identification(identity, config);
        let handler = ServerHandler {
            peer: peer.clone(),
            message: message.clone(),
            interval: id_interval(config),
            channels: HashMap::new(),
            open: Arc::new(AtomicUsize::new(0)),
            sessions: tx,
        };
        let replay = Replay::new(version, stream);
        let running = server::run_stream(Arc::new(russh_config), replay, handler).await?;
        let handle = running.handle();
        // Drives the connection; the session queue closes when it ends.
        tokio::spawn(running);
        Ok::<_, Error>(Connection {
            client: peer,
            sessions: rx,
            handle,
            message,
        })
    };
    tokio::time::timeout(config.handshake_timeout, setup)
        .await
        .map_err(|_| Error::Io(std::io::ErrorKind::TimedOut.into()))?
}

impl Connection {
    /// The verified client. Its callsign is also the SSH login name ([`Peer::account`]).
    pub fn client(&self) -> &Peer {
        &self.client
    }

    /// The next session the client opens, or `None` when the connection has ended. Login is proven before the first one.
    pub async fn next_session(&mut self) -> Option<Session> {
        self.sessions.recv().await
    }

    /// Ends the connection; the disconnect message carries `DE <call>`.
    pub async fn close(self) -> Result<(), Error> {
        let _ = self
            .handle
            .disconnect(
                Disconnect::ByApplication,
                self.message.clone(),
                String::new(),
            )
            .await;
        Ok(())
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
