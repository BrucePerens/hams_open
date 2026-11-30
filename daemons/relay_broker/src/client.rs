// SPDX-License-Identifier: AGPL-3.0-or-later
//! The client side: one request, one response, optionally one descriptor. This is what the
//! relay's workers would link; today it serves the tests and the example client.

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::transport::{recv_frame, send_frame, set_timeouts};
use crate::wire::{Request, Response};

// [@ANCHOR: relay_broker_client_call]
/// Sends `req` on `stream` and waits for the answer. The descriptor, if any, is the opened
/// device. A response that does not parse is `InvalidData`.
pub fn call(stream: &UnixStream, req: &Request) -> io::Result<(Response, Option<OwnedFd>)> {
    let fd = stream.as_fd();
    let _ = set_timeouts(fd);
    send_frame(fd, &req.encode(), None)?;
    let (body, mut fds) = recv_frame(fd)?;
    let resp = Response::decode(&body)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("response: {e:?}")))?;
    let passed = if matches!(resp, Response::Opened) {
        fds.pop()
    } else {
        None
    };
    Ok((resp, passed))
}

// [@ANCHOR: relay_broker_client_default_server_uids]
/// The accounts a broker socket may be served by when the caller names none: root. A
/// socket-activated broker (`packaging/systemd`) has its listener made by systemd, so the
/// credentials a client reads are root's even though the service itself runs as an unprivileged
/// account; a broker started directly by a service account needs that account named.
pub const DEFAULT_SERVER_UIDS: &[u32] = &[0];

// [@ANCHOR: relay_broker_client_verify_server]
/// Checks who is behind the connected socket `stream` before anything is sent on it: the peer
/// credentials (`SO_PEERCRED`, set by the kernel when the listener was created) must name one of
/// `expected_uids`. The broker authenticates the client; this is the other direction, so a process
/// that took over the socket path cannot answer `ListDevices`, `ProvisionGroups` or `OpenDevice`
/// (with a descriptor of its choice) and the relay does not depend on the installer making the
/// socket's directory root-only. An empty `expected_uids` permits no one. The refusal is
/// `PermissionDenied`; a failure to read the credentials is returned as it came.
pub fn verify_server(stream: &UnixStream, expected_uids: &[u32]) -> io::Result<()> {
    let cred = crate::os::socket_peer(stream.as_fd())?;
    if expected_uids.contains(&cred.uid) {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "the broker socket is served by uid {}, which is not an expected broker account",
            cred.uid
        ),
    ))
}

// [@ANCHOR: relay_broker_client_connect_and_call]
/// Connects to the broker socket at `path`, checks that [`DEFAULT_SERVER_UIDS`] (root) stands
/// behind it, and performs one call. Use [`connect_and_call_as`] when the broker is started by
/// another account.
pub fn connect_and_call(path: &Path, req: &Request) -> io::Result<(Response, Option<OwnedFd>)> {
    connect_and_call_as(path, req, DEFAULT_SERVER_UIDS)
}

// [@ANCHOR: relay_broker_client_unmapped_root_serves]
/// The user-namespace case. A `systemd --user` service with sandbox directives (`ProtectSystem=`, ...) runs in a user namespace
/// that maps only its own uid, so root, and every other uid not mapped, reads as the overflow uid (65534) in `SO_PEERCRED` and
/// in `stat`. The uid alone cannot name root there, so the location decides: root is expected, root is not mapped in this
/// namespace (`uid_map`), the peer reads as the overflow uid, and the socket and its directory read as overflow-owned too and
/// (the directory is not writable by group or others), so only an unmapped account (root, since the installer made them) can have put the
/// socket there. `uid_map` is the text of `/proc/self/uid_map`; `node_modes` are `(uid, mode)` of the socket's directory and of the socket (the socket's mode is passed as 0: its group access is how clients get in).
pub fn unmapped_root_serves(
    peer_uid: u32,
    expected_uids: &[u32],
    overflow_uid: u32,
    uid_map: &str,
    node_modes: &[(u32, u32)],
) -> bool {
    if !expected_uids.contains(&0) || peer_uid != overflow_uid {
        return false;
    }
    let root_mapped = uid_map.lines().any(|line| {
        let f: Vec<u64> = line
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        f.len() == 3 && f[1] == 0 && f[2] > 0
    });
    !root_mapped
        && !node_modes.is_empty()
        && node_modes
            .iter()
            .all(|&(uid, mode)| uid == overflow_uid && mode & 0o022 == 0)
}

fn overflow_uid() -> u32 {
    std::fs::read_to_string("/proc/sys/kernel/overflowuid")
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(65534)
}

// [@ANCHOR: relay_broker_client_unmapped_root_at]
/// Gathers the namespace map and the socket's ownership for [`unmapped_root_serves`].
#[cfg(target_os = "linux")]
fn unmapped_root_at(path: &Path, stream: &UnixStream, expected_uids: &[u32]) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(cred) = crate::os::socket_peer(stream.as_fd()) else {
        return false;
    };
    let Ok(map) = std::fs::read_to_string("/proc/self/uid_map") else {
        return false;
    };
    let Some(dir) = path.parent() else {
        return false;
    };
    let (Ok(d), Ok(s)) = (
        std::fs::symlink_metadata(dir),
        std::fs::symlink_metadata(path),
    ) else {
        return false;
    };
    // The socket's mode is passed as 0: its group access is how clients connect.
    let modes = [(d.uid(), d.mode()), (s.uid(), 0)];
    unmapped_root_serves(cred.uid, expected_uids, overflow_uid(), &map, &modes)
}

#[cfg(not(target_os = "linux"))]
fn unmapped_root_at(_: &Path, _: &UnixStream, _: &[u32]) -> bool {
    false
}

// [@ANCHOR: relay_broker_client_connect_and_call_as]
/// Connects to the broker socket at `path`, verifies with [`verify_server`] that one of
/// `expected_uids` stands behind it (or, in a user namespace that does not map root, that
/// [`unmapped_root_serves`] holds), and only then sends `req` and returns the answer. A wrong
/// server is `PermissionDenied` and receives no byte.
pub fn connect_and_call_as(
    path: &Path,
    req: &Request,
    expected_uids: &[u32],
) -> io::Result<(Response, Option<OwnedFd>)> {
    let stream = UnixStream::connect(path)?;
    if let Err(e) = verify_server(&stream, expected_uids) {
        if e.kind() != io::ErrorKind::PermissionDenied
            || !unmapped_root_at(path, &stream, expected_uids)
        {
            return Err(e);
        }
    }
    call(&stream, req)
}
