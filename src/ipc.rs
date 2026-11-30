//! IPC message types and JSON Lines framing over a Unix domain socket.

use anyhow::{anyhow, Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{unix::OwnedReadHalf, unix::OwnedWriteHalf, UnixStream};

/// The three minimal, pure operations used to verify the scheduling chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Echo,
    Upper,
    Reverse,
}

/// Master -> worker message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRequest {
    pub task_id: String,
    pub op: Op,
    pub payload: String,
}

/// Worker -> master message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskResponse {
    pub task_id: String,
    pub worker_pid: u32,
    pub status: String, // "ok" | "error"
    pub result: String,
    pub error: Option<String>,
}

/// Execute one operation as a pure function.
pub fn apply_op(op: Op, payload: &str) -> String {
    match op {
        Op::Echo => payload.to_owned(),
        Op::Upper => payload.to_uppercase(),
        Op::Reverse => payload.chars().rev().collect(),
    }
}

/// Serialize a message as a single JSON line (newline escaped inside strings).
pub async fn write_json_line<W, T>(writer: &mut W, message: &T) -> Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut line = serde_json::to_string(message).context("serialize IPC message")?;
    line.push('\n');
    writer
        .write_all(line.as_bytes())
        .await
        .context("write IPC message")?;
    writer.flush().await.context("flush IPC message")?;
    Ok(())
}

/// Read exactly one JSON line. A clean EOF is reported as an error so callers
/// can treat a disconnected worker as unavailable.
pub async fn read_json_line<R, T>(reader: &mut R) -> Result<T>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    let mut line = String::new();
    let read = reader
        .read_line(&mut line)
        .await
        .context("read IPC message")?;
    if read == 0 {
        return Err(anyhow!("IPC peer closed the connection"));
    }
    serde_json::from_str(line.trim()).context("deserialize IPC message")
}

/// One long-lived worker connection. Read and write halves are kept separate
/// so a single task dispatch is a write followed by a read on the same socket.
pub struct WorkerConn {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
}

impl WorkerConn {
    pub fn new(stream: UnixStream) -> Self {
        let (read_half, write_half) = stream.into_split();
        Self {
            reader: BufReader::new(read_half),
            writer: write_half,
        }
    }

    /// Send a task and block until the matching response line arrives.
    pub async fn dispatch(&mut self, request: &TaskRequest) -> Result<TaskResponse> {
        write_json_line(&mut self.writer, request).await?;
        read_json_line(&mut self.reader).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::duplex;

    #[test]
    fn operations_are_correct() {
        assert_eq!(apply_op(Op::Echo, "hello"), "hello");
        assert_eq!(apply_op(Op::Upper, "hello"), "HELLO");
        assert_eq!(apply_op(Op::Reverse, "abc"), "cba");
        assert_eq!(apply_op(Op::Reverse, "a中b"), "b中a");
    }

    #[tokio::test]
    async fn json_line_roundtrip_with_newlines_in_payload() {
        let (mut a, mut b) = duplex(1024);
        let req = TaskRequest {
            task_id: "1-0".to_owned(),
            op: Op::Upper,
            payload: "line1\nline2".to_owned(),
        };
        write_json_line(&mut a, &req).await.unwrap();
        let mut reader = BufReader::new(&mut b);
        let decoded: TaskRequest = read_json_line(&mut reader).await.unwrap();
        assert_eq!(decoded.task_id, "1-0");
        assert_eq!(decoded.op, Op::Upper);
        assert_eq!(decoded.payload, "line1\nline2");
    }
}
