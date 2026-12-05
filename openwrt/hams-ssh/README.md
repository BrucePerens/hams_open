# hams-ssh: authenticated, integrity-protected, unencrypted ssh

Design: `hams_shared/docs/design/hams-ssh-unencrypted.md`. Built in steps, one PR each.

- `patches/001-none-cipher.patch`, `localoptions.h`, `build_hams_dropbear.sh`: the "none" Dropbear. The patch adds one entry to Dropbear's
  cipher table (`none`, from the first key exchange, MAC kept) and, with `HAMS_SSH_NONE`, removes every real cipher. `localoptions.h` leaves
  `curve25519-sha256`, ECDSA P-256/P-384 host and user keys, `hmac-sha2-256` and public-key auth only, and turns forwarding off.
  The result is its own set of binaries (`hams-dropbear`, `hams-dbclient`, `hams-dropbearkey`, `hams-dropbearconvert`), installed beside
  the stock Dropbear and never in its place: a stock server cannot restrict the cipher a client picks, so a stock server with `none`
  would let any client on the internet choose it.
