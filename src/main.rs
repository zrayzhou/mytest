//! Multi-process network service.
//!
//! A single binary with two modes:
//!   * default  -> master (HTTP server, scheduler, process supervisor)
//!   * --worker -> child process (executes tasks received over a Unix socket)

mod config;
mod http_api;
mod ipc;
mod worker;

use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use anyhow::{anyhow, Context, Result};
use tokio::{
    net::{TcpListener, UnixListener},
    signal,
    sync::{watch, Mutex},
};

use crate::{
    config::Config,
    http_api::AppState,
    ipc::{Op, TaskRequest, TaskResponse, WorkerConn},
};

/// A pool of long-lived worker connections with round-robin scheduling.
/// Each connection is mutex-guarded so one request/response pair never
/// interleaves with another on the same socket.
struct WorkerPool {
    connections: Vec<Arc<Mutex<WorkerConn>>>,
    next: AtomicUsize,
    task_counter: AtomicUsize,
    master_pid: u32,
}

impl WorkerPool {
    fn worker_count(&self) -> usize {
        self.connections.len()
    }

    async fn dispatch(&self, op: Op, payload: String) -> Result<TaskResponse> {
        if self.connections.is_empty() {
            return Err(anyhow!("no workers available"));
        }

        let index = self.next.fetch_add(1, Ordering::Relaxed) % self.connections.len();
        let task_id = format!(
            "{}-{}",
            self.master_pid,
            self.task_counter.fetch_add(1, Ordering::Relaxed)
        );
        let request = TaskRequest {
            task_id: task_id.clone(),
            op,
            payload,
        };

        let mut guard =
            tokio::time::timeout(Duration::from_secs(10), self.connections[index].lock())
                .await
                .map_err(|_| anyhow!("worker {index} is busy"))?;
        let response = tokio::time::timeout(Duration::from_secs(10), guard.dispatch(&request))
            .await
            .map_err(|_| anyhow!("worker {index} did not respond in time"))??;

        if response.task_id != task_id {
            return Err(anyhow!("worker {index} returned a mismatched task_id"));
        }
        Ok(response)
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let is_worker = std::env::args().skip(1).any(|arg| arg == "--worker");
    let config = Config::from_env()?;

    if is_worker {
        worker::run_worker(&config).await
    } else {
        run_master(config).await
    }
}

/// Master process: bind IPC, spawn and wait for workers, serve HTTP, then
/// gracefully tear everything down on SIGTERM/SIGINT.
async fn run_master(config: Config) -> Result<()> {
    let socket_path = Path::new(&config.ipc_socket_path);
    if let Some(parent) = socket_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("create IPC parent directory {parent:?}"))?;
        }
    }
    if socket_path.exists() {
        fs::remove_file(socket_path)
            .with_context(|| format!("remove stale IPC socket {socket_path:?}"))?;
    }

    // Bind before spawning so workers never hit a "socket not ready" error.
    let ipc_listener = UnixListener::bind(socket_path).context("bind IPC unix listener")?;

    let executable = std::env::current_exe().context("locate current executable")?;
    let mut children = Vec::with_capacity(config.worker_count);
    for id in 0..config.worker_count {
        let child = tokio::process::Command::new(&executable)
            .arg("--worker")
            .env("WORKER_ID", id.to_string())
            .env("IPC_SOCKET_PATH", &config.ipc_socket_path)
            .spawn()
            .with_context(|| format!("spawn worker {id}"))?;
        children.push(child);
    }

    // Wait until every worker has connected before accepting HTTP traffic.
    let mut connections = Vec::with_capacity(config.worker_count);
    for _ in 0..config.worker_count {
        let (stream, _peer) = tokio::time::timeout(Duration::from_secs(10), ipc_listener.accept())
            .await
            .map_err(|_| anyhow!("timed out waiting for workers to connect"))?
            .context("accept worker connection")?;
        connections.push(Arc::new(Mutex::new(WorkerConn::new(stream))));
    }

    let pool = Arc::new(WorkerPool {
        connections,
        next: AtomicUsize::new(0),
        task_counter: AtomicUsize::new(0),
        master_pid: std::process::id(),
    });
    let state = AppState {
        config: config.clone(),
        pool: pool.clone(),
    };
    let app = http_api::router(state);

    let tcp_listener = TcpListener::bind(&config.listen_addr)
        .await
        .with_context(|| format!("bind HTTP listener {}", config.listen_addr))?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let signal_tx = shutdown_tx.clone();
    tokio::spawn(async move {
        wait_for_shutdown_signal().await;
        let _ = signal_tx.send(true);
    });

    let mut server_shutdown = shutdown_rx.clone();
    let server = axum::serve(tcp_listener, app).with_graceful_shutdown(async move {
        let _ = server_shutdown.changed().await;
    });

    println!(
        "[master] pid={} http={} workers={}",
        std::process::id(),
        config.listen_addr,
        config.worker_count
    );

    let result = server.await.context("HTTP server failed");

    // Stop and reap every child, then remove the socket file.
    for (id, mut child) in children.into_iter().enumerate() {
        let _ = child.kill().await;
        let _ = child.wait().await;
        println!("[master] worker {id} stopped");
    }
    if socket_path.exists() {
        let _ = fs::remove_file(socket_path);
    }

    result
}

#[cfg(unix)]
async fn wait_for_shutdown_signal() {
    let mut sigterm = match signal::unix::signal(signal::unix::SignalKind::terminate()) {
        Ok(stream) => stream,
        Err(_) => return,
    };
    tokio::select! {
        _ = sigterm.recv() => {}
        _ = signal::ctrl_c() => {}
    }
}

#[cfg(not(unix))]
async fn wait_for_shutdown_signal() {
    let _ = signal::ctrl_c().await;
}
