# hams-ssh: authenticated, integrity-protected, unencrypted ssh

Design: `hams_shared/docs/design/hams-ssh-unencrypted.md`. Built in steps, one PR each.

- `patches/001-none-cipher.patch`, `localoptions.h`, `build_hams_dropbear.sh`: the "none" Dropbear. The patch adds one entry to Dropbear's
  cipher table (`none`, from the first key exchange, MAC kept) and, with `HAMS_SSH_NONE`, removes every real cipher. `localoptions.h` leaves
  `curve25519-sha256`, ECDSA P-256/P-384 host and user keys, `hmac-sha2-256` and public-key auth only, and turns forwarding off.
  The result is its own set of binaries (`hams-dropbear`, `hams-dbclient`, `hams-dropbearkey`, `hams-dropbearconvert`), installed beside
  the stock Dropbear and never in its place: a stock server cannot restrict the cipher a client picks, so a stock server with `none`
  would let any client on the internet choose it.

- `patches/002-station-id.patch`: station identification (47 CFR 97.119). Both ends send `SSH_MSG_DEBUG` with `DE <call>` once authenticated and then
  every `HAMS_SSH_ID_SECONDS` (default 540, 9 minutes), idle or not, and `SSH_MSG_DISCONNECT` with `DE <call>` when the session ends (the client when it
  finishes, the server when the last channel closes). The call is `HAMS_SSH_CALL`; both binaries refuse to start without it. The `hams-ssh` wrapper takes it
  from `cert.pem` in `HAMS_SSH_DIR` (your member certificate), the node's init script from uci `call` (the club call) or else the node certificate.

- `patches/003-certificate-in-band.patch`: certificates are presented, not published (Bruce 2026-12-09: "A user should be able to present their public
  certificate, and the receiver should be able to determine that it is valid, without its previously being published."). Each end sends its certificate chain
  (PEM, the file `HAMS_SSH_CERT_FILE`) as lines before its SSH version string, which RFC 4253 4.2 allows, and collects the peer's. The server decides a login in
  `checkpubkey`, and the client the host key in `checkhostkey`, by running `HAMS_SSH_CERT_CHECK` (`hams-ssh-certs peer ...`) with the peer's PEM on its standard
  input; there is no `authorized_keys` and no `known_hosts`. Only roots, intermediates and CRLs are fetched (`hams-ssh-fetch`). A node also receives new CRLs by the reliable broadcast (`../hams-node-crl`); the fetch is then the daily catch-up and fallback. A node needs `HAMS_SSH_ANCHORS`,
  `HAMS_SSH_INTERMEDIATES`, `HAMS_SSH_CRL` and `HAMS_SSH_ADDUSER`; the first login of a never-before-seen callsign creates its account.
  A hub-issued router certificate (HAM-0026: presented as the certificate then its hub certificate) logs in only when its hub is `HAMS_SSH_ATTACHED` (`-H`), is not on the
  hub's revocation file `HAMS_SSH_HUB_REVOKED` (`-R`; none held means not revoked) and is inside its dates (the hub's time in `HAMS_SSH_HUB_TIME` for a node with no clock); nothing else changes.
  Fuzzing: `fuzz/run_fuzz.sh [SECONDS]` (needs clang with libFuzzer) builds the patched source and fuzzes the chain collector, own-chain writer and checker call with
  ASan/UBSan; the collector code is copied unchanged out of the patched `common-session.c`. `fuzz/run_fuzz.sh 0` replays `fuzz/regress/*`, the inputs of past findings.

- `patches/004-require-strict-kex.patch`: strict key exchange is required (Terrapin, CVE-2023-48795). Nothing is encrypted, so a server or client whose peer does not offer
  `kex-strict-c-v00@openssh.com` / `kex-strict-s-v00@openssh.com` in its first KEXINIT exits with "does not offer strict key exchange".
