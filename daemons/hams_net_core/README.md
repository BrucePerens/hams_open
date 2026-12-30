# hams_net_core

## Data structures

### `AcceptAll` [@ANCHOR: hams_net_core_fuzz_gossip_accept_all]

`fuzz/fuzz_targets/deprecation_gossip.rs`. A signature verifier for the deprecation-gossip fuzz target that accepts every signature, so that random input reaches the parsing behind the signature check, which is what is being fuzzed. It has no fields and exists only in the fuzz build.

### `AcceptAll` [@ANCHOR: hams_net_core_fuzz_list_accept_all]

`fuzz/fuzz_targets/signed_list_verify.rs`. A signature verifier for the signed-list fuzz target that accepts every signature, so that random input reaches the list parsing and its checks and is not stopped at the signature. It has no fields and exists only in the fuzz build.

### `C` [@ANCHOR: hams_net_core_fuzz_login_crypto]

`fuzz/fuzz_targets/login_respond.rs`. The fuzz target's stand-in for the cryptography provider: every hash returns nothing and signature checks give a fixed answer, so the fuzzer explores how the login code handles input text and failures. It has no fields and is never built into a product.

### `V` [@ANCHOR: hams_net_core_fuzz_login_verifier]

`fuzz/fuzz_targets/login_respond.rs`. The fuzz target's stand-in for the login verifier: it accepts any request and names the callsign K6BP, so that fuzzed input reaches the code that runs after a successful verification. It has no fields.

### `S` [@ANCHOR: hams_net_core_fuzz_login_sessions]

`fuzz/fuzz_targets/login_respond.rs`. The fuzz target's stand-in for the session opener: it always succeeds with a fixed session identifier and expiry, so the fuzzer can reach the response built after a session is opened. It has no fields.
