//! A web server for QUAC (HAM-0029) only: routes and responses over `ham_quac`, which does the protocol and the socket.

use ham_quac::files::{reply, Message};
use ham_quac::peer::{Identity, Server};
use ham_quac::trust::Trust;
use ham_quac::udp;
use std::net::UdpSocket;

// [@ANCHOR: ham_quac_web_request]
/// One request, as a handler sees it.
pub struct Request<'a> {
    /// The verified callsign of the client.
    pub caller: &'a str,
    /// The path, without the query.
    pub path: &'a str,
    /// What follows `?` in the path; empty when there is none.
    pub query: &'a str,
    /// The request body.
    pub body: &'a [u8],
}

// [@ANCHOR: ham_quac_web_response]
/// What a handler answers.
pub struct Response {
    /// The status, as in HTTP.
    pub status: u16,
    /// The `content-type`.
    pub content_type: &'static str,
    /// The body.
    pub body: Vec<u8>,
}

impl Response {
    /// Status 200 with `body`.
    pub fn new(content_type: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response {
            status: 200,
            content_type,
            body: body.into(),
        }
    }

    /// An HTML page.
    pub fn html(body: impl Into<Vec<u8>>) -> Response {
        Response::new("text/html; charset=utf-8", body)
    }

    /// Plain text.
    pub fn text(body: impl Into<Vec<u8>>) -> Response {
        Response::new("text/plain; charset=utf-8", body)
    }

    /// A status with no body to speak of.
    pub fn status(status: u16) -> Response {
        Response {
            status,
            ..Response::text(Vec::new())
        }
    }
}

// [@ANCHOR: ham_quac_web_route]
type Route = Box<dyn FnMut(&Request) -> Response>;

// [@ANCHOR: ham_quac_web_site]
/// The routes of a device.
#[derive(Default)]
pub struct Site {
    routes: Vec<(&'static str, String, Route)>,
}

impl Site {
    /// A site with no routes: everything is 404.
    pub fn new() -> Site {
        Site::default()
    }

    /// Answer `GET` (and `HEAD`) of exactly `path`.
    pub fn get(self, path: &str, handler: impl FnMut(&Request) -> Response + 'static) -> Site {
        self.route("GET", path, handler)
    }

    /// Answer `POST` of exactly `path`.
    pub fn post(self, path: &str, handler: impl FnMut(&Request) -> Response + 'static) -> Site {
        self.route("POST", path, handler)
    }

    fn route(
        mut self,
        method: &'static str,
        path: &str,
        handler: impl FnMut(&Request) -> Response + 'static,
    ) -> Site {
        self.routes
            .push((method, path.to_string(), Box::new(handler)));
        self
    }

    // [@ANCHOR: quac_web_answer]
    /// The response bytes for the request bytes of `caller` (section 8.1).
    pub fn answer(&mut self, caller: &str, request: &[u8]) -> Vec<u8> {
        let Some((message, method, target)) = Message::parse(request).and_then(|m| {
            let mut words = m.line.split(' ');
            let (method, target) = (words.next()?, words.next()?);
            Some((m, method, target))
        }) else {
            return reply(400, &[], b"");
        };
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let wanted = if method == "HEAD" { "GET" } else { method };
        let mut response = Response::status(404);
        for (m, p, handler) in &mut self.routes {
            if p != path {
                continue;
            }
            if *m != wanted {
                response = Response::status(405);
                continue;
            }
            response = handler(&Request {
                caller,
                path,
                query,
                body: message.body,
            });
            break;
        }
        let body = if method == "HEAD" {
            &[][..]
        } else {
            &response.body
        };
        reply(
            response.status,
            &[("content-type", response.content_type.to_string())],
            body,
        )
    }

    // [@ANCHOR: quac_web_attach]
    /// Make this site the answer to every request of `server`, for a caller that drives the server itself.
    pub fn attach(mut self, server: &mut Server) {
        server.set_handler(move |caller, request| self.answer(caller, request));
    }

    // [@ANCHOR: quac_web_serve]
    /// Serve this site as the server `name` on `socket`. It does not return.
    pub fn serve(self, identity: Identity, trust: Trust, name: &str, socket: &UdpSocket) -> ! {
        let mut server = Server::new(identity, trust, &[name], udp::unix_now(), |_| Vec::new());
        self.attach(&mut server);
        udp::serve(&mut server, socket)
    }
}
