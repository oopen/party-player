#!/usr/bin/env bash
# Shared helpers for the cached rootless-Podman builder.
#
# All caches are persistent NAMED volumes and are never removed by the build/dev
# scripts. Removing/recreating the builder container keeps the warmed caches.

PARTY_BUILDER_CONTAINER="${PARTY_BUILDER_CONTAINER:-party-builder}"
PARTY_BUILDER_IMAGE="${PARTY_BUILDER_IMAGE:-localhost/party-player-builder:008}"

party_builder_volumes() {
  printf '%s\n' \
    party-cargo-registry \
    party-cargo-git \
    party-rustup \
    party-pnpm-store \
    party-sccache \
    party-cargo-target \
    party-node-modules \
    party-master-node-modules
}

party_builder_ensure() {
  local root="$1"
  local container="$PARTY_BUILDER_CONTAINER"
  local image="$PARTY_BUILDER_IMAGE"

  if ! command -v podman >/dev/null 2>&1; then
    echo "podman is required for container builds (use scripts/dev-native.sh on the host)" >&2
    return 1
  fi

  if ! podman image exists "$image"; then
    echo "Building pinned builder image '$image' from Containerfile..."
    podman build -t "$image" -f "$root/Containerfile" "$root/scripts"
  fi

  local volume
  while IFS= read -r volume; do
    if ! podman volume exists "$volume"; then
      podman volume create "$volume" >/dev/null
    fi
  done < <(party_builder_volumes)

  if ! podman container exists "$container"; then
    echo "Creating persistent builder container '$container'..."
    podman run -d --name "$container" --security-opt label=disable \
      -v "$root":/workspace -w /workspace \
      -v party-cargo-registry:/root/.cargo/registry \
      -v party-cargo-git:/root/.cargo/git \
      -v party-rustup:/root/.rustup \
      -v party-pnpm-store:/root/.local/share/pnpm/store \
      -v party-sccache:/root/.cache/sccache \
      -v party-cargo-target:/workspace/target \
      -v party-node-modules:/workspace/node_modules \
      -v party-master-node-modules:/workspace/apps/master/node_modules \
      "$image" sleep infinity >/dev/null
  elif ! podman container inspect -f '{{.State.Running}}' "$container" | grep -q true; then
    podman start "$container" >/dev/null
  fi
}
