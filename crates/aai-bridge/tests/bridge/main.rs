//! Integration tests of the Bridge. One test binary (several modules) to keep
//! link time and disk use down. Protocol and state-machine tests run over the
//! in-memory transport with a manual clock; `e2e` uses the real Noise/TCP
//! transport on loopback.

mod common;
mod confirm;
mod e2e;
mod halt;
mod leases;
mod pairing;
mod services;
