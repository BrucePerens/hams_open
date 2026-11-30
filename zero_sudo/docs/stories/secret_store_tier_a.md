<!--
Copyright (c) Bruce Perens K6BP.
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# Story: Secrets Live Outside the Database (Secret Store, Tier A)

As a **Platform Operator** running these modules on my own stock Odoo 19 Community server, I want my Stripe, S3, Cloudflare,
AI-provider and mail credentials to stay out of the database, so that a database dump, an SQL-injection read, a
`ir.config_parameter` read over RPC or a stolen backup does not hand them to whoever has it. As a **Developer**, I want one
place to ask for a secret, so that I never read one from `ir.config_parameter`, a model field or `os.environ` again.

The code is `zero_sudo/daemon/secret_store.py` and `zero_sudo/daemon/secret_operations.py`. Both are plain Python with no
`odoo` import, so a standalone daemon (the Tier B broker among them) uses the same code. Tier B (an out-of-process broker,
`secret_broker/`) has its own page: [secret_store_tier_b.md](secret_store_tier_b.md).

## What Tier A protects, and what it does not

Tier A **does** keep the secret out of: database dumps and `pg_dump` backups, SQL-injection reads, reads of
`ir.config_parameter` or of a settings field over RPC (`call_kw`, `res.config.settings.get_values`), and a stolen copy of the
database or the filestore.

Tier A **does not** protect against code running inside the Odoo process. A secret that is loaded into Odoo memory can be
read by any code in that process: a controller bug that lets an attacker run Python, a malicious or compromised module, a
debugger attached as the `odoo` account. A key held by the same process that holds the ciphertext (the old
`HAMS_CRYPTO_KEY` pattern) protects nothing against that attacker either. Against that threat use Tier B, where the secret
never enters Odoo memory.

## Why the store lives in `zero_sudo` (decision for the first PR)

Every module in this repository that holds a secret already depends on `zero_sudo`, and the store has no models, views or
data: it is a library. A new addon would add a dependency edge, a manifest and an install step to every module that migrates,
for no behaviour of its own. Bruce may still move it; the import path `odoo.addons.zero_sudo.daemon.secret_store` is the only
thing a move would change.

## Asking for a secret

`SecretStore` is the only object a module talks to. It holds an ordered list of Tier A backends and an optional Tier B broker.
There is no fall back to `ir.config_parameter`, a field or the environment: a name no backend has is an error.

### `SecretStore(backends=(), broker=None)` `[@ANCHOR: zero_sudo:secret_store_init]`

| Argument | Type | Meaning |
|---|---|---|
| `backends` | iterable of backend objects | each has a `label` and `get(name)`; tried in the order given |
| `broker` | `BrokerClient` or `None` | the Tier B client; when set, the operation methods go to it |

Copies the backends into a list and keeps the broker. No I/O, no locking, nothing raised; the object holds no secret until `get`
is called, and it keeps none afterwards. Normally built by `store_from_spec` or `default_store`, not by hand outside tests.
Tests: `zero_sudo/tests/test_secret_store.py`.

### `SecretStore.get(name)` `[@ANCHOR: zero_sudo:secret_store_get]`

| Argument | Type | Meaning |
|---|---|---|
| `name` | `str` | the secret name, checked by `check_name` |

Returns the secret (`str`) from the first backend whose `get` is not `None`. Raises `ValueError` for an invalid name,
`SecretNotFound` when no backend has it (the message names the backends tried by label, or "no Tier A backend configured", and
never a value), and whatever a backend raises (`InsecureSecretSource`, `SecretStoreError`) unchanged, so a bad file stops the
lookup rather than falling through to a weaker source. Reads files on every call (no cache); no locking. This is the only Tier A
way to obtain a secret; the broker never hands one out. Tests: `test_secret_store.py`.

### `SecretStore.require(*names)` `[@ANCHOR: zero_sudo:secret_store_require]`

| Argument | Type | Meaning |
|---|---|---|
| `*names` | `str` | the secrets the calling module needs |

The start-up check: a module calls it at load time so a missing secret is a loud error before the first payment. Returns `None`
at once when a broker is configured (Tier B, nothing to read here); otherwise calls `get` for each name in order and raises the
first `SecretNotFound` (or `ValueError`, `InsecureSecretSource`) it meets. The value read is discarded. Side effect: one file read
per name per backend. Tests: `test_secret_store.py`.

### `check_name(name)` `[@ANCHOR: zero_sudo:secret_store_check_name]`

| Argument | Type | Meaning |
|---|---|---|
| `name` | `str` | a candidate secret name |

Returns `name` unchanged when it is a string of lower case letters, digits and `_.-`, starting with a letter or digit, at most 100
characters, with no `..` (so no `/` either). Raises `ValueError` otherwise (the message holds the rejected name, so never pass a
value as a name). It is the gate on every public entry point because a name is a file name in the systemd backend and a
path-traversal attempt must not get past it. Pure function. Tests: `test_secret_store.py`.

## Asking for an operation instead

A module that only needs to sign or verify should not hold the key at all. Each operation method goes to the Tier B broker when
one is configured and otherwise runs locally on the Tier A secret with the same function the broker uses, so module code does
not change when the host moves from Tier A to Tier B. The local functions are in `secret_operations.py` (stdlib only, none
returns or logs the secret).

### `SecretStore.hmac_sign(name, payload, digest="sha256")` `[@ANCHOR: zero_sudo:secret_store_hmac_sign]`

| Argument | Type | Meaning |
|---|---|---|
| `name` | `str` | the secret that is the HMAC (keyed-hash message authentication code) key |
| `payload` | `str` | the text to sign (UTF-8) |
| `digest` | `str` | `sha256` or `sha512` |

Returns the hex HMAC (`str`). With a broker: one socket round trip (`BrokerClient.call("hmac_sign", ...)`), and a refusal is a
`SecretStoreError`. Without: `get(name)` then `secret_operations.hmac_sign`. Raises `ValueError` for an unsupported digest or
a non-string payload, `SecretNotFound` for a missing key. The key never leaves the broker on Tier B.

### `SecretStore.hmac_verify(name, payload, signature, digest="sha256")` `[@ANCHOR: zero_sudo:secret_store_hmac_verify]`

| Argument | Type | Meaning |
|---|---|---|
| `name` | `str` | the secret that is the HMAC key |
| `payload` | `str` | the signed text |
| `signature` | `str` | the hex signature to check |
| `digest` | `str` | `sha256` or `sha512` |

Returns `True` or `False`. A non-string signature is `False`, not an error. The compare is constant time
(`secret_operations.hmac_verify`), locally or inside the broker. Raises `SecretNotFound` when the key is missing and
`SecretStoreError` when the broker refuses. Use this, never `==`, for a signed form field or link.

### `SecretStore.stripe_webhook_verify(name, payload, signature_header, tolerance=300, now=None)` `[@ANCHOR: zero_sudo:secret_store_stripe_webhook_verify]`

| Argument | Type | Meaning |
|---|---|---|
| `name` | `str` | the webhook signing secret |
| `payload` | `str` | the raw request body as text |
| `signature_header` | `str` | the `Stripe-Signature` header |
| `tolerance` | `int` | allowed clock difference in seconds; must be positive |
| `now` | number or `None` | the clock to use (tests); `None` is the current time |

Returns `True` only for a valid, fresh signature; every malformed input is `False`. Goes to the broker when configured, else runs
`secret_operations.stripe_webhook_verify` on the Tier A secret. Raises `SecretNotFound` for a missing secret.

### `SecretStore.https_request(name, method, path, body=None, headers=None)` `[@ANCHOR: zero_sudo:secret_store_https_request]`

| Argument | Type | Meaning |
|---|---|---|
| `name` | `str` | the secret whose configured base URL the broker calls |
| `method` | `str` | HTTP method; the broker's allow list decides |
| `path` | `str` | path under the configured base URL |
| `body` | `str`, `bytes` or `None` | request body |
| `headers` | `dict` or `None` | extra request headers |

Tier B only: the broker calls the provider with the secret attached and returns `{"status", "headers", "body"}` with the secret
removed from it. Without a broker it raises `SecretStoreError`, on purpose: a Tier A module reads its key with `get` and calls the
provider itself. The caller chooses only method and path; the host is fixed by the broker. Tests: `test_secret_broker.py`.

### `secret_operations.hmac_sign(secret, payload, digest="sha256")` `[@ANCHOR: zero_sudo:secret_operations_hmac_sign]`

| Argument | Type | Meaning |
|---|---|---|
| `secret` | `str` | the HMAC key |
| `payload` | `str` | the text to sign |
| `digest` | `str` | `sha256` or `sha512`, nothing else |

Returns the hex HMAC (`str`). Raises `ValueError` for any other digest (a weak or unknown one is refused, never defaulted) or a
payload that is not a `str`. Pure, stdlib `hmac`; used by `SecretStore` locally and by the broker, so both tiers answer the same.

### `secret_operations.hmac_verify(secret, payload, signature, digest="sha256")` `[@ANCHOR: zero_sudo:secret_operations_hmac_verify]`

| Argument | Type | Meaning |
|---|---|---|
| `secret` | `str` | the HMAC key |
| `payload` | `str` | the signed text |
| `signature` | `str` | hex signature, any case |
| `digest` | `str` | `sha256` or `sha512` |

Returns `True` when the signature equals the HMAC, else `False`. A non-string signature is `False`. The compare is
`hmac.compare_digest` on bytes (a non-ASCII signature character would raise on `str`), so timing does not reveal how many leading
characters matched. Raises `ValueError` for a bad digest or payload.

### `secret_operations.stripe_webhook_verify(secret, payload, signature_header, tolerance=300, now=None)` `[@ANCHOR: zero_sudo:secret_operations_stripe_webhook_verify]`

| Argument | Type | Meaning |
|---|---|---|
| `secret` | `str` | the webhook signing secret |
| `payload` | `str` | the raw body |
| `signature_header` | `str` | `t=<unix time>,v1=<hex>[,v1=...]` |
| `tolerance` | `int` | seconds either side of `now`; must be a positive `int` |
| `now` | number or `None` | clock override for tests |

Valid when one `v1` value is the HMAC-SHA256 of `"<t>.<payload>"` and `|now - t| <= tolerance`. Returns `False`, never raises, for
a non-string input, a missing or zero or negative tolerance (a missing tolerance is a failed check, never a skipped one), a header
with no `t` or no `v1`, or a `t` that is not 1 to 12 ASCII digits. All candidates are compared in constant time.

## The backends

Each backend has a `label` (used in error messages) and `get(name)` returning the value or `None` when it does not have the name.

**systemd credentials** (`SystemdCredentialBackend`). One file per secret in `$CREDENTIALS_DIRECTORY`, filled by systemd from
`LoadCredential=name:/etc/hams_secret_store/name` or `LoadCredentialEncrypted=` in the Odoo unit. The source file stays
`root:root 0600`; only this service sees the copy.

```ini
# /etc/systemd/system/odoo.service.d/secrets.conf
[Service]
LoadCredential=stripe.secret_key:/etc/hams_secret_store/stripe.secret_key
Environment=HAMS_SECRET_STORE=systemd
```

### `SystemdCredentialBackend(directory)` `[@ANCHOR: zero_sudo:secret_store_systemd_init]`

| Argument | Type | Meaning |
|---|---|---|
| `directory` | `str` | the credentials directory, normally `$CREDENTIALS_DIRECTORY` |

Stores the directory; no I/O and nothing raised at construction. Label `systemd`. `store_from_spec` builds it and refuses the
`systemd` entry when the environment variable is unset. Tests: `test_secret_store.py`.

### `SystemdCredentialBackend.get(name)` `[@ANCHOR: zero_sudo:secret_store_systemd_get]`

| Argument | Type | Meaning |
|---|---|---|
| `name` | `str` | the secret name (validated, so it cannot leave the directory) |

Returns the file's text, stripped, or `None` when systemd delivered no credential of that name. Raises `ValueError` for an invalid
name and `InsecureSecretSource` for something that is not a regular file or has any world bit (systemd never makes such a file, so
something else wrote it), and `SecretStoreError` over 64 KiB. Uses `lstat` and a no-follow open, so a symlink is never read.

**Root-owned credentials file** (`CredentialsFileBackend`). One file of `name=value` lines (`#` comments and blank lines
allowed), default `/etc/hams_secret_store/secrets`, `root:odoo 0640`. The reading account reads it through its group and cannot
rewrite it.

```sh
sudo install -d -o root -g odoo -m 0750 /etc/hams_secret_store
sudo install -o root -g odoo -m 0640 /dev/null /etc/hams_secret_store/secrets
sudoedit /etc/hams_secret_store/secrets      # stripe.secret_key=sk_live_...
```

### `CredentialsFileBackend(path, owner_uid=0)` `[@ANCHOR: zero_sudo:secret_store_file_init]`

| Argument | Type | Meaning |
|---|---|---|
| `path` | `str` | the credentials file |
| `owner_uid` | `int` | the uid that must own it; root by default |

Stores both; no I/O at construction, so a missing file is only an error at the first `get`. Label `file`. `store_from_spec` builds
one for each `file:<path>` entry with the default owner. Tests: `test_secret_store.py`.

### `CredentialsFileBackend.get(name)` `[@ANCHOR: zero_sudo:secret_store_file_get]`

| Argument | Type | Meaning |
|---|---|---|
| `name` | `str` | the secret name |

Returns the value, or `None` when the file has no such name. Every call runs `check_private_file` first, so a file loosened or
re-owned later is refused rather than trusted, then reads and parses the whole file (no cache, so an edit is seen at once).
Raises `ValueError` (bad name), `FileNotFoundError` (no file: the caller sees a missing store, not a missing secret),
`InsecureSecretSource`, or `SecretStoreError` for a malformed or oversized file.

### `parse_credentials_text(text)` `[@ANCHOR: zero_sudo:secret_store_parse_credentials_text]`

| Argument | Type | Meaning |
|---|---|---|
| `text` | `str` | the file's content |

Returns `{name: value}` from `name=value` lines. Blank lines and lines starting with `#` are skipped; whitespace around name and
value is stripped; a value may contain `=`. A line without `=` or with an invalid name, or a duplicate name, raises
`SecretStoreError` naming the line number only, never the value (so a log line cannot leak a secret). Pure function.

### `check_private_file(path, owner_uid=0)` `[@ANCHOR: zero_sudo:secret_store_check_private_file]`

| Argument | Type | Meaning |
|---|---|---|
| `path` | `str` | the file to check |
| `owner_uid` | `int` | the required owner; root by default |

Returns the `os.lstat` result. Raises `InsecureSecretSource` for a symlink or non-regular file, any world bit (mode 007), a
group-writable file (020), or an owner other than `owner_uid`; `FileNotFoundError` when it is missing. Run on every read, so the
account that reads the file through its group cannot have rewritten it, and a file loosened later is refused. Uses `lstat`, so a
symlink is judged rather than followed.

### `read_small_file(path)` `[@ANCHOR: zero_sudo:secret_store_read_small_file]`

| Argument | Type | Meaning |
|---|---|---|
| `path` | `str` | the file to read |

Returns the bytes. Opens read-only with `O_NOFOLLOW` (a symlink fails with `OSError`) and `O_CLOEXEC`, reads at most
`MAX_SECRET_BYTES` (64 KiB) plus one byte, and raises `SecretStoreError` when the file is larger, so a runaway or hostile file
cannot fill memory. Used for every secret, key and token file in this module.

**Encrypted fallback** (`EncryptedBackend`), for an installer who wants the values themselves in a file that can be copied or
backed up freely. Each value is AES-256-GCM with the secret's name as associated data, so a value moved to another name does not
decrypt, and a wrong key is an error, never "not found". The 32-byte key is outside the database: a root-owned key file or a
systemd credential. This is the weakest backend: it is only as good as the place the key is kept, and the key is in the Odoo
process like any Tier A secret.

### `EncryptedBackend(key_loader, lookup)` `[@ANCHOR: zero_sudo:secret_store_encrypted_init]`

| Argument | Type | Meaning |
|---|---|---|
| `key_loader` | callable `() -> bytes` | returns the 32-byte key (see `key_from_file`) |
| `lookup` | callable `(name) -> str or None` | returns the stored token for a name (see `json_file_lookup`) |

Stores both callables; nothing is read until `get`, so the key is fetched fresh on each lookup and not held in the object. Label
`encrypted`. Token format: `hs1.` plus urlsafe base64 of a 12-byte nonce and the ciphertext. Tests: `test_secret_store.py`.

### `EncryptedBackend.get(name)` `[@ANCHOR: zero_sudo:secret_store_encrypted_get]`

| Argument | Type | Meaning |
|---|---|---|
| `name` | `str` | the secret name |

Returns the decrypted text, or `None` when `lookup` has no token for the name. A token that does not decrypt under this key and
name raises `SecretStoreError` rather than returning `None`, so a wrong key or a swapped value cannot look like a gap and fall
through to another backend. Also raises `ValueError` for a bad name and whatever the key loader raises.

### `encrypt_value(key, name, plaintext)` `[@ANCHOR: zero_sudo:secret_store_encrypt_value]`

| Argument | Type | Meaning |
|---|---|---|
| `key` | `bytes` | exactly 32 bytes |
| `name` | `str` | the secret name; bound in as associated data |
| `plaintext` | `str` | the secret |

Returns the token `hs1.<urlsafe base64 of nonce+ciphertext>` (`str`) from AES-256-GCM with a fresh random 12-byte nonce from
`os.urandom` and the associated data `hams-secret-store:v1:<name>`. Raises `ValueError` for a key that is not 32 bytes or an
invalid name. The token is safe to store or back up; it holds no plaintext.

### `decrypt_value(key, name, token)` `[@ANCHOR: zero_sudo:secret_store_decrypt_value]`

| Argument | Type | Meaning |
|---|---|---|
| `key` | `bytes` | the 32-byte key |
| `name` | `str` | the name the token was made for |
| `token` | `str` | a token from `encrypt_value` |

Returns the plaintext (`str`). Raises `SecretStoreError` for a token that is not `hs1` format, a key that is not 32 bytes, bad
base64, a failed GCM tag (another key, another name or a tampered token), or non-UTF-8 plaintext. The message names the secret
and never holds the token or the plaintext.

### `key_from_file(path, owner_uid=0)` `[@ANCHOR: zero_sudo:secret_store_key_from_file]`

| Argument | Type | Meaning |
|---|---|---|
| `path` | `str` | the key file: the 32-byte key as urlsafe base64 |
| `owner_uid` | `int` | the required owner; root by default |

Returns a loader function for `EncryptedBackend`. Each call of the loader runs `check_private_file` (root-owned, no world bits, not
group-writable), reads the file, decodes it and returns the 32 bytes. Raises `InsecureSecretSource` for a loose file,
`SecretStoreError` when the key does not decode to 32 bytes, `ValueError` for bad base64. Nothing is read when the loader is made.

### `json_file_lookup(path)` `[@ANCHOR: zero_sudo:secret_store_json_file_lookup]`

| Argument | Type | Meaning |
|---|---|---|
| `path` | `str` | a JSON file holding `{name: token}` |

Returns a lookup function for `EncryptedBackend`: it reads and parses the file on every call and returns the token for the name, or
`None` for a name not in it or for a missing file (an empty store). Raises `SecretStoreError` when the JSON is not an object and
`ValueError` for invalid JSON. The file holds ciphertext only, so its mode does not matter for confidentiality.

## Choosing backends

`HAMS_SECRET_STORE` names the backends in order, for example `systemd,file:/etc/hams_secret_store/secrets` or
`broker:/run/hams_secret_broker/broker.sock`. With nothing configured every `get` raises: there is no plaintext default.

### `store_from_spec(spec, environ=None)` `[@ANCHOR: zero_sudo:secret_store_store_from_spec]`

| Argument | Type | Meaning |
|---|---|---|
| `spec` | `str` | comma-separated entries: `systemd`, `file:<path>`, `encrypted:<key file>:<json file>`, `broker:<socket>` |
| `environ` | mapping or `None` | where `CREDENTIALS_DIRECTORY` is read; `None` is `os.environ` |

Returns a `SecretStore` with the backends in spec order and the last `broker:` entry as its broker. Raises `SecretStoreError` for
an unknown entry, an `encrypted` entry without exactly two paths, or `systemd` without `$CREDENTIALS_DIRECTORY`: a store that was
asked for and is not there fails at start-up. Reads no file at construction. A blank spec gives an empty store.

### `default_spec(environ=None, exists=os.path.exists)` `[@ANCHOR: zero_sudo:secret_store_default_spec]`

| Argument | Type | Meaning |
|---|---|---|
| `environ` | mapping or `None` | where `CREDENTIALS_DIRECTORY` is read |
| `exists` | callable `(path) -> bool` | the existence test (a parameter so tests need no real files) |

Returns the spec used when `$HAMS_SECRET_STORE` is unset: the safest tier the host offers, in this order: `broker:` the default
socket if it exists, `systemd` if `$CREDENTIALS_DIRECTORY` is set, then `file:` the default credentials file if it exists, joined
by commas. Returns `""` when none is present, so every `get` then raises `SecretNotFound`. Never raises.

### `default_store(environ=None)` `[@ANCHOR: zero_sudo:secret_store_default_store]`

| Argument | Type | Meaning |
|---|---|---|
| `environ` | mapping or `None` | the environment to read; `None` is `os.environ` |

Returns the process's `SecretStore`: `store_from_spec` of `$HAMS_SECRET_STORE` when that is set (an empty value means an empty
store, not the default), otherwise of `default_spec()`. Raises what `store_from_spec` raises. The variable names the store and holds
no secret. Built on every call; no module-level cache, so a changed configuration is seen at once.

### `BrokerClient(socket_path, timeout=10.0)` `[@ANCHOR: zero_sudo:secret_store_broker_client_init]`

| Argument | Type | Meaning |
|---|---|---|
| `socket_path` | `str` | the broker's unix socket |
| `timeout` | `float` | seconds for connect and each read |

The Tier B client. Stores both; no connection is made until `call`. It sends no credential: the broker identifies the caller from
the kernel (`SO_PEERCRED`) and decides from that. Tests: `test_secret_broker.py`.

### `BrokerClient.call(op, **args)` `[@ANCHOR: zero_sudo:secret_store_broker_client_call]`

| Argument | Type | Meaning |
|---|---|---|
| `op` | `str` | the broker operation (`hmac_sign`, `hmac_verify`, `stripe_webhook_verify`, `https_request`) |
| `**args` | JSON values | the operation's arguments |

Opens one unix-socket connection, sends one JSON line `{"v":1,"op":..., "args":...}`, half-closes, reads the whole reply and
closes. Returns the reply's `result`. Raises `SecretStoreError` with the broker's error code when the reply is not `ok`; socket
errors (`FileNotFoundError`, `ConnectionRefusedError`, `socket.timeout`) and `ValueError` for an unparsable reply propagate. One
connection per call, so no shared state or lock; blocking, so do not call it inside a database transaction that must stay short.


## Odoo core's secrets (`database.secret`, the Web Push VAPID private key)

Odoo core reads two secrets from `ir.config_parameter`, so both sit in every database dump: `database.secret` (CSRF (cross-site request forgery) tokens in
`odoo/http.py`, `odoo.tools.misc.hmac` for portal, mail and mass-mailing links, and the session token, which `res.users` reads
with its own SQL past `get_param`) and `mail.web_push_vapid_private_key` (signs every Web Push message). Core code signs with
them itself, so they are Tier A secrets: the value is in Odoo memory, and the Tier B broker cannot serve them. A store that has
only a broker does not hold them.

`zero_sudo/models/core_secrets.py` serves both from the secret store under the same names, behind a host flag. The flag is
the Odoo configuration option `hams_core_secrets_from_store` (odoo.conf, `[options]`), not a database setting, so a database
write cannot switch the source back. **Off (the default, and any host without the option): nothing changes.** The values come
from `ir.config_parameter` exactly as before and the store is never read, so a host without a store keeps working. **On:** the
store is the only source; the database row holds `moved-to-secret-store` (`MOVED_MARKER`) once the rollout clears it; every
database on the host signs with the one store value (the store is per host). Odoo logs `unknown option
'hams_core_secrets_from_store' ... stored as-is` once at start-up when the option is set; that is expected.

Rollout (copy, flip, verify, clear) and rollback (restore, unflip): hams_com `docs/runbooks/CORE_SECRETS_FROM_STORE.md`. The
store value must equal the database value at the flip, so sessions, CSRF tokens and Web Push subscriptions stay valid.

### `parse_flag(value)` `[@ANCHOR: zero_sudo:core_secrets_parse_flag]`

| Argument | Type | Meaning |
|---|---|---|
| `value` | `None`, `bool` or `str` | the option as Odoo stored it (text from odoo.conf) |

Returns `True` for `True`, `1`, `true`, `yes`, `on`; `False` for `None`, `False`, empty, `0`, `false`, `no`, `off` (any case,
surrounding blanks ignored). Anything else raises `ValueError` naming the option: a typo must not silently choose the database.
Pure function, no side effects.

### `core_secrets_from_store(config=None)` `[@ANCHOR: zero_sudo:core_secrets_from_store]`

| Argument | Type | Meaning |
|---|---|---|
| `config` | mapping with `get`, or `None` | where the option is read; `None` means Odoo's `tools.config` |

Returns `parse_flag(config.get("hams_core_secrets_from_store"))`. Raises `ValueError` for a value `parse_flag` refuses. Read
on every call (no caching), so it costs one dictionary lookup.

### `core_secret_store()` `[@ANCHOR: zero_sudo:core_secrets_store]`

No arguments. Returns the process's `SecretStore` from `default_store()` (`$HAMS_SECRET_STORE`, else the safest backends the
host offers). Raises `SecretStoreError` for a spec that names a backend that is not there. Built on every call, so a change to
the store is seen without a restart. A separate function so tests give it a store of their own.

### `store_value(key)` `[@ANCHOR: zero_sudo:core_secrets_store_value]`

| Argument | Type | Meaning |
|---|---|---|
| `key` | `str` | `database.secret` or `mail.web_push_vapid_private_key` (any valid secret name works) |

Returns the store's value (str). Raises `SecretNotFound` (names the backends tried, never a value) when no backend holds it,
`InsecureSecretSource` for a secret file with a wrong owner or mode, `SecretStoreError` for an unreadable store.

### `_optional_store_value(key)` `[@ANCHOR: zero_sudo:core_secrets_optional_store_value]`

Module-level; `key` is a core secret name. Returns the store's value (str), or `None` when no backend holds it (it catches
`SecretNotFound` only: `InsecureSecretSource` and `SecretStoreError` still propagate). The VAPID private key read and the VAPID
write comparison use it, because a missing VAPID key is an ordinary state, unlike a missing `database.secret`.

### `ir.config_parameter._get_param(key)` `[@ANCHOR: zero_sudo:core_secrets_get_param]`

The one read path under `get_param` (core's `get_param` checks read access, then calls this). Flag off, or any other key:
Odoo's own `_get_param` (ormcached database read). Flag on: `database.secret` is `store_value()` and raises `SecretNotFound`
when missing (Odoo cannot sign anything without it; core would raise "CSRF protection requires a configured database secret"
anyway); the VAPID private key is the store value or `None` when missing, which core reads as "Web Push is not set up". The
store values are not put in the ormcache. Access rules above this method (core's, and hams_com `ham_base`'s service-account
checks on `get_param`) are unchanged.

### `ir.config_parameter._core_secret_db_value(key, value)` `[@ANCHOR: zero_sudo:core_secrets_db_value]`

Called per row by `create` and `write` with the flag on; the table under the next heading is its whole contract. Returns the value
the database row gets: `value` itself for `False`, `None`, the marker, or any value while context `hams_core_secret_restore` is
set; the marker `moved-to-secret-store` for any other `database.secret` (with a log warning naming the option, never the value)
and for a VAPID private key equal to the store's (`hmac.compare_digest`); raises `UserError` (names the key and the option) for any
other VAPID private-key value.

### `ir.config_parameter.create(vals_list)` `[@ANCHOR: zero_sudo:core_secrets_create]` and `write(vals)` `[@ANCHOR: zero_sudo:core_secrets_write]`

Flag off: Odoo's own. Flag on, for a row of one of the two keys, the value written is decided per row (`_core_secret_db_value`):

| Value written | What the row gets |
|---|---|
| `False`, `None` or `moved-to-secret-store` | that value |
| anything, with context `hams_core_secret_restore` (only the restore step sets it) | that value |
| any other value for `database.secret` (Odoo writes a fresh one when it creates or duplicates a database) | `moved-to-secret-store`, with a warning in the log; the store value stays the one in use |
| the store's own value for the VAPID private key (constant-time compare) | `moved-to-secret-store` |
| any other value for the VAPID private key (a new key pair from `mail.push.device`) | `UserError`: the new private key would be lost while its public key landed in the database, and every push would fail; put the pair in the store first |

Rows of other keys in the same `write` are written unchanged. Batch-safe (`create` takes a list; `write` handles each row).

### `ir.config_parameter._check_core_secrets_in_store()` `[@ANCHOR: zero_sudo:core_secrets_check_store]`

No arguments (`@api.model` style call on `ir.config_parameter`). Flag off: returns `None` at once and does not read the store.
Flag on: `store_value("database.secret")`, and the VAPID private key too whenever the database row for
`mail.web_push_vapid_public_key` is non-empty (read with Odoo's own `_get_param`, so the check never recurses into the store
path). Returns `None`. Raises `SecretNotFound` naming the missing key, never a value; `InsecureSecretSource` or `SecretStoreError`
for a bad store. Reads store files; no database write, no locking.

### `ir.config_parameter._register_hook()` `[@ANCHOR: zero_sudo:core_secrets_register_hook]`

No arguments; Odoo calls it once per registry load. Runs core's `_register_hook`, then `_check_core_secrets_in_store()`. A flag-on
host with an incomplete store therefore refuses to load the database (fail fast at start-up) instead of serving pages whose CSRF
check or push signature fails later; a flag-off host never reads the store here. Raises what the check raises, which aborts the
registry load for that database. Tests: `zero_sudo/tests/test_core_secrets_from_store.py`.

### `ir.config_parameter._hams_core_secrets_clear_from_database()` `[@ANCHOR: zero_sudo:core_secrets_clear_from_database]`

Rollout step after the flip (Odoo shell, superuser). No arguments. Raises `UserError` when the flag is off. Checks first that
the store holds every key whose database row still has a value, raising `SecretNotFound` and writing nothing otherwise, so it
cannot throw away the only copy; then writes `moved-to-secret-store` into those rows. Returns the sorted list of keys it
cleared (names only, never values); `[]` when nothing was left to clear (idempotent).

### `ir.config_parameter._hams_core_secrets_restore_to_database()` `[@ANCHOR: zero_sudo:core_secrets_restore_to_database]`

Rollback step before the flag goes off (Odoo shell, superuser). No arguments. Writes the store's value of each key back into
its database row (through the restore context, so the flag-on guard lets it through), so the flag-off host signs with the same
secret and sessions survive. Keys the store does not hold are skipped. Returns the list of keys it restored (names only).
Works with the flag on or off; idempotent.

### `res.users._session_token_get_values()` `[@ANCHOR: zero_sudo:core_secrets_session_token_values]`

Core builds the session token key from `(column, value)` pairs it selects with SQL, including `database_secret` read straight
from `ir_config_parameter`. Flag off: core's tuple unchanged. Flag on: the `database_secret` value is replaced by
`store_value("database.secret")` (raises `SecretNotFound` when missing), so a row holding the marker never signs sessions, and a
store value equal to the old row gives the same token, which keeps every open session valid across the flip. Returns core's
`False` unchanged when the user row is missing.

## Module secrets (Stripe, AI provider keys, hams_s3, Cloudflare, mail), group by group

The modules' own secrets move to the store one group at a time, behind a host option, the same way as the core secrets. The
option is `hams_module_secrets_from_store` (odoo.conf, `[options]`), a comma separated list of groups, for example
`stripe,ai`. **A group that is not listed behaves exactly as before** (database value, store never read). **A listed group
is store only:** the `ir.config_parameter` rows of its keys hold `moved-to-secret-store`, a write of any other value is
refused with an error, and a host whose store lacks a key the database still has a row for refuses to load the registry
(fail fast; there is never a silent fall back to the database). An unknown group name is a start-up error. The code is
`zero_sudo/models/module_secrets.py`; the secret keeps the same name in the store as its parameter key.

Steps for one group, per host: (1) put each secret in the store under its name; (2) list the group in the option and restart;
(3) verify the module works; (4) call `_hams_module_secrets_clear_from_database()` (it refuses unless the store holds every key
that still has a database value); rollback is `_hams_module_secrets_restore_to_database()` and then removing the group. This
is a host setting and a restart; the code change itself does nothing until the option lists the group.

| Group | Keys or fields | Status |
|---|---|---|
| `stripe` | `stripe.secret_key`, `stripe.webhook_secret` (parameters) | migrated (code and tests) |
| `ai` | `gemini.api_key`, `greyline.api_key`, `greyline.password` (parameters; read by the AI-verification, code-review, club-discovery, repeater-import and event-sync accounts and daemons through `get_param`) | migrated (code and tests) |
| `form_shield` | `form_shield.signing_key` (parameter; the install hook does not seed a database copy when the group is listed) | migrated (code and tests) |
| `parking` | `parking.form_secret` (parameter; same hook rule) | migrated (code and tests) |
| `redis` | `distributed_redis_cache.redis_password` (parameter; read through `_get_system_param`) | migrated (code and tests) |
| `web_map` | `ham_map.aprs_credential`, `ham_map.openweathermap_credential`, `ham_map.opensky_passcode`, `ham_map.aishub_credential` (site-wide parameters; the per-user override fields are not covered) | migrated (code and tests) |

### Functions of `module_secrets.py`

Every entry below is a plain function or method of `zero_sudo/models/module_secrets.py`. None returns, logs or puts a secret in an error message; a name is the only thing that appears in an error. All are covered by `zero_sudo/tests/test_module_secrets.py`.

### `enabled_groups(config=None)` `[@ANCHOR: zero_sudo:module_secrets_enabled_groups]`

Argument `config`: a mapping with `get`, or `None` for Odoo's `tools.config`. Returns the frozen set of groups the host option `hams_module_secrets_from_store` lists (comma separated, any case, blanks ignored). An unset, empty or false option is the empty set. Raises `ValueError` naming an unknown group, so a typo cannot silently leave a secret in the database. Read on every call, no caching.

### `group_enabled(group, config=None)` `[@ANCHOR: zero_sudo:module_secrets_group_enabled]`

Arguments: `group` (text) and the same `config`. Returns `True` when the group is listed in the option and `False` otherwise. Modules that keep a secret in a field (hams_s3, cloudflare, mail) call it to choose between the store and their old behaviour. Raises `ValueError` as `enabled_groups` does.

### `module_secret_store()` `[@ANCHOR: zero_sudo:module_secrets_store]`

No arguments. Returns the process `SecretStore` from `default_store()` (`$HAMS_SECRET_STORE`, else the safest backends the host offers). It is a separate function only so a test can give the code a store of its own; production code never replaces it.

### `store_secret(name)` `[@ANCHOR: zero_sudo:module_secrets_store_secret]`

Argument `name`: the store name, which equals the old parameter key. Returns the secret text from the store. Raises `SecretNotFound` (the message holds the name, never a value) when the store lacks it, and `ValueError` for an invalid name. One file read per call, no caching.

### `optional_store_secret(name)` `[@ANCHOR: zero_sudo:module_secrets_optional_store_secret]`

Argument `name` as for `store_secret`. Returns the value, or `None` when the store does not hold it (the caller reads that as "feature not configured", exactly as an empty database row). Every other error from the store (a file the web account may not trust, a broken backend) still propagates.

### `crypto_key_from_store(config=None)` `[@ANCHOR: zero_sudo:module_secrets_crypto_key_from_store]`

Group `crypto` (the host-wide `HAMS_CRYPTO_KEY`, which encrypts every `*_crypt` column, signs the Redis cache payloads and derives the member route-server passwords). Argument `config` as above. Returns `None` when `crypto` is not listed (the callers then read the environment, the key file and `admin_passwd` exactly as before). When listed it returns the store's `hams.crypto_key` and never looks at the environment or the file; it raises `SecretNotFound` when the store lacks the name or holds an empty value, so a half-configured host fails loudly. The callers are `zero_sudo.security.utils._get_crypto_secret()` and `distributed_redis_cache` `_raw_crypto_secret()`. The key itself is not changed by listing the group: put the value the environment holds today under `hams.crypto_key`, list `crypto`, restart, verify one `*_crypt` column still decrypts, then remove `HAMS_CRYPTO_KEY` from the web unit's environment. Tests: `zero_sudo/tests/test_module_secrets_crypto.py`.

### `backup_key_from_store(config=None)` `[@ANCHOR: zero_sudo:module_secrets_backup_key_from_store]`

Group `backup` (the Fernet key that encrypts `backup.config` `secret_key_crypt` and `kopia_password_crypt`; the old sources are `ODOO_BACKUP_CRYPTO_KEY`, else `HAMS_CRYPTO_KEY`). Argument `config` as above. Returns `None` when `backup` is not listed (`backup.config._get_fernet()` then reads the environment exactly as before). When listed it returns the store's `backup.crypto_key` and never looks at the environment; it raises `SecretNotFound` when the store lacks the name or holds an empty value. Listing the group never changes the key: put under `backup.crypto_key` the value the host uses today (the value of `ODOO_BACKUP_CRYPTO_KEY`, or of `HAMS_CRYPTO_KEY` when the first is unset), list `backup`, restart, verify a stored backup credential still decrypts. A backup key or passphrase is never changed, rotated or replaced by this; only Bruce changes one. Tests: `backup_management/tests/test_backup_key_from_store.py`.

### `adif_member_key(user_id, salt, config=None)` `[@ANCHOR: zero_sudo:module_secrets_adif_member_key]`

Group `adif` (each member's ADIF signing key, the HMAC key behind the live QSO API, the ADIF download and the `adif_ingress` signed upload). The key is no longer a random value in `res_users.adif_api_secret`: it is `derive_member_key(store, user_id, salt)` `[@ANCHOR: zero_sudo:member_keys_derive]`, the hex HMAC of `adif|<user id>|<salt>` under the one store entry `adif.signing_key`, computed by the store (`SecretStore.hmac_sign`, so on Tier B by the broker and the entry never enters the caller). The database keeps only the member's salt (`new_salt()` `[@ANCHOR: zero_sudo:member_keys_new_salt]`; a new salt is a new key), which is useless without the entry, so a database dump, an SQL read, a backup or a generic RPC read yields no key. Argument `config` as above. Returns `None` when `adif` is not listed (callers then use `adif_api_secret` as before); when listed it never reads the column and raises `SecretNotFound` when the store lacks `adif.signing_key`. The limit is the broker's: a compromised allowed account can still ask for the key of one member at a time; it cannot read them all from the database. `adif.signing_key` is a new entry, not a copy of an old value: put a fresh random value in the store before listing the group (no existing key changes; a host with members' existing `adif_api_secret` values keeps them until a member regenerates). The module side (salt column, controllers, the daemon) is in hams_com `ham_logbook` and `daemons/adif_ingress`. Tests: `zero_sudo/tests/test_module_secrets_adif.py`.

### `param_keys(config=None)` `[@ANCHOR: zero_sudo:module_secrets_param_keys]`

Argument `config` as above. Returns the tuple of `ir.config_parameter` keys that belong to the enabled groups, in group order; empty when no group is listed. This is the single place the model code asks which keys are store-served.

### The model `IrConfigParameterModuleSecrets` `[@ANCHOR: zero_sudo_module_secrets_ir_config_parameter_module_secrets]`

Inherits `ir.config_parameter`. It adds the methods below and changes nothing for a key outside `param_keys()` or on a host that lists no group. It has no fields of its own, holds no secret in memory between calls, and is loaded with `zero_sudo` itself, so every module that depends on `zero_sudo` gets it without any extra install step or manifest change.

### `_get_param(key)` `[@ANCHOR: zero_sudo:module_secrets_get_param]`

Argument `key`. For a store-served key returns the store's value, or `None` when the store lacks it, and never puts the value in the ormcache; for any other key it is Odoo's own `_get_param`. Because it is the lowest read, `get_param`, service-account reads and daemon RPC reads all see the same value.

### `_module_secret_db_value(key, value)` `[@ANCHOR: zero_sudo:module_secrets_db_value]`

Arguments: a store-served `key` and the `value` being written. Returns what the row may hold: empty values and the marker unchanged, the marker for a value equal to the store's (constant-time compare), and with the context `hams_module_secret_restore` the value itself (rollback only). Raises `UserError` for any other value, so a secret cannot be typed into the database.

### `create(vals_list)` `[@ANCHOR: zero_sudo:module_secrets_create]` and `write(vals)` `[@ANCHOR: zero_sudo:module_secrets_write]`

Arguments are the usual ORM ones. Both pass the `value` of every store-served key through `_module_secret_db_value` and leave every other row and key untouched; `write` splits a mixed recordset so the other rows keep the normal path. They return what the ORM returns and raise the `UserError` above. Neither reads the store for a key outside `param_keys()`, so ordinary parameter writes cost nothing extra, and neither logs the value; a refused write leaves the old row exactly as it was because the check runs before the ORM write.

### `_check_module_secrets_in_store()` `[@ANCHOR: zero_sudo:module_secrets_check_store]`

No arguments. For every store-served key whose database row still has a value (a secret or the marker) the store must hold that key, else `SecretNotFound` naming the key. A key with no row is an unconfigured feature and is not required. One search, no writes.

### `_register_hook()` `[@ANCHOR: zero_sudo:module_secrets_register_hook]`

Runs the check above after Odoo's own hook, so a host that lists a group but has an incomplete store refuses to load the registry instead of failing at the first payment. With no group listed it does nothing.

### `_hams_module_secrets_clear_from_database()` `[@ANCHOR: zero_sudo:module_secrets_clear_from_database]`

No arguments. Rollout step after the flip: replaces each database copy of a store-served key with the marker. It first requires the store to hold every key that still has a database value, so it cannot destroy the only copy, and writes nothing otherwise. Raises `UserError` when no group is listed. Returns the sorted key names it cleared.

### `_hams_module_secrets_restore_to_database()` `[@ANCHOR: zero_sudo:module_secrets_restore_to_database]`

No arguments. Rollback step run before a group leaves the option: writes the store's values back into the rows (restore context) so the host runs on the database again. Keys the store lacks are skipped. Returns the sorted key names it restored.

### `names_present(groups, environ_path="/proc/self/environ")` `[@ANCHOR: zero_sudo:environ_secrets_names_present]`

In `zero_sudo/daemon/environ_secrets.py`. Arguments: `groups`, an iterable of group names of the option above, and `environ_path`, the NUL separated environment file to read (the running process by default). Returns the sorted names, among the old environment variables of those groups (`CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_TUNNEL_TOKEN`, `GEMINI_API_KEY`, `SMTP_PASS`), that the process still sets, even to an empty value; a group with no variable adds none. It returns names only and never a value, and raises `OSError` when the file cannot be read, because a check that cannot look must not say clean. `HAMS_CRYPTO_KEY` is deliberately not judged. The rollout acceptance test `test_this_process_carries_none_of_the_variables_of_a_group_it_serves_from_the_store` runs it on the real process: it passes where no group is listed and fails on a host that lists a group while the unit still loads the variable.

Tests: `zero_sudo/tests/test_environ_secrets.py`, `zero_sudo/tests/test_module_secrets.py`.

### Mail server passwords (`mail_server_secrets.py`)

### `smtp_store_name(server_id)` `[@ANCHOR: zero_sudo:mail_server_store_name]`

Argument `server_id`: the id of an `ir.mail_server` record (an `int`, or text of one). Returns the store name `mail.smtp_pass.<id>` under which that server's SMTP password lives. Raises `ValueError` for a non-integer id. Pure function; it is the only place the name is built, so the login and the rollout step cannot disagree.

### The model `IrMailServerSecrets` `[@ANCHOR: zero_sudo_mail_server_secrets_ir_mail_server]`

Inherits `ir.mail_server`. With the group `mail` off it changes nothing and never reads the store. With it on, the password of a server comes from the store and the `smtp_pass` column is never written. It has no fields, holds no password between calls, and loads with `zero_sudo`.

### `_smtp_login__(connection, smtp_user, smtp_password)` `[@ANCHOR: zero_sudo:mail_server_smtp_login]`

Arguments are Odoo's own. With the group on, a record and a user, the password passed to Odoo's login is the store's `mail.smtp_pass.<id>`; `SecretNotFound` is raised when the store lacks it, so a server with a user and no password fails loudly. Without a record (a command-line configured server) or with the group off it is Odoo's own login. Returns what Odoo's login returns.

### `_refuse_typed_smtp_pass(vals)` `[@ANCHOR: zero_sudo:mail_server_refuse_typed]`

Argument `vals`: the values dict of a mail server create or write. Returns nothing. With the group on and a non-empty `smtp_pass` in `vals` it raises `UserError` that names the store name pattern `mail.smtp_pass.<server id>` and never the value; with the group off, or with an empty or absent `smtp_pass`, it does nothing and does not read the store. It runs before anything is stored.

### `create(vals_list)` `[@ANCHOR: zero_sudo:mail_server_create]` and `write(vals)` `[@ANCHOR: zero_sudo:mail_server_write]`

Usual ORM arguments and returns. With the group on, a non-empty `smtp_pass` in any values dict raises `UserError` (naming the store name pattern, never the value) before anything is stored; clearing it with `False` is allowed. With the group off they are Odoo's own methods and the store is never read. The check costs one set lookup per values dict, nothing is logged, and a refused write leaves the stored row exactly as it was.

### `_hams_mail_clear_smtp_pass_from_database()` `[@ANCHOR: zero_sudo:mail_server_clear_from_database]`

No arguments. Rollout step after the flip: empties `smtp_pass` on every server that has one (archived servers included). It first requires the store to hold the password of every such server and writes nothing otherwise (`SecretNotFound`); `UserError` when the group is off. Returns the sorted ids it cleared (never a password).

Tests: `zero_sudo/tests/test_module_secrets.py`, `zero_sudo/tests/test_mail_server_secrets.py`.

## Outstanding migrations

This change adds the store; it migrates nothing yet. Every item below still holds a secret where the web process can read it,
and is migrated one module at a time, each with a migration script and a test that the value is gone from
`ir.config_parameter` and from every field. Names only (from the 2026-11-09 inventory of one production host and a code scan),
in the order that gives the largest reduction per step.

| Where it is held | Secret (name only) | Owner module | Note |
|---|---|---|---|
| process environment | `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_TUNNEL_TOKEN` | `cloudflare`, deployment | first: the account token |
| process environment | `HAMS_CRYPTO_KEY` (decrypts every `*_crypt` column) | `zero_sudo` (`_get_crypto_secret`) | migrated: group `crypto` (store name `hams.crypto_key`, the same value; the key is never changed here) |
| process environment | `GEMINI_API_KEY`, `SMTP_PASS`, `REDIS_PASSWORD`, `RMQ_PASS`, `DB_PASS`, `PDNS_API_KEY`, `ODOO_ADMIN_PASSWORD`, `ODOO_SERVICE_PASSWORD` | deployment (env files) | stop loading the env files into the web unit; move each to a unit credential or the broker |
| `ir.config_parameter` | `stripe.secret_key`, `stripe.webhook_secret` | Stripe dues module | migrated: group `stripe` (see Module secrets above), off until the host lists it |
| `ir.config_parameter` | `database.secret`, `mail.web_push_vapid_private_key` | Odoo core (`base`, `mail`) | served from the store by `core_secrets.py` behind `hams_core_secrets_from_store` (above); off until the hams1 rollout flips it |
| `ir.config_parameter` | `gemini.api_key` (group `ai`), `form_shield.signing_key` (group `form_shield`), `parking.form_secret` (group `parking`) | AI provider glue, `form_shield`, `parking` | migrated as parameters; a move to `hmac_sign` / `hmac_verify` is optional later |
| `ir.config_parameter` | `ham_relay_bridge.api_key`, `ham_relay_bridge.source_publish_key`, `ham_relay_bridge.turn_secret`, `ham_simulated_band.ident_token_secret` | relay bridge, simulated band | |
| settings fields | `hams_s3_aws_access_key_id`, `hams_s3_aws_secret_access_key` | `hams_s3` | |
| settings fields | `cloudflare_api_token`, `cloudflare_turnstile_secret`, `website.cloudflare_api_token_crypt` | `cloudflare` | |
| settings fields | `distributed_redis_cache.redis_password` | `distributed_redis_cache` | migrated: group `redis` |
| settings fields | `ham_map_*_key`, `ham_map_opensky_password`, `ham_map.*_credential` (migrated: group `web_map`), `ham_map_settings.*_override` (per-user, outstanding) | `web_map` | |
| model columns | `backup_config.secret_key_crypt` | `backup_management` | key read from the store: group `backup` (store name `backup.crypto_key`, the same value); a backup credential, so only Bruce changes it |
| model columns | `ham_dns_zone.acme_token`, `ham_dns_record.ddns_token`, `ham_simulated_bot_host.api_token` | DNS, simulated bots | migrated: stored only as a SHA-256 hash (inbound tokens, see "Per-record tokens") |
| model columns | `res_users.allstar_password_crypt` | AllStar | remaining tier (the server must send it) |
| key directory | daemon `*_service_internal.key` and daemon `.env` files owned by the web account | daemon provisioning | ownership move to root, a separate item |

Tests: `zero_sudo/tests/test_secret_store.py`, `zero_sudo/tests/test_core_secrets_from_store.py` (both flag modes).

## Per-record tokens

A secret kept in a model column does not fit the store, which is keyed by name. Two kinds, decided by what the server does with the value:

- **Tokens the server only verifies** (a caller presents them): stored only as a SHA-256 hash. The value is random and long, so a plain hash leaves nothing to brute force, and a lookup by the hash keeps its index. The token is shown once, when it is made (kept for that database transaction and in the member's session for the next page), and an existing row was migrated by hashing it, so every holder keeps the token they have. Done: `ham.dns.zone.acme_token_hash`, `ham.dns.record.ddns_token_hash`, `ham.simulated.bot.host.api_token_hash`.
- Also done in this tier: `user_websites` `ham.gdpr.export.token.token_hash` (migration 0.14), `ses_webhook` `ses.webhook.domain.secret_token_hash` (migration 1.2; the URL is shown once by an administrator's button), and `ham_testing` `ham.testing.captcha.session.token_hash` (migration 0.9).
- **Secrets the server must use in plain form** (it signs with them, sends them or re-shows them): they cannot be hashed. Their keys now come from the store: `res.users.allstar_password_crypt` (sent to AllStar) and the backup credentials (`backup.config` `*_crypt`) are encrypted with `HAMS_CRYPTO_KEY` / the backup key, which groups `crypto` and `backup` serve from the store, so a database read yields only ciphertext and the key is not in the web process environment once the host lists the groups. `res.users.adif_api_secret` (an HMAC key) is migrated by group `adif`: the key is derived from a store entry and a per-member salt (see `adif_member_key`), so the database holds no key. Still open, needing its own design: the per-user map credential overrides (`ham.map.settings.*_override`, sent to the map data providers).
