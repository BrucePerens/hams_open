//! The file-transfer profile of HAM-0029 section 18, server side: `GET`, `HEAD`, `PUT`, `DELETE` and listing under `/.ham/file/`,
//! on one directory, for the callsigns that were granted it. Nothing is granted by default.

use crate::crypto::sha256;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The path prefix of every file request.
pub const FILE_PATH: &str = "/.ham/file";
/// An upload is read as it arrives, so it is recognised by these first bytes of its stream.
pub(crate) const PUT_PREFIX: &[u8] = b"PUT /.ham/file/";
/// The largest header block of an upload.
const MAX_HEAD: usize = 4096;
/// Where partial uploads are kept; no request path may name it, since no name may begin with a dot.
const PARTIAL: &str = ".ham-partial";
/// The size limit when the operator sets none.
pub const DEFAULT_MAX_SIZE: u64 = 16 * 1024 * 1024;

// [@ANCHOR: quac_files_hex]
/// Lower-case hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// [@ANCHOR: quac_files_escape]
/// A path as it is written in the request line: `%` and the space escaped.
pub fn escape(path: &str) -> String {
    path.replace('%', "%25").replace(' ', "%20")
}

fn unescape(path: &str) -> String {
    path.replace("%20", " ").replace("%25", "%")
}

// [@ANCHOR: ham_quac_files_message]
/// The first line and the headers of a request or response, and its body.
pub struct Message<'a> {
    /// The first line.
    pub line: &'a str,
    headers: Vec<(&'a str, &'a str)>,
    /// What follows the empty line.
    pub body: &'a [u8],
}

impl<'a> Message<'a> {
    // [@ANCHOR: quac_files_message_parse]
    /// `None` without an empty line or with headers that are not UTF-8.
    pub fn parse(bytes: &'a [u8]) -> Option<Message<'a>> {
        let end = bytes.windows(4).position(|w| w == b"\r\n\r\n")?;
        let mut lines = std::str::from_utf8(&bytes[..end]).ok()?.split("\r\n");
        Some(Message {
            line: lines.next()?,
            headers: lines.filter_map(|l| l.split_once(": ")).collect(),
            body: &bytes[end + 4..],
        })
    }

    /// The value of the first header called `name`.
    pub fn header(&self, name: &str) -> Option<&'a str> {
        self.headers.iter().find(|h| h.0 == name).map(|h| h.1)
    }

    pub(crate) fn number(&self, name: &str) -> Option<u64> {
        self.header(name)?.parse().ok()
    }
}

// [@ANCHOR: quac_files_reply]
/// A response of section 8.1, without its class byte.
pub fn reply(status: u16, headers: &[(&str, String)], body: &[u8]) -> Vec<u8> {
    let mut r = format!("HTTP/1.1 {status}\r\n");
    for (k, v) in headers {
        r.push_str(&format!("{k}: {v}\r\n"));
    }
    r.push_str("\r\n");
    let mut r = r.into_bytes();
    r.extend_from_slice(body);
    r
}

fn status(code: u16) -> Vec<u8> {
    reply(code, &[], b"")
}

// [@ANCHOR: ham_quac_file_grant]
/// What a callsign may reach: everything under `prefix` (which begins and ends with `/`), to read, or also to write.
#[derive(Clone, Debug)]
pub struct FileGrant {
    /// A directory, such as `/` or `/in/`.
    pub prefix: String,
    /// Whether `PUT` and `DELETE` are allowed.
    pub write: bool,
}

// [@ANCHOR: ham_quac_files_upload]
/// One upload stream while it arrives.
#[derive(Default)]
pub(crate) struct Upload {
    head: Vec<u8>,
    target: Option<Target>,
}

// [@ANCHOR: ham_quac_files_upload_target]
struct Target {
    path: String,
    hash: String,
    size: u64,
    at: u64,
    partial: PathBuf,
    replaces: Option<String>,
}

// [@ANCHOR: ham_quac_file_service]
/// One served directory and who may use it.
pub struct FileService {
    root: PathBuf,
    /// The largest file taken or given.
    pub max_size: u64,
    grants: HashMap<String, Vec<FileGrant>>,
}

impl FileService {
    /// Serve the directory `root`, to nobody until [`FileService::allow`].
    pub fn new(root: impl Into<PathBuf>) -> FileService {
        FileService {
            root: root.into(),
            max_size: DEFAULT_MAX_SIZE,
            grants: HashMap::new(),
        }
    }

    /// Let `callsign`, as its certificate has it, reach what `grant` names.
    pub fn allow(&mut self, callsign: &str, grant: FileGrant) {
        self.grants.entry(callsign.into()).or_default().push(grant);
    }

    /// Take every grant from `callsign`.
    pub fn revoke(&mut self, callsign: &str) {
        self.grants.remove(callsign);
    }

    // [@ANCHOR: quac_files_locate]
    /// The file that `path` names, when `caller` may reach it: no name is empty or begins with a dot, and no part of it on disk is a
    /// symbolic link. A refusal says nothing about whether the file exists.
    fn locate(&self, caller: &str, path: &str, write: bool) -> Result<PathBuf, u16> {
        let names = path.strip_prefix('/').ok_or(400u16)?;
        let names = names.strip_suffix('/').unwrap_or(names);
        let bad = |n: &str| {
            n.is_empty() || n.starts_with('.') || n.chars().any(|c| c.is_control() || c == '\\')
        };
        if !names.is_empty() && names.split('/').any(bad) {
            return Err(400);
        }
        let allowed = self.grants.get(caller).is_some_and(|g| {
            g.iter()
                .any(|g| path.starts_with(&g.prefix) && (g.write || !write))
        });
        if !allowed {
            return Err(403);
        }
        let mut full = self.root.clone();
        for n in names.split('/').filter(|n| !n.is_empty()) {
            full.push(n);
            if fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(403);
            }
        }
        Ok(full)
    }

    fn partial(&self, caller: &str, path: &str, hash: &str) -> PathBuf {
        let who = sha256(format!("{caller}\0{path}").as_bytes());
        self.root
            .join(PARTIAL)
            .join(format!("{}-{hash}", hex(&who[..16])))
    }

    // [@ANCHOR: quac_files_current]
    /// The bytes of the file, when there is one within the size limit.
    fn current(&self, file: &Path) -> Result<Option<Vec<u8>>, u16> {
        match fs::metadata(file) {
            Ok(m) if m.is_file() && m.len() > self.max_size => Err(413),
            Ok(m) if m.is_file() => fs::read(file).map(Some).map_err(|_| 500),
            _ => Ok(None),
        }
    }

    // [@ANCHOR: quac_files_answer]
    /// The response to a whole request of `caller`: `HEAD`, `GET` (a listing when the path ends in `/`) and `DELETE`. A `PUT` comes
    /// this way only from a hello, where it is refused.
    pub(crate) fn answer(&self, caller: &str, request: &[u8]) -> Vec<u8> {
        self.try_answer(caller, request).unwrap_or_else(status)
    }

    // [@ANCHOR: quac_files_try_answer]
    fn try_answer(&self, caller: &str, request: &[u8]) -> Result<Vec<u8>, u16> {
        let m = Message::parse(request).ok_or(400u16)?;
        let mut line = m.line.split(' ');
        let method = line.next().ok_or(400u16)?;
        let path = line.next().and_then(|p| p.strip_prefix(FILE_PATH));
        let path = unescape(path.ok_or(400u16)?);
        match method {
            "HEAD" => self.head(caller, &path, &m),
            "GET" if path.ends_with('/') => self.list(caller, &path),
            "GET" => self.get(caller, &path, &m),
            "DELETE" => self.delete(caller, &path, &m),
            _ => Err(405),
        }
    }

    // [@ANCHOR: quac_files_head]
    /// The current version, and the bytes held of a partial upload of the version the caller names. A size over the limit is
    /// refused here, before any data is sent.
    fn head(&self, caller: &str, path: &str, m: &Message) -> Result<Vec<u8>, u16> {
        let file = self.locate(caller, path, false)?;
        if m.number("ham-size").is_some_and(|n| n > self.max_size) {
            return Err(413);
        }
        let mut headers = Vec::new();
        if let Some(h) = m.header("ham-sha256").filter(|h| is_hash(h)) {
            let held = fs::metadata(self.partial(caller, path, h)).map_or(0, |p| p.len());
            headers.push(("ham-held", held.to_string()));
        }
        let code = match self.current(&file)? {
            Some(data) => {
                headers.push(("ham-sha256", hex(&sha256(&data))));
                headers.push(("ham-size", data.len().to_string()));
                200
            }
            None => 404,
        };
        Ok(reply(code, &headers, b""))
    }

    // [@ANCHOR: quac_files_list]
    /// One line for each entry: `size name`, or `- name/` for a directory. Links and names beginning with a dot are left out.
    fn list(&self, caller: &str, path: &str) -> Result<Vec<u8>, u16> {
        let dir = self.locate(caller, path, false)?;
        let mut lines = Vec::new();
        for e in fs::read_dir(dir).map_err(|_| 404u16)?.flatten() {
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            let Ok(meta) = e.metadata() else {
                continue;
            };
            if name.starts_with('.') || name.chars().any(char::is_control) {
                continue;
            }
            if meta.is_dir() {
                lines.push(format!("- {name}/\n"));
            } else if meta.is_file() {
                lines.push(format!("{} {name}\n", meta.len()));
            }
        }
        lines.sort();
        Ok(reply(200, &[], lines.concat().as_bytes()))
    }

    // [@ANCHOR: quac_files_get]
    /// The file, or with `ham-offset` the rest of it, which needs `if-match` so that a changed file is never joined to an old part.
    fn get(&self, caller: &str, path: &str, m: &Message) -> Result<Vec<u8>, u16> {
        let file = self.locate(caller, path, false)?;
        let data = self.current(&file)?.ok_or(404u16)?;
        let hash = hex(&sha256(&data));
        let offset = m.number("ham-offset").unwrap_or(0);
        let version = m.header("if-match");
        if version.is_some_and(|v| v != hash) || (offset > 0 && version.is_none()) {
            return Err(412);
        }
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|o| data.get(o..))
            .ok_or(409u16)?;
        let headers = [("ham-sha256", hash), ("ham-size", data.len().to_string())];
        Ok(reply(if offset > 0 { 206 } else { 200 }, &headers, rest))
    }

    // [@ANCHOR: quac_files_delete]
    fn delete(&self, caller: &str, path: &str, m: &Message) -> Result<Vec<u8>, u16> {
        let file = self.locate(caller, path, true)?;
        let data = self.current(&file)?.ok_or(404u16)?;
        if m.header("if-match") != Some(hex(&sha256(&data)).as_str()) {
            return Err(412);
        }
        fs::remove_file(file).map_err(|_| 500u16)?;
        Ok(status(204))
    }

    // [@ANCHOR: quac_files_feed]
    /// Take in more of an upload stream; `end` when the stream is complete. Returns the response once there is one, after which the
    /// rest of the stream is not wanted. Bytes are written to the partial file as they arrive, so a lost connection keeps them.
    pub(crate) fn feed(
        &self,
        caller: &str,
        up: &mut Upload,
        bytes: &[u8],
        end: bool,
    ) -> Option<Vec<u8>> {
        match self.try_feed(caller, up, bytes, end) {
            Ok(r) => r,
            Err(code) => Some(status(code)),
        }
    }

    // [@ANCHOR: quac_files_try_feed]
    fn try_feed(
        &self,
        caller: &str,
        up: &mut Upload,
        bytes: &[u8],
        end: bool,
    ) -> Result<Option<Vec<u8>>, u16> {
        let body;
        if up.target.is_none() {
            up.head.extend_from_slice(bytes);
            let Some(m) = Message::parse(&up.head) else {
                return if end || up.head.len() > MAX_HEAD {
                    Err(400)
                } else {
                    Ok(None)
                };
            };
            up.target = Some(self.begin(caller, &m)?);
            body = m.body.to_vec();
            up.head = Vec::new();
        } else {
            body = bytes.to_vec();
        }
        let Some(t) = up.target.as_mut() else {
            return Ok(None);
        };
        // another upload of the same version may have written meanwhile: never past the stated size, never at the wrong place
        let held = fs::metadata(&t.partial).map_or(0, |p| p.len());
        if held != t.at {
            return Err(409);
        }
        t.at += body.len() as u64;
        if t.at > t.size {
            return Err(413);
        }
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&t.partial)
            .and_then(|mut f| f.write_all(&body))
            .map_err(|_| 500u16)?;
        if !end {
            return Ok(None);
        }
        self.commit(caller, t).map(Some)
    }

    // [@ANCHOR: quac_files_begin]
    /// The headers of a `PUT`: the right to write, the size limit, the version it replaces and where it goes on from.
    fn begin(&self, caller: &str, m: &Message) -> Result<Target, u16> {
        let path = m
            .line
            .split(' ')
            .nth(1)
            .and_then(|p| p.strip_prefix(FILE_PATH))
            .map(unescape)
            .filter(|p| !p.ends_with('/'))
            .ok_or(400u16)?;
        let file = self.locate(caller, &path, true)?;
        let hash = m
            .header("ham-sha256")
            .filter(|h| is_hash(h))
            .ok_or(400u16)?;
        let size = m.number("ham-size").ok_or(400u16)?;
        if size > self.max_size {
            return Err(413);
        }
        let replaces = match (m.header("if-match"), m.header("if-none-match")) {
            (Some(v), None) if is_hash(v) => Some(v.to_string()),
            (None, Some("*")) => None,
            _ => return Err(400),
        };
        self.check_version(&file, replaces.as_deref())?;
        let partial = self.partial(caller, &path, hash);
        fs::create_dir_all(self.root.join(PARTIAL)).map_err(|_| 500u16)?;
        let at = m.number("ham-offset").unwrap_or(0);
        if at == 0 {
            // a new start keeps only this one partial upload of this caller for this path
            self.drop_partials(&partial);
        } else if fs::metadata(&partial).map_or(0, |p| p.len()) != at {
            return Err(409);
        }
        Ok(Target {
            path,
            hash: hash.into(),
            size,
            at,
            partial,
            replaces,
        })
    }

    // [@ANCHOR: quac_files_drop_partials]
    fn drop_partials(&self, like: &Path) {
        let who = |p: &Path| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.split_once('-'))
                .map(|(w, _)| w.to_string())
        };
        let mine = who(like);
        for e in fs::read_dir(self.root.join(PARTIAL))
            .into_iter()
            .flatten()
            .flatten()
        {
            if who(&e.path()) == mine {
                // a partial that cannot be removed only costs its space; the write that follows reports a broken disk
                let _ = fs::remove_file(e.path());
            }
        }
    }

    // [@ANCHOR: quac_files_check_version]
    fn check_version(&self, file: &Path, replaces: Option<&str>) -> Result<(), u16> {
        let now = self.current(file)?.map(|d| hex(&sha256(&d)));
        if now.as_deref() == replaces {
            Ok(())
        } else {
            Err(412)
        }
    }

    // [@ANCHOR: quac_files_commit]
    /// The whole upload is here: check its size and SHA-256, check again that the file is still the version it replaces, and put it
    /// in place in one step.
    fn commit(&self, caller: &str, t: &Target) -> Result<Vec<u8>, u16> {
        let file = self.locate(caller, &t.path, true)?;
        let data = fs::read(&t.partial).map_err(|_| 500u16)?;
        if data.len() as u64 != t.size {
            return Err(409);
        }
        if hex(&sha256(&data)) != t.hash {
            fs::remove_file(&t.partial).map_err(|_| 500u16)?;
            return Err(422);
        }
        self.check_version(&file, t.replaces.as_deref())?;
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir).map_err(|_| 500u16)?;
        }
        fs::rename(&t.partial, file).map_err(|_| 500u16)?;
        Ok(status(if t.replaces.is_some() { 204 } else { 201 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(f: &FileService, path: &str, body: &[u8], version: &str, hash_of: &[u8]) -> Vec<u8> {
        let mut r = format!(
            "PUT /.ham/file{path} HTTP/1.1\r\nham-sha256: {}\r\nham-size: {}\r\n{version}\r\n\r\n",
            hex(&sha256(hash_of)),
            body.len()
        )
        .into_bytes();
        r.extend_from_slice(body);
        f.feed("K1ABC", &mut Upload::default(), &r, true)
            .unwrap_or_default()
    }

    fn is(r: &[u8], code: &str) -> bool {
        r.starts_with(format!("HTTP/1.1 {code}").as_bytes())
    }

    // Tests [@ANCHOR: quac_files_commit]
    // Tests [@ANCHOR: quac_files_locate]
    // Tests [@ANCHOR: quac_files_current]
    // Tests [@ANCHOR: quac_files_hex]
    #[test]
    fn stale_uploads_wrong_bytes_and_paths_out_of_the_directory_are_refused() {
        let dir = tempfile::tempdir().map_err(|e| e.to_string());
        assert!(dir.is_ok(), "{dir:?}");
        let Ok(dir) = dir else { return };
        let root = dir.path().to_path_buf();
        let mut f = FileService::new(&root);
        f.allow(
            "K1ABC",
            FileGrant {
                prefix: "/".into(),
                write: true,
            },
        );
        let new = "if-none-match: *";
        assert!(is(&put(&f, "/a", b"one", new, b"one"), "201"));
        // "it is new" and an old version are both stale now
        assert!(is(&put(&f, "/a", b"two", new, b"two"), "412"));
        let old = format!("if-match: {}", hex(&sha256(b"zero")));
        assert!(is(&put(&f, "/a", b"two", &old, b"two"), "412"));
        let now = format!("if-match: {}", hex(&sha256(b"one")));
        assert!(is(&put(&f, "/a", b"tvo", &now, b"two"), "422"));
        assert!(is(&put(&f, "/a", b"two", &now, b"two"), "204"));
        assert_eq!(fs::read(root.join("a")).unwrap_or_default(), b"two");
        let del = format!("DELETE /.ham/file/a HTTP/1.1\r\n{now}\r\n\r\n");
        assert!(is(&f.answer("K1ABC", del.as_bytes()), "412"));
        for path in ["/../x", "/.ham-partial/x", "//x", "/a\\b"] {
            assert!(is(&put(&f, path, b"", new, b""), "400"), "{path}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(std::env::temp_dir(), root.join("out")).unwrap_or_default();
            assert!(is(&put(&f, "/out/x", b"", new, b""), "403"));
        }
    }
}
