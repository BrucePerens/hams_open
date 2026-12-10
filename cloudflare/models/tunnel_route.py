# -*- coding: utf-8 -*-
# Copyright © HAMS project. AGPL-3.0-or-later.

import re

from odoo import api, models, fields, _
from odoo.exceptions import ValidationError

from ..utils import dns_plan

# What cloudflared accepts as an ingress service: a URL with one of these schemes, a unix socket, http_status:<code>,
# or one of its two built-in services.
SERVICE_PATTERN = re.compile(r"(https?|wss?|tcp|ssh|rdp|smb)://\S+|unix(\+tls)?:\S+|http_status:\d{3}|hello_world|bastion")
HOSTNAME_PATTERN = re.compile(r"(\*\.)?([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)*[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?", re.IGNORECASE)


# cloudflared matches `path` with Go's regexp package (RE2), which has no look-around, atomic groups or back-references and
# no \Z, though Python's `re` accepts all of them: a path that compiles here would still make Cloudflare refuse the push.
# An escaped character and a whole character class are matched first (group "skip"), so a `[(?=]` class or an escaped backslash
# before a 1 is not taken for a construct.
RE2_UNSUPPORTED = re.compile(r"\\[1-9ZG]|\\k<|\(\?(?:<?[=!]|>)|(?P<skip>\\.|\[\^?\]?(?:\\.|[^\]\\])*\])")


# [@ANCHOR: cloudflare_tunnel_route_cloudflare_tunnel_route]
class CloudflareTunnelRoute(models.Model):
    _name = "cloudflare.tunnel.route"
    _description = "Cloudflare Tunnel Route"
    _order = "sequence, id"

    name = fields.Char(string="Route", compute="_compute_name", store=True)
    tunnel_id = fields.Many2one(
        "cloudflare.tunnel", string="Tunnel", ondelete="cascade",
        help="If empty, this acts as a Global Route Template applied to all tunnels."
    )
    # Pushed rules are ordered by (sequence, id), and
    # cloudflare.tunnel.action_push_configuration refuses to push when
    # two rules of one tunnel's merged list (its own routes plus the
    # global templates) share a sequence -- cloudflared applies the
    # first matching rule, so the order must be explicit.
    sequence = fields.Integer(
        string="Sequence",
        default=10,
        help="Position in the pushed ingress list. Must be unique among "
        "this tunnel's routes and the global templates.",
    )
    hostname = fields.Char(
        string="Hostname", help="e.g. api.hams.com (leave empty to match all)"
    )
    # Cloudflare treats an ingress path as an unanchored regular
    # expression: "/ws" also matches "/ws/daemon_uplink".
    path = fields.Char(
        string="Path",
        help="Regular expression matched against the request path, "
        "e.g. ^/adif$ (anchor it with ^ and $ to match only that path; "
        "an unanchored /ws also matches /ws/daemon_uplink). Leave empty "
        "to match all.",
    )
    # cloudflared runs on the same host as the services it proxies to, so
    # localhost is the real, architecturally correct example below,
    # matching tunnel.py's own ingress config.
    service_url = fields.Char(
        string="Service URL",
        required=True,
        help="e.g. http://localhost:8070, tcp://localhost:22, or http_status:404"  # burn-ignore-cloudflared-ingress
    )

    # The Host header cloudflared sends to the service (ingress originRequest.httpHostHeader). The origin for custom
    # hostnames (hams.perens.com) is served by the site that answers as hams.com, so a push that dropped this would
    # break it. Empty: cloudflared's default (the requested hostname).
    http_host_header = fields.Char(
        string="Host header sent to the service",
        help="Optional: the Host header cloudflared sends to the service, e.g. hams.com. Leave empty to send the requested hostname.",
    )

    @api.depends("hostname", "path", "service_url")
    # [@ANCHOR: cloudflare:COMM_tunnel_route_compute_name]
    def _compute_name(self):
        for route in self:
            target = route.hostname or "*"
            if route.path:
                target += route.path
            route.name = f"{target} -> {route.service_url or ''}"

    # [@ANCHOR: cloudflare:COMM_tunnel_route_no_member_names]
    # Verified by [@ANCHOR: cloudflare:COMM_test_member_names_never_reach_cloudflare]
    @api.constrains("hostname")
    def _check_hostname_is_not_a_member_name(self):
        """A pushed ingress rule puts its hostname at Cloudflare, so a callsign name (`k6bp.hams.com`) is refused
        here as it is in cloudflare.dns.record (Bruce, 2026-11-11)."""
        for route in self:
            label = dns_plan.callsign_label_in(route.hostname)
            if label:
                raise ValidationError(_(
                    "%(hostname)s names a callsign (%(label)s). Names for members are never entered at Cloudflare.",
                    hostname=route.hostname, label=label))

    # [@ANCHOR: cloudflare:COMM_tunnel_route_format]
    # Verified by [@ANCHOR: cloudflare:COMM_test_tunnel_route_format]
    @api.constrains("hostname", "path", "service_url")
    def _check_route_format(self):
        """Cloudflare rejects a push whose rules are malformed, late and for the whole tunnel; refuse them on save."""
        for route in self:
            hostname = route.hostname or ""
            if hostname and (len(hostname) > 253 or not HOSTNAME_PATTERN.fullmatch(hostname)):
                raise ValidationError(_("%(hostname)r is not a host name (such as api.hams.com or *.hams.com).",
                                        hostname=hostname))
            if route.path:
                try:
                    re.compile(route.path)
                except re.error as error:
                    raise ValidationError(_("The path %(path)r is not a valid regular expression: %(error)s",
                                            path=route.path, error=error)) from None
                unsupported = next((m.group() for m in RE2_UNSUPPORTED.finditer(route.path) if not m.group("skip")), None)
                if unsupported:
                    raise ValidationError(_(
                        "The path %(path)r uses %(construct)r, which Cloudflare's regular expressions (Go RE2) do not have: "
                        "no look-ahead, look-behind, atomic group, back-reference or \\Z.",
                        path=route.path, construct=unsupported))
            if not SERVICE_PATTERN.fullmatch(route.service_url or ""):
                raise ValidationError(_(
                    "The service %(service)r must be a URL such as http://odoo:8070 or tcp://odoo:22, or http_status:404.", service=route.service_url))
