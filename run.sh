#!/bin/sh
# Single control script for the multi-process service.
# All configuration comes from environment variables (defaults below).
set -eu

REPO_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cd "$REPO_DIR"

IMAGE="${IMAGE:-multi-process-service}"
TAG="${TAG:-local}"
CONTAINER="${CONTAINER:-multi-process-service}"
HOST_PORT="${HOST_PORT:-8080}"
LISTEN_ADDR="${LISTEN_ADDR:-0.0.0.0:8080}"
WORKER_COUNT="${WORKER_COUNT:-2}"
IPC_SOCKET_PATH="${IPC_SOCKET_PATH:-/tmp/multi-process-service.sock}"
TEST_USER_TOKEN="${TEST_USER_TOKEN:-test-token-1796009950}"

# Derive the container-side port from LISTEN_ADDR (host:port).
CONTAINER_PORT="${LISTEN_ADDR##*:}"

usage() {
    cat <<EOF
Usage: $0 <command>

Commands:
  build    Build the Docker image ${IMAGE}:${TAG}
  start    Build if needed, (re)start the container, wait until healthy
  stop     Stop and remove the container
  status   Show container status (non-zero exit if not running)
  logs     Follow container logs

Configuration (environment variables):
  IMAGE=${IMAGE}
  TAG=${TAG}
  CONTAINER=${CONTAINER}
  HOST_PORT=${HOST_PORT}
  LISTEN_ADDR=${LISTEN_ADDR}
  WORKER_COUNT=${WORKER_COUNT}
  IPC_SOCKET_PATH=${IPC_SOCKET_PATH}
  TEST_USER_TOKEN=${TEST_USER_TOKEN}
EOF
}

container_exists() {
    docker container inspect "$CONTAINER" >/dev/null 2>&1
}

# Unlike container_exists(), this returns 0 only when the container object
# exists AND is actually running. A stopped-but-not-removed container must
# not be reported as healthy by `status`.
container_running() {
    [ "$(docker inspect -f '{{.State.Running}}' "$CONTAINER" 2>/dev/null)" = "true" ]
}

image_exists() {
    docker image inspect "${IMAGE}:${TAG}" >/dev/null 2>&1
}

wait_for_health() {
    max_attempts=30
    attempt=1
    while [ "$attempt" -le "$max_attempts" ]; do
        if curl -fsS -H "X-Api-Token: ${TEST_USER_TOKEN}" \
            "http://127.0.0.1:${HOST_PORT}/health" >/dev/null 2>&1; then
            return 0
        fi
        attempt=$((attempt + 1))
        sleep 1
    done
    return 1
}

case "${1:-}" in
    build)
        docker build -t "${IMAGE}:${TAG}" .
        ;;
    start)
        if ! image_exists; then
            echo "==> Building image ${IMAGE}:${TAG}"
            docker build -t "${IMAGE}:${TAG}" .
        fi
        if container_exists; then
            echo "==> Removing existing container ${CONTAINER}"
            docker rm -f "$CONTAINER" >/dev/null
        fi
        echo "==> Starting ${CONTAINER}: host ${HOST_PORT} -> container ${CONTAINER_PORT}, workers=${WORKER_COUNT}"
        docker run -d --name "$CONTAINER" \
            -p "${HOST_PORT}:${CONTAINER_PORT}" \
            -e "LISTEN_ADDR=${LISTEN_ADDR}" \
            -e "WORKER_COUNT=${WORKER_COUNT}" \
            -e "IPC_SOCKET_PATH=${IPC_SOCKET_PATH}" \
            -e "TEST_USER_TOKEN=${TEST_USER_TOKEN}" \
            "${IMAGE}:${TAG}" >/dev/null
        if wait_for_health; then
            echo "==> Service is healthy:"
            curl -sS -H "X-Api-Token: ${TEST_USER_TOKEN}" "http://127.0.0.1:${HOST_PORT}/health"
            echo
        else
            echo "ERROR: service did not become healthy in time; run '$0 logs' for details." >&2
            exit 1
        fi
        ;;
    stop)
        if container_exists; then
            docker rm -f "$CONTAINER" >/dev/null
            echo "==> Stopped and removed ${CONTAINER}"
        else
            echo "==> Container ${CONTAINER} is not running"
        fi
        ;;
    status)
        if container_running; then
            docker ps --filter "name=^/${CONTAINER}$" \
                --format 'table {{.Names}}\t{{.Status}}\t{{.Ports}}'
        else
            echo "Container ${CONTAINER} is not running" >&2
            exit 1
        fi
        ;;
    logs)
        docker logs -f "$CONTAINER"
        ;;
    -h|--help|help|"")
        usage
        ;;
    *)
        echo "Unknown command: $1" >&2
        usage >&2
        exit 1
        ;;
esac
