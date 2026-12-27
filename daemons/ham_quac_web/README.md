# ham_quac_web

A web server for QUAC (HAM-0029) only, for rigs, controllers and small embedded boxes. It speaks no HTTP/1, HTTP/2, HTTP/3 or TLS; a device that needs those runs a second web server beside it. The protocol is `ham_quac`; this crate adds routes and responses.

```rust,ignore
Site::new()
    .get("/", |_| Response::html("<h1>Rotator</h1>"))
    .serve(identity, trust, "rig.ham", &socket);
```

One thread and one socket serve every connection. Every client has a verified callsign, given to the handler as `Request::caller`; the crate grants and refuses nothing, so a handler that changes something must check it. Everything sent is readable by anyone who hears it.

`examples/device.rs` is a whole device. Its usage is `cargo run --example device -- NAME CERT KEY CA [ADDR]`, and `ADDR` defaults to loopback. `cargo test` runs the tests, over loopback.

Responses are class 2 (made for the one caller). Manifests, push and cacheable objects are not built in `ham_quac`, so not here either.
