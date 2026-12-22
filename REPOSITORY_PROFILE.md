# Repository Profile: CUPRUM

## Purpose
CUPRUM is a local-first engineering environment manager and compute control plane. Its Rust control plane provisions reproducible Linux toolchains and executes engineering workloads in isolated, rootless OCI environments.

## Primary responsibilities
- Host and architecture preflight checks.
- Tool registry, dependency resolution, and environment lifecycle.
- Rootless Podman/Buildah workload execution.
- Job scheduling, result handling, and local state persistence.
- Least-privilege execution policy and explicit hardware/network access.
- Bounded adapters for optional external services.

## Ecosystem role
CUPRUM is the execution and environment foundation for engineering and research workloads. Applications such as WORKLINE and RADAR can use its managed toolchains; CIRCUITS can coordinate research that executes through its approved workload interfaces.

## Scope boundary
CUPRUM manages environments, tools, execution, and policy. It should not absorb each application's domain logic, duplicate their agent reasoning, or silently execute untrusted generated commands.

## Suggested GitHub topics
`rust`, `linux`, `podman`, `containers`, `engineering-tools`, `reproducible-builds`, `developer-environment`

## Status discipline
Keep catalog metadata, verified installation, isolated build evidence, and executed workload qualification as separate states.
