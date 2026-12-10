//! Grouped integration test binary for server-storage-reads to reduce link overhead.

mod connection_row_controls;
mod isolated;
mod metadata_diagnosis;
mod network_envelope;
mod network_policies;
mod owned_controls;
mod owner_secret_controls;
mod private;
mod request_ipc;
mod response_ipc;
mod stream_child;
mod tls_literal_boundary;
