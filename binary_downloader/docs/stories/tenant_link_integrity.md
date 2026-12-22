# Story: A tenant link always points at its own manifest's binary

As a site manager, I want a tenant link never to point at a version of another software package, so that the symlink named after one program never runs another program's binary.

- The active version of a `binary.tenant.link` must belong to the link's own manifest, on create and on every write, including an RPC write that skips the form's domain [@ANCHOR: binary_downloader:binary_tenant_link_check_version_matches_manifest]
