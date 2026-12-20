#!/usr/bin/env python3
from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

import cv2
import numpy as np


def make_checkerboard(squares_x: int = 8, squares_y: int = 6, cell_px: int = 40) -> np.ndarray:
    margin = 40
    h = squares_y * cell_px + 2 * margin
    w = squares_x * cell_px + 2 * margin
    img = np.full((h, w), 255, dtype=np.uint8)
    for r in range(squares_y):
        for c in range(squares_x):
            if (r + c) % 2 == 0:
                y0 = margin + r * cell_px
                x0 = margin + c * cell_px
                img[y0 : y0 + cell_px, x0 : x0 + cell_px] = 0
    return img


def main() -> int:
    if len(sys.argv) >= 2 and sys.argv[1] == "--negative-control":
        blank = np.full((240, 320), 128, dtype=np.uint8)
        found, _ = cv2.findChessboardCorners(blank, (7, 5), None)
        if found:
            return 0
        raise SystemExit("Correctly rejected blank frame without chessboard corners")

    results_dir = Path(sys.argv[1] if len(sys.argv) > 1 else "/workspace/results")
    results_dir.mkdir(parents=True, exist_ok=True)

    board = make_checkerboard()
    found, corners = cv2.findChessboardCorners(board, (7, 5), None)
    if not found or corners is None or len(corners) != 35:
        raise SystemExit(f"Expected 35 checkerboard corners, got found={found} count={0 if corners is None else len(corners)}")

    edges = cv2.Canny(board, 50, 150)
    edge_pixels = int(np.count_nonzero(edges))
    if edge_pixels < 1000:
        raise SystemExit(f"Unexpectedly low Canny edge pixel count: {edge_pixels}")

    out_png = results_dir / "edges.png"
    cv2.imwrite(str(out_png), edges)
    digest = hashlib.sha256(edges.tobytes()).hexdigest()

    summary = {
        "domain": "robotics_cv",
        "tool": "opencv",
        "opencv_version": cv2.__version__,
        "corners_detected": int(len(corners)),
        "edge_pixels": edge_pixels,
        "edges_raw_sha256": digest,
    }
    (results_dir / "vision_summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(summary))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
