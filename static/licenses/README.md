# Cryptographic dependency notices

The Global client uses ring 0.17.14 and untrusted 0.9.0 for local RSA certificate
proofs. The files in this directory are copied verbatim from the corresponding
crates.io distributions, including ring's BoringSSL/fiat/once_cell notices.

Sources: https://crates.io/crates/ring/0.17.14 and
https://crates.io/crates/untrusted/0.9.0.

Windows and macOS bundles include this directory as ThirdPartyLicenses.
