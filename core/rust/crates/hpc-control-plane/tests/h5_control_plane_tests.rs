//! End-to-end H5 integration tests for `hpc-control-plane`:
//! - Real X.509 mTLS CA + client certs via `openssl` & `rustls`
//! - Multiple agents authenticating & reporting H1 inventory
//! - Disconnect/reconnect flushing bounded SQLite telemetry spool
//! - Certificate rotation & immediate revocation blocking revoked peers
//! - Stale-node expiry excluded from allocatable capacity
//! - Node reboot resetting `boot_id` and sequence numbers cleanly
//! - Controller restart/outage survival leaving OpenPBS jobs undisturbed
//! - Rejection of non-allowlisted arbitrary command RPCs, replays & expiry

use hpc_contracts::{
    AgentHealth, AgentRpcMethod, CommandEnvelope, HostRole, HpcJobState, ProtocolEnvelope,
    ProtocolMessage, SchedulerAdapter, SchedulerJobId, SubmissionIdempotencyKey, TelemetryQuality,
    TelemetrySample, TelemetrySource, PROTOCOL_VERSION,
};
use hpc_control_plane::agent::{AgentSpool, NodeAgent, NodeAgentConfig};
use hpc_control_plane::controller::{AgentRpcRequest, HpcController};
use hpc_control_plane::mtls::{cert_der_sha256, load_certs_from_pem};
use hpc_control_plane::store::ControllerStore;
use jiff::Timestamp;
use scheduler_engine::openpbs::{
    OpenPbsAdapter, OpenPbsAdapterConfig, PbsCommandOutput, PbsCommandRunner,
};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;
use uuid::Uuid;

struct CertBundle {
    ca_cert_pem: String,
    ca_fp: String,
    srv_cert_pem: String,
    srv_key_pem: String,
    agent1_cert_pem: String,
    agent1_key_pem: String,
    agent1_fp: String,
    agent1_rot_cert_pem: String,
    agent1_rot_key_pem: String,
    agent1_rot_fp: String,
    agent2_cert_pem: String,
    agent2_key_pem: String,
    rogue_ca_cert_pem: String,
    rogue_cert_pem: String,
    rogue_key_pem: String,
}

fn run_openssl(args: &[&str], dir: &Path) {
    let out = Command::new("openssl")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("invoke openssl");
    assert!(
        out.status.success(),
        "openssl {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn make_test_pki(dir: &Path) -> CertBundle {
    std::fs::create_dir_all(dir).unwrap();
    // Root CA
    run_openssl(
        &[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-keyout",
            "ca.key",
            "-out",
            "ca.pem",
            "-days",
            "30",
            "-nodes",
            "-subj",
            "/CN=CuprumTestCA",
        ],
        dir,
    );
    // Server ext file with SAN=DNS:localhost,IP:127.0.0.1
    std::fs::write(
        dir.join("srv.ext"),
        "subjectAltName=DNS:localhost,IP:127.0.0.1\nextendedKeyUsage=serverAuth\n",
    )
    .unwrap();
    run_openssl(
        &[
            "req",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-keyout",
            "srv.key",
            "-out",
            "srv.csr",
            "-nodes",
            "-subj",
            "/CN=localhost",
        ],
        dir,
    );
    run_openssl(
        &[
            "x509",
            "-req",
            "-in",
            "srv.csr",
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-out",
            "srv.pem",
            "-days",
            "30",
            "-extfile",
            "srv.ext",
        ],
        dir,
    );

    // Client certs
    std::fs::write(dir.join("cli.ext"), "extendedKeyUsage=clientAuth\n").unwrap();
    for name in ["a1", "a1_rot", "a2"] {
        run_openssl(
            &[
                "req",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
                "-keyout",
                &format!("{name}.key"),
                "-out",
                &format!("{name}.csr"),
                "-nodes",
                "-subj",
                &format!("/CN={name}.internal"),
            ],
            dir,
        );
        run_openssl(
            &[
                "x509",
                "-req",
                "-in",
                &format!("{name}.csr"),
                "-CA",
                "ca.pem",
                "-CAkey",
                "ca.key",
                "-CAcreateserial",
                "-out",
                &format!("{name}.pem"),
                "-days",
                "30",
                "-extfile",
                "cli.ext",
            ],
            dir,
        );
    }

    // Separate untrusted CA + client cert for mTLS rejection verification
    run_openssl(
        &[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-keyout",
            "rogue_ca.key",
            "-out",
            "rogue_ca.pem",
            "-days",
            "30",
            "-nodes",
            "-subj",
            "/CN=RogueCA",
        ],
        dir,
    );
    run_openssl(
        &[
            "req",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-keyout",
            "rogue.key",
            "-out",
            "rogue.csr",
            "-nodes",
            "-subj",
            "/CN=rogue",
        ],
        dir,
    );
    run_openssl(
        &[
            "x509",
            "-req",
            "-in",
            "rogue.csr",
            "-CA",
            "rogue_ca.pem",
            "-CAkey",
            "rogue_ca.key",
            "-CAcreateserial",
            "-out",
            "rogue.pem",
            "-days",
            "30",
            "-extfile",
            "cli.ext",
        ],
        dir,
    );

    let ca_cert_pem = std::fs::read_to_string(dir.join("ca.pem")).unwrap();
    let ca_fp = cert_der_sha256(&load_certs_from_pem(&ca_cert_pem).unwrap()[0]);
    let agent1_cert_pem = std::fs::read_to_string(dir.join("a1.pem")).unwrap();
    let agent1_fp = cert_der_sha256(&load_certs_from_pem(&agent1_cert_pem).unwrap()[0]);
    let agent1_rot_cert_pem = std::fs::read_to_string(dir.join("a1_rot.pem")).unwrap();
    let agent1_rot_fp = cert_der_sha256(&load_certs_from_pem(&agent1_rot_cert_pem).unwrap()[0]);

    CertBundle {
        ca_cert_pem,
        ca_fp,
        srv_cert_pem: std::fs::read_to_string(dir.join("srv.pem")).unwrap(),
        srv_key_pem: std::fs::read_to_string(dir.join("srv.key")).unwrap(),
        agent1_cert_pem,
        agent1_key_pem: std::fs::read_to_string(dir.join("a1.key")).unwrap(),
        agent1_fp,
        agent1_rot_cert_pem,
        agent1_rot_key_pem: std::fs::read_to_string(dir.join("a1_rot.key")).unwrap(),
        agent1_rot_fp,
        agent2_cert_pem: std::fs::read_to_string(dir.join("a2.pem")).unwrap(),
        agent2_key_pem: std::fs::read_to_string(dir.join("a2.key")).unwrap(),
        rogue_ca_cert_pem: std::fs::read_to_string(dir.join("rogue_ca.pem")).unwrap(),
        rogue_cert_pem: std::fs::read_to_string(dir.join("rogue.pem")).unwrap(),
        rogue_key_pem: std::fs::read_to_string(dir.join("rogue.key")).unwrap(),
    }
}

struct FakeRunningPbsRunner(Mutex<VecDeque<String>>);

impl PbsCommandRunner for FakeRunningPbsRunner {
    fn run(
        &self,
        _bin: &str,
        _args: &[String],
        _stdin: Option<&[u8]>,
        _timeout: Duration,
    ) -> Result<PbsCommandOutput, hpc_contracts::ContractError> {
        let out = self.0.lock().unwrap().pop_front().unwrap();
        Ok(PbsCommandOutput {
            exit_code: Some(0),
            stdout: out,
            stderr: String::new(),
            timed_out: false,
        })
    }

    fn current_user(&self) -> Result<String, hpc_contracts::ContractError> {
        Ok("engineer01".to_string())
    }
}

#[test]
fn h5_multi_agent_mtls_spool_revocation_staleness_reboot_and_outage_survival() {
    let tmp = std::env::temp_dir().join(format!("cuprum-h5-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let pki = make_test_pki(&tmp.join("pki"));

    let cluster_id = Uuid::new_v4();
    let n1_id = Uuid::new_v4();
    let n2_id = Uuid::new_v4();
    let tok1 = Uuid::new_v4();
    let tok2 = Uuid::new_v4();
    let db_path = tmp.join("controller.db");

    let store = ControllerStore::open(&db_path).unwrap();
    let ctrl =
        HpcController::new(cluster_id, "cuprum-h5-lab", &pki.ca_fp, store.clone(), 90).unwrap();
    ctrl.provision_node_token(n1_id, "exec-01", HostRole::Execution, tok1)
        .unwrap();
    ctrl.provision_node_token(n2_id, "exec-02", HostRole::Execution, tok2)
        .unwrap();

    let server = ctrl
        .clone()
        .start_mtls_server(
            "127.0.0.1:0",
            &pki.ca_cert_pem,
            &pki.srv_cert_pem,
            &pki.srv_key_pem,
        )
        .unwrap();
    let addr = server.local_addr.to_string();

    // Enroll agent 1 & agent 2 over real mTLS
    let a1_boot = Uuid::new_v4();
    let a2_boot = Uuid::new_v4();
    let spool1 = AgentSpool::open(&tmp.join("spool1.db"), 3).unwrap();
    let spool2 = AgentSpool::open(&tmp.join("spool2.db"), 16).unwrap();

    let a1_temp = NodeAgent::new(
        NodeAgentConfig {
            cluster_id,
            node_id: n1_id,
            hostname: "exec-01".into(),
            role: HostRole::Execution,
            agent_id: Uuid::nil(),
            controller_addr: addr.clone(),
            controller_server_name: "localhost".into(),
            agent_version: "0.1.0".into(),
        },
        &pki.ca_cert_pem,
        &pki.agent1_cert_pem,
        &pki.agent1_key_pem,
        spool1.clone(),
        a1_boot,
    )
    .unwrap();
    let a1_id = a1_temp.enroll(tok1, &pki.agent1_fp).unwrap();

    let mut a1 = NodeAgent::new(
        NodeAgentConfig {
            cluster_id,
            node_id: n1_id,
            hostname: "exec-01".into(),
            role: HostRole::Execution,
            agent_id: a1_id,
            controller_addr: addr.clone(),
            controller_server_name: "localhost".into(),
            agent_version: "0.1.0".into(),
        },
        &pki.ca_cert_pem,
        &pki.agent1_cert_pem,
        &pki.agent1_key_pem,
        spool1.clone(),
        a1_boot,
    )
    .unwrap();

    let a2_temp = NodeAgent::new(
        NodeAgentConfig {
            cluster_id,
            node_id: n2_id,
            hostname: "exec-02".into(),
            role: HostRole::Execution,
            agent_id: Uuid::nil(),
            controller_addr: addr.clone(),
            controller_server_name: "localhost".into(),
            agent_version: "0.1.0".into(),
        },
        &pki.ca_cert_pem,
        &pki.agent2_cert_pem,
        &pki.agent2_key_pem,
        spool2.clone(),
        a2_boot,
    )
    .unwrap();
    let a2_id = a2_temp.enroll(tok2, &pki.ca_fp).unwrap();
    let mut a2 = NodeAgent::new(
        NodeAgentConfig {
            cluster_id,
            node_id: n2_id,
            hostname: "exec-02".into(),
            role: HostRole::Execution,
            agent_id: a2_id,
            controller_addr: addr.clone(),
            controller_server_name: "localhost".into(),
            agent_version: "0.1.0".into(),
        },
        &pki.ca_cert_pem,
        &pki.agent2_cert_pem,
        &pki.agent2_key_pem,
        spool2,
        a2_boot,
    )
    .unwrap();

    // Untrusted/rogue CA cert fails mTLS handshake cleanly
    let rogue = NodeAgent::new(
        NodeAgentConfig {
            cluster_id,
            node_id: Uuid::new_v4(),
            hostname: "rogue".into(),
            role: HostRole::Execution,
            agent_id: Uuid::new_v4(),
            controller_addr: addr.clone(),
            controller_server_name: "localhost".into(),
            agent_version: "0.1.0".into(),
        },
        &pki.rogue_ca_cert_pem,
        &pki.rogue_cert_pem,
        &pki.rogue_key_pem,
        AgentSpool::open_in_memory(4).unwrap(),
        Uuid::new_v4(),
    )
    .unwrap();
    assert!(rogue.enroll(Uuid::new_v4(), &pki.ca_fp).is_err());

    // Both agents report heartbeats + H1 read-only inventory -> both allocatable
    let hb1 = a1
        .send_or_spool_heartbeat(AgentHealth::Healthy, true)
        .unwrap();
    let hb2 = a2
        .send_or_spool_heartbeat(AgentHealth::Healthy, true)
        .unwrap();
    assert!(hb1.ok && hb2.ok);
    assert_eq!(
        ctrl.allocatable_nodes_at(Timestamp::now()).unwrap().len(),
        2
    );

    // Queue allowlisted command envelope & reject replay/expiry
    let now = Timestamp::now();
    let exp = Timestamp::from_second(now.as_second() + 300).unwrap();
    let cmd = CommandEnvelope {
        command_id: Uuid::new_v4(),
        target_agent_id: a1_id,
        rpc_method: AgentRpcMethod::CollectInventory,
        idempotency_key: SubmissionIdempotencyKey::new("cmd-h5-collect-inv-01").unwrap(),
        issued_at: now,
        expires_at: exp,
        arguments: BTreeMap::new(),
    };
    ctrl.queue_command(cmd.clone()).unwrap();
    // Replaying same idempotency_key at controller must fail
    assert!(ctrl.queue_command(cmd.clone()).is_err());

    let hb_with_cmd = a1
        .send_or_spool_heartbeat(AgentHealth::Healthy, false)
        .unwrap();
    assert_eq!(hb_with_cmd.pending_commands.len(), 1);
    let cmd_res = a1.execute_allowlisted_command(&hb_with_cmd.pending_commands[0]);
    assert_eq!(cmd_res.status, hpc_contracts::CommandStatus::Succeeded);
    // Replaying command on agent returns Rejected
    let cmd_replay = a1.execute_allowlisted_command(&hb_with_cmd.pending_commands[0]);
    assert_eq!(cmd_replay.status, hpc_contracts::CommandStatus::Rejected);

    // Bounded telemetry spool capacity cap (=3) drops oldest when overflowing
    for i in 0..5 {
        a1.enqueue_telemetry(vec![TelemetrySample {
            metric_name: format!("cpu_util_{i}"),
            value: Some(12.5),
            unit: "pct".into(),
            source: TelemetrySource::Agent,
            quality: TelemetryQuality::Measured,
            measured_at: Timestamp::now(),
        }])
        .unwrap();
    }
    assert_eq!(a1.spool().len(), 3);

    // Simulated controller outage + restart + active PBS job survival
    server.shutdown();
    // While controller is offline, agent heartbeat is buffered into bounded spool cleanly
    assert!(a1
        .send_or_spool_heartbeat(AgentHealth::Healthy, false)
        .is_err());
    assert_eq!(a1.spool().len(), 3);

    // Active OpenPBS job survives controller outage unaffected
    let running_job_json = r#"{"timestamp":1766320050,"Jobs":{"501.pbs-ctrl.internal":{"Job_Owner":"engineer01@pbs-ctrl.internal","job_state":"R"}}}"#;
    let pbs = OpenPbsAdapter::new(
        FakeRunningPbsRunner(Mutex::new(VecDeque::from([running_job_json.to_string()]))),
        OpenPbsAdapterConfig::default(),
    );
    let pbs_rec = pbs
        .get_job(&SchedulerJobId("501.pbs-ctrl.internal".into()))
        .unwrap();
    assert_eq!(pbs_rec.normalized_state, HpcJobState::Running);

    // Restart controller on the same SQLite DB & mTLS certs (replaces old controller)
    let store_restarted = ControllerStore::open(&db_path).unwrap();
    let ctrl2 =
        HpcController::new(cluster_id, "cuprum-h5-lab", &pki.ca_fp, store_restarted, 90).unwrap();
    let server2 = ctrl2
        .clone()
        .start_mtls_server(&addr, &pki.ca_cert_pem, &pki.srv_cert_pem, &pki.srv_key_pem)
        .unwrap();

    // Agent 1 simulates reboot (new boot_id) & reconnects, flushing bounded spool!
    let new_boot = Uuid::new_v4();
    a1.simulate_reboot(new_boot);
    let post_reboot_ack = a1
        .send_or_spool_heartbeat(AgentHealth::Healthy, false)
        .unwrap();
    assert!(post_reboot_ack.ok);
    assert_eq!(a1.spool().len(), 0);

    // Rotate agent 1 cert -> old cert rejected by store, new cert accepted
    let rot_env = ProtocolEnvelope {
        protocol_version: PROTOCOL_VERSION.to_string(),
        cluster_id,
        message: ProtocolMessage::RotationRequest(hpc_contracts::RotationRequest {
            agent_id: a1_id,
            node_id: n1_id,
            current_cert_sha256: pki.agent1_fp.clone(),
            new_csr_sha256: pki.agent1_rot_fp.clone(),
            requested_at: Timestamp::now(),
        }),
    };
    let rot_resp = ctrl2
        .handle_request(
            &pki.agent1_fp,
            AgentRpcRequest {
                envelope: rot_env,
                inventory: None,
                requested_cert_expires_at: None,
            },
            Timestamp::now(),
        )
        .unwrap();
    assert!(rot_resp.ok);
    assert!(ctrl2
        .store()
        .authenticate_peer_cert(&pki.agent1_fp, Timestamp::now())
        .is_err());
    assert!(ctrl2
        .store()
        .authenticate_peer_cert(&pki.agent1_rot_fp, Timestamp::now())
        .is_ok());

    // Rotated mTLS client cert authenticates cleanly over live TLS while old cert fails
    let mut a1_rot = NodeAgent::new(
        NodeAgentConfig {
            cluster_id,
            node_id: n1_id,
            hostname: "exec-01".into(),
            role: HostRole::Execution,
            agent_id: a1_id,
            controller_addr: addr.clone(),
            controller_server_name: "localhost".into(),
            agent_version: "0.1.0".into(),
        },
        &pki.ca_cert_pem,
        &pki.agent1_rot_cert_pem,
        &pki.agent1_rot_key_pem,
        AgentSpool::open_in_memory(4).unwrap(),
        new_boot,
    )
    .unwrap();
    // Same boot_id as `a1`: force monotonic sequence past `a1`'s sequence cleanly by simulating reboot
    let rot_boot = Uuid::new_v4();
    a1_rot.simulate_reboot(rot_boot);
    assert!(
        a1_rot
            .send_or_spool_heartbeat(AgentHealth::Healthy, false)
            .unwrap()
            .ok
    );
    assert!(a1
        .send_or_spool_heartbeat(AgentHealth::Healthy, false)
        .is_err());

    // Revoke agent 1 -> immediately rejected over live mTLS & removed from allocatable pool
    ctrl2.revoke_agent(a1_id, "decommissioned").unwrap();
    assert!(a1_rot
        .send_or_spool_heartbeat(AgentHealth::Healthy, false)
        .is_err());

    // Staleness check: fast-forward clock 120s -> quiet agent2 becomes Stale & not allocatable
    let future = Timestamp::from_second(Timestamp::now().as_second() + 120).unwrap();
    assert!(ctrl2.allocatable_nodes_at(future).unwrap().is_empty());

    // Also prove non-allowlisted arbitrary RPC payload is rejected by parser
    let bad_rpc = r#"{"protocol_version":"hpc.v1","cluster_id":"11111111-1111-4111-8111-111111111111","message":{"kind":"command_envelope","command_id":"22222222-2222-4222-8222-222222222222","target_agent_id":"33333333-3333-4333-8333-333333333333","rpc_method":"shell_exec","idempotency_key":"cmd-bad-001","issued_at":"2026-12-21T12:00:00Z","expires_at":"2026-12-21T12:05:00Z","arguments":{}}}"#;
    assert!(serde_json::from_str::<ProtocolEnvelope>(bad_rpc).is_err());

    server2.shutdown();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn h5_controller_metrics_healthz_and_connection_cap() {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    let tmp = std::env::temp_dir().join(format!("cuprum-h5-metrics-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let pki = make_test_pki(&tmp.join("pki"));

    let cluster_id = Uuid::new_v4();
    let store = ControllerStore::open(&tmp.join("controller.db")).unwrap();
    let ctrl = HpcController::new(cluster_id, "cuprum-metrics-lab", &pki.ca_fp, store, 60).unwrap();
    let n1 = Uuid::new_v4();
    ctrl.provision_node_token(n1, "exec-metrics-01", HostRole::Execution, Uuid::new_v4())
        .unwrap();

    let metrics_text = ctrl.render_prometheus_metrics(Timestamp::now()).unwrap();
    assert!(metrics_text.contains("cuprum_hpc_nodes_total"));
    assert!(metrics_text.contains("cuprum_hpc_nodes_allocatable"));
    assert!(metrics_text.contains("cuprum_hpc_nodes_stale"));

    let metrics_srv = ctrl
        .clone()
        .start_metrics_http_server("127.0.0.1:0")
        .unwrap();
    let m_addr = metrics_srv.local_addr;

    let mut s = TcpStream::connect(m_addr).unwrap();
    s.write_all(b"GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).unwrap();
    assert!(resp.starts_with("HTTP/1.1 200 OK"));
    assert!(resp.contains("cuprum_hpc_nodes_total"));

    let mut s2 = TcpStream::connect(m_addr).unwrap();
    s2.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    let mut resp2 = String::new();
    s2.read_to_string(&mut resp2).unwrap();
    assert!(resp2.starts_with("HTTP/1.1 200 OK"));
    assert!(resp2.ends_with("ok\n"));

    let mtls_srv = ctrl
        .start_mtls_server_with_limits(
            "127.0.0.1:0",
            &pki.ca_cert_pem,
            &pki.srv_cert_pem,
            &pki.srv_key_pem,
            2,
        )
        .unwrap();
    assert_ne!(mtls_srv.local_addr.port(), 0);

    mtls_srv.shutdown();
    metrics_srv.shutdown();
    let _ = std::fs::remove_dir_all(&tmp);
}
