# mytest — multi-process network service

A minimal Rust service that demonstrates a **master process scheduling HTTP
tasks to worker child processes over a Unix domain socket**. Delivered as a
Docker image; all runtime settings come from environment variables and all
operations go through one script (`./run.sh`).

## Architecture

```
HTTP client
    |
    v
master process (container PID 1)
  - axum HTTP server, token auth
  - spawns N worker children from the same binary (--worker)
  - round-robin dispatch over one Unix socket connection per worker
    |
    | Unix domain socket + JSON Lines
    v
worker #0 .. #N-1   (execute echo / upper / reverse, return their own pid + result)
```

- No database, no files, no task history — restart clears everything.
- `worker_pid` in the `/tasks` response is the **child's** pid (never 1 inside
  the container), which proves the task was executed by a child process.

## Quick start (Docker)

```bash
cd mytest

# Build the image, start the container, and wait for /health:
WORKER_COUNT=3 HOST_PORT=8080 ./run.sh start

# Check status / logs / stop:
./run.sh status
./run.sh logs
./run.sh stop
```

`./run.sh start` builds the image if it is missing, removes any stale
container with the same name, starts a new one, and polls `/health` until the
service is ready. Use `HOST_PORT` if port 8080 is already taken.

## Test user (for validation)

| 项目 | 值 |
| --- | --- |
| 用户名 | `tester` |
| 令牌 | `test-token-1796009950` |
| 使用方式 | HTTP 请求头 `X-Api-Token: test-token-1796009950` |

The token is checked in memory only. Set `TEST_USER_TOKEN` to override it;
the new value becomes the valid token (no user table, no persistence).

## HTTP API

All endpoints require the `X-Api-Token` header. Missing or wrong token returns
`401 {"error":"unauthorized"}`.

### `GET /health`

```bash
curl -sS -H 'X-Api-Token: test-token-1796009950' http://127.0.0.1:8080/health
# {"status":"ok","workers":3}
```

`workers` equals the configured `WORKER_COUNT` once startup is complete.

### `POST /tasks`

Request body: `{"op":"echo"|"upper"|"reverse", "payload":"<string>"}`

```bash
curl -sS -X POST http://127.0.0.1:8080/tasks \
  -H 'X-Api-Token: test-token-1796009950' \
  -H 'Content-Type: application/json' \
  -d '{"op":"upper","payload":"hello"}'
# {"task_id":"1-0","worker_pid":9,"result":"HELLO"}
```

| Scenario | HTTP status |
| --- | --- |
| Valid request | 200 |
| Missing / wrong token | 401 |
| Bad JSON, unknown `op`, missing field | 400 |
| Selected worker unreachable / IPC timeout | 503 |

Repeat the request a few times: `worker_pid` should differ between calls
(round-robin) and should never be `1`.

## Configuration

Every setting is read from the process environment; there are no config files.

| Variable | Default | Meaning |
| --- | --- | --- |
| `LISTEN_ADDR` | `0.0.0.0:8080` | HTTP listen address inside the container |
| `WORKER_COUNT` | `2` | Number of worker child processes (must be > 0) |
| `IPC_SOCKET_PATH` | `/tmp/multi-process-service.sock` | Unix socket path inside the container |
| `TEST_USER_TOKEN` | `test-token-1796009950` | Test user token |

`./run.sh` has its own defaults for these variables (plus `IMAGE`, `TAG`,
`CONTAINER`, `HOST_PORT`) and passes them into the container with `-e`.
Example with a custom token and worker count:

```bash
WORKER_COUNT=4 TEST_USER_TOKEN=my-secret HOST_PORT=8081 ./run.sh start
curl -sS -H 'X-Api-Token: my-secret' http://127.0.0.1:8081/health
# {"status":"ok","workers":4}
```

## Local development (without Docker)

Rust (edition 2021) is the only requirement:

```bash
cargo test --locked
cargo build --release --locked
WORKER_COUNT=2 ./target/release/multi-process-service
```

To stop it, send `SIGINT`/`SIGTERM`; the master kills and reaps its workers and
removes the socket file.

## Notes

- The builder image is `rust:1-bookworm` so it can read the committed
  `Cargo.lock` (format v4); the runtime image is `debian:bookworm-slim`.
- Worker execution is intentionally trivial (`echo`/`upper`/`reverse`) — it
  exists to make the master -> socket -> worker -> response chain observable.
