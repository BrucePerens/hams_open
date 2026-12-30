# ham_quac_nginx

A dynamic module that lets an existing nginx site answer `ham://` requests over QUAC (HAM-0029). The protocol is `ham_quac`. Each QUAC `GET` or `HEAD` is asked of the site over HTTP, so both give the same content.

## Build

The module must be built from the same nginx version, with the same `configure` arguments (`nginx -V` prints them), as the nginx that loads it. In the unpacked nginx source:

```sh
./configure --with-compat ...   # the arguments of `nginx -V`
NGINX_BUILD_DIR=$PWD/objs NGINX_SOURCE_DIR=$PWD cargo build --release --features module
```

The result is `target/release/libham_quac_nginx.so`. A distribution that patches nginx needs its own nginx source. Building needs clang (for bindgen).

## Load and configure

```nginx
load_module /path/libham_quac_nginx.so;

http {
    # LISTEN        NAME       CERT       KEY       CA      HTTP            [CRL]
    quac_serve 0.0.0.0:8443 w1xyz.ham  cert.pem  key.pem  ca.pem  127.0.0.1:8080;

    server {
        listen 127.0.0.1:8080;
        root /srv/site;
    }
}
```

- `LISTEN` is the UDP address for QUAC.
- `NAME` is the `ham://` name served, also sent to the site as `Host`.
- `CERT`, `KEY`, `CA` and `CRL` are PEM files: the station's certificate chain, its P-256 key, the pinned authorities and a revocation list. Relative names are taken from the configuration directory. They are read when the configuration is read, so a reload picks up new ones.
- `HTTP` is the address and port of the site, plain HTTP.

One directive, one name. Open the UDP port in the firewall.

**Everything sent over QUAC is readable by anyone who hears it.** Point `HTTP` at a server block that holds only public content. The site is not told which callsign asked.

## Limits

- `GET` and `HEAD` only; anything else is 405.
- Of the site's headers only `content-type` and `location` are relayed.
- An answer over 4 MiB, or a site that does not answer within 5 seconds, is 502.
- One thread in one worker does all QUAC, one request at a time.
- After replacing the `.so`, restart nginx: a reload keeps the loaded code.
- Manifests, push, cacheable and content-addressed objects are not built in `ham_quac`, so not here either; answers are made for the one caller.

## Test

`cargo test` needs no nginx. With the module: build it, then `NGINX_BIN=$NGINX_BUILD_DIR/nginx cargo test --features module` (same two variables), over loopback.

## Data structures

### `Config` [@ANCHOR: ham_quac_nginx_config]

`src/module.rs`. The parsed `quac_serve` directive. `listen` is the UDP address served, `name` the server name answered, `upstream` the address of the HTTP listener whose content is served, `identity` the station's certificate chain and key, and `trust` its roots and revocation list. The master reads it and workers inherit it by fork.
