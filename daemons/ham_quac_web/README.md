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

## Data structures

### `Request` [@ANCHOR: ham_quac_web_request]

`src/lib.rs`. One request as a route handler sees it. `caller` is the verified callsign of the client, `path` the request path without the query, `query` what follows `?` (empty when there is none), and `body` the request body. All borrow from the received request.

### `Response` [@ANCHOR: ham_quac_web_response]

`src/lib.rs`. What a route handler answers. `status` is an HTTP-style status number, `content_type` the value sent as `content-type` (a static string), and `body` the bytes of the response body. The crate turns it into the response sent over the QUAC stream.

### `Route` [@ANCHOR: ham_quac_web_route]

`src/lib.rs`. A boxed route handler: given a `Request`, it returns a `Response`. It is `FnMut`, so a device's handler may keep and change its own state between requests. The routes of a `Site` hold a method, a path and one of these.

### `Site` [@ANCHOR: ham_quac_web_site]

`src/lib.rs`. The routes of a device's web interface. `routes` is a list of (method, path, handler) entries in the order registered; a request is given to the handler whose method and path match. Nothing outside the registered routes is served.
