# Copyright © Bruce Perens K6BP.
# SPDX-License-Identifier: AGPL-3.0-or-later

# -*- coding: utf-8 -*-
from . import test_canary_registration
from . import test_multi_website
from . import test_cache_rule_push
from . import test_cache_rules_seed
from . import test_cache_plan
from . import test_cloudflare_apis
from . import test_settings_view_block
from . import test_purge_everything
from . import test_static_host_purge
from . import test_purge_language_variants
from . import test_shared_zone_refusal
from . import test_purge_queue
from . import test_enqueue_urls_batch
from . import test_request_context
from . import test_ui_tours
from . import test_tunnel_daemon
from . import test_tunnel_provisioning_security
from . import test_tunnel_multi_website
from . import test_tunnel_credential_refusals
from . import test_dns_record_unique
from . import test_tunnel_unique
from . import test_failed_purge_migration
from . import test_dns_record_cname_and_length
from . import test_tunnel_route_format
from . import test_tunnel_ssh_hostname
from . import test_cloudflare_systemd
from . import test_waf_management
from . import test_hooks
from . import test_view_rendering_audit_cluster
from . import test_bridge_and_misc
from . import test_domain_custom_hostname
from . import test_hostname_pending_delete
from . import test_tenant_key
from . import test_wsgi_proxy_scheme
from . import test_trusted_ip_ranges
from . import test_dns_push
from . import test_member_names_never_reach_cloudflare
from . import test_cloudflare_api_calls
from . import tunnel_simulator
from . import test_rate_limit_push
from . import test_zero_trust_push
from . import test_zone_settings_always_https
from . import test_zone_settings_push
from . import test_rpc_exposure
from . import test_cloudflare_api_unreadable_answers
from . import test_analytics_hoot
from . import website_credentials
from . import test_refusal_branches
from . import test_stored_record_names
from . import test_secret_store_group

from . import test_config_parameter_allowlist
from . import test_initialize_state
