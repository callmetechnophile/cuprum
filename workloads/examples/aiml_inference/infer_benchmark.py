#!/usr/bin/env python3
from __future__ import annotations

import hashlib
import json
import os
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
import torch


def main() -> int:
    if len(sys.argv) >= 2 and sys.argv[1] == "--bad-input":
        a = torch.zeros((2, 3), dtype=torch.float32)
        b = torch.zeros((5, 4), dtype=torch.float32)
        _ = a @ b  # Expected shape mismatch failure
        return 0

    results_dir = Path(sys.argv[1] if len(sys.argv) > 1 else "/workspace/results")
    results_dir.mkdir(parents=True, exist_ok=True)

    torch.manual_seed(42)
    rng = np.random.default_rng(42)

    # Deterministic 2-layer MLP smoke training + CPU inference
    X = torch.tensor(rng.normal(size=(128, 8)).astype(np.float32))
    true_w = torch.tensor([[0.5], [-0.3], [0.2], [0.1], [-0.4], [0.6], [-0.2], [0.3]], dtype=torch.float32)
    Y = X @ true_w + 0.25

    model = torch.nn.Sequential(
        torch.nn.Linear(8, 16),
        torch.nn.ReLU(),
        torch.nn.Linear(16, 1),
    )
    opt = torch.optim.SGD(model.parameters(), lr=0.05)
    loss_fn = torch.nn.MSELoss()

    t0 = time.perf_counter()
    for _ in range(40):
        opt.zero_grad()
        loss = loss_fn(model(X), Y)
        loss.backward()
        opt.step()
    train_s = time.perf_counter() - t0

    model.eval()
    with torch.no_grad():
        pred = model(X[:16]).numpy().astype(np.float64)
    digest = hashlib.sha256(pred.tobytes()).hexdigest()
    final_loss = float(loss_fn(model(X), Y).item())
    if not np.isfinite(final_loss) or final_loss > 0.5:
        raise SystemExit(f"Training failed to converge cleanly: loss={final_loss}")

    gpu_probe = None
    smi = Path("/usr/lib/wsl/lib/nvidia-smi")
    if smi.exists() or os.environ.get("NVIDIA_VISIBLE_DEVICES"):
        p = subprocess.run([str(smi) if smi.exists() else "nvidia-smi", "--query-gpu=name,memory.total", "--format=csv,noheader"], capture_output=True, text=True, check=False)
        if p.returncode == 0:
            gpu_probe = p.stdout.strip()

    summary = {
        "domain": "ai_ml",
        "tool": "pytorch",
        "torch_version": torch.__version__,
        "cuda_available_in_torch": bool(torch.cuda.is_available()),
        "wsl_nvidia_smi": gpu_probe,
        "train_seconds": round(train_s, 6),
        "final_mse_loss": round(final_loss, 6),
        "inference_sha256": digest,
    }
    (results_dir / "aiml_metrics.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(summary))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
