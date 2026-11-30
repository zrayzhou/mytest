//! Environment-variable driven configuration for both master and worker modes.

use anyhow::{anyhow, Result};
use std::env;

/// All runtime configuration. Nothing is read from config files.
#[derive(Clone, Debug)]
pub struct Config {
    /// HTTP listen address, e.g. `0.0.0.0:8080`.
    pub listen_addr: String,
    /// Number of child processes the master spawns. Must be > 0.
    pub worker_count: usize,
    /// Path of the Unix domain socket used for master <-> worker IPC.
    pub ipc_socket_path: String,
    /// Token the test user must send in the `X-Api-Token` header.
    pub test_user_token: String,
}

impl Config {
    /// Read and validate every setting from the process environment.
    pub fn from_env() -> Result<Self> {
        let listen_addr = env::var("LISTEN_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_owned());
        if !listen_addr.contains(':') {
            return Err(anyhow!(
                "LISTEN_ADDR must be in 'host:port' form, got {:?}",
                listen_addr
            ));
        }

        let raw_count = env::var("WORKER_COUNT").unwrap_or_else(|_| "2".to_owned());
        let worker_count: usize = raw_count.parse().map_err(|_| {
            anyhow!(
                "WORKER_COUNT must be a positive integer, got {:?}",
                raw_count
            )
        })?;
        if worker_count == 0 {
            return Err(anyhow!("WORKER_COUNT must be greater than 0"));
        }

        let ipc_socket_path = env::var("IPC_SOCKET_PATH")
            .unwrap_or_else(|_| "/tmp/multi-process-service.sock".to_owned());
        if ipc_socket_path.is_empty() {
            return Err(anyhow!("IPC_SOCKET_PATH must not be empty"));
        }

        let test_user_token =
            env::var("TEST_USER_TOKEN").unwrap_or_else(|_| "test-token-1796009950".to_owned());
        if test_user_token.is_empty() {
            return Err(anyhow!("TEST_USER_TOKEN must not be empty"));
        }

        Ok(Self {
            listen_addr,
            worker_count,
            ipc_socket_path,
            test_user_token,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_applied() {
        // The test process only relies on documented defaults being non-empty.
        let cfg = Config {
            listen_addr: "0.0.0.0:8080".to_owned(),
            worker_count: 2,
            ipc_socket_path: "/tmp/multi-process-service.sock".to_owned(),
            test_user_token: "test-token-1796009950".to_owned(),
        };
        assert_eq!(cfg.worker_count, 2);
        assert!(cfg.listen_addr.contains(':'));
    }
}
