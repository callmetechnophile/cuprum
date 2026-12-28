import json
from pathlib import Path

import yaml

REPO_ROOT = Path(__file__).resolve().parents[1]
MON = REPO_ROOT / "deployment" / "monitoring"
ANS = REPO_ROOT / "deployment" / "ansible"


def test_prometheus_and_alerts_yaml_valid() -> None:
    prom = yaml.safe_load((MON / "prometheus.yml").read_text(encoding="utf-8"))
    jobs = {c["job_name"] for c in prom["scrape_configs"]}
    assert {"cuprum_controller", "node_exporter", "podman_exporter"}.issubset(jobs)

    alerts = yaml.safe_load((MON / "alerts.yml").read_text(encoding="utf-8"))
    rules = alerts["groups"][0]["rules"]
    names = {r["alert"] for r in rules}
    assert {"CuprumControllerDown", "CuprumStaleNodesDetected", "CuprumNoAllocatableNodes"}.issubset(names)


def test_grafana_dashboard_json_valid() -> None:
    dash = json.loads((MON / "grafana-dashboard.json").read_text(encoding="utf-8"))
    assert dash["title"] == "Cuprum HPC & Container Monitoring"
    assert len(dash["panels"]) >= 4


def test_ansible_bootstrap_playbook_valid() -> None:
    pb = yaml.safe_load((ANS / "bootstrap.yml").read_text(encoding="utf-8"))
    assert isinstance(pb, list) and len(pb) == 1
    task_names = [t["name"] for t in pb[0]["tasks"]]
    assert any("Podman" in n for n in task_names)
    assert any("systemd unit" in n for n in task_names)
    assert (ANS / "inventory.example.ini").is_file()
