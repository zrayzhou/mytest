//! Child-process entry point: connect to the master over UDS and execute tasks.

use crate::config::Config;
use crate::ipc::{apply_op, read_json_line, write_json_line, TaskRequest, TaskResponse};
use anyhow::{anyhow, Result};
use std::time::Duration;
use tokio::io::BufReader;
use tokio::net::UnixStream;

/// Connect with a short retry window: the master binds the listener before it
/// spawns workers, but a little slack makes startup robust on slow systems.
async fn connect_with_retry(path: &str, attempts: usize) -> Result<UnixStream> {
    let mut last_error = None;
    for _ in 0..attempts {
        match UnixStream::connect(path).await {
            Ok(stream) => return Ok(stream),
            Err(err) => {
                last_error = Some(err);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    Err(anyhow!(
        "worker could not connect to IPC socket {:?}: {:?}",
        path,
        last_error
    ))
}

/// Run forever as a worker: read one task, execute it, write one response.
pub async fn run_worker(config: &Config) -> Result<()> {
    let stream = connect_with_retry(&config.ipc_socket_path, 50).await?;
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let pid = std::process::id();

    loop {
        let request: TaskRequest = match read_json_line(&mut reader).await {
            Ok(request) => request,
            Err(err) => {
                // Master went away or protocol error: nothing else to do.
                return Err(err);
            }
        };

        let result = apply_op(request.op, &request.payload);
        let response = TaskResponse {
            task_id: request.task_id,
            worker_pid: pid,
            status: "ok".to_owned(),
            result,
            error: None,
        };
        write_json_line(&mut write_half, &response).await?;
    }
}
