# H2 Isolated Single-Host OpenPBS 23.06.06 Lab

This directory defines a reproducible, isolated single-host OpenPBS lab pinned to OpenPBS **`23.06.06`** for validating Cuprum's H2 scheduler adapter.

## Contents

- `Containerfile`: Builds OpenPBS `23.06.06` from source on Rocky Linux 9 and configures `/opt/pbs` and `/etc/pbs.conf`.
- `pbs.conf.template`: Single-host OpenPBS configuration (`server + sched + comm + mom` on `pbs-lab-01.internal`).
- `run-lab-smoke.sh`: Non-root per-user smoke test validating `qstat`, `qsub`, `qdel`, `pbsnodes`, and `cuprum hpc scheduler`.

## Security & Scope Notes

- This lab is strictly an isolated qualification environment and is **not** a production multi-node deployment (`H3`) or HA control plane.
- `run-lab-smoke.sh` submits jobs strictly as the active unprivileged user (never as a shared privileged submission identity).
