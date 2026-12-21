# H3 Disposable 3-Node OpenPBS Lab Topology

This directory extends the H2 single-host lab into a disposable 3-node OpenPBS `23.06.06` cluster:

- `pbs-ctrl.internal`: OpenPBS `pbs_server`, `pbs_sched`, `pbs_comm` (`PBS_START_MOM=0`)
- `pbs-exec-01.internal`: Execution MOM node (`PBS_START_MOM=1`)
- `pbs-exec-02.internal`: Execution MOM node (`PBS_START_MOM=1`)

## Qualification Scope

1. Verify both execution MOMs register and report healthy `free` / `job-busy` states in `pbsnodes -a -F json`.
2. Verify multi-node `select=2:...` allocations span both execution hosts via OpenPBS placement (`exec_vnode` `+` expressions) without any Cuprum-side placement logic.
3. Verify failure modes cleanly: MOM `down`/`offline` -> `NodeFailed` job reconciliation, service restart job recovery via `CUPRUM_IDEMPOTENCY_KEY`, and stale node detection.
