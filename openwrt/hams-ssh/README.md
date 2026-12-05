- `hams-ssh-certs` (POSIX sh + the `openssl` command line): turns the cached hams.com certificates into the daemon's `authorized_keys` (server) and
  `known_hosts` (client). All certificate checking happens here, never in the ssh daemon; see the header of the script. Tests: `tests/`, with a throwaway CA
  (`tests/test_throwaway_ca.py`), never the real one.
