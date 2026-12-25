# Plan: Fix CodeQL Alert #1 (`py/incomplete-url-substring-sanitization`)

## Steps
1. **[Done]** Update `tests/integration/test_tool_library.py:313` in `test_special_entries_ovito_and_saleae_contract`:
   - Replace:
     ```python
     assert "conda.ovito.org" in ovito["sources"]["package_source"]
     ```
   - With:
     ```python
     assert ovito["sources"]["package_source"] == "conda:conda.ovito.org (ovito-basic | ovito-pro)"
     ```
2. **[Done]** Verify syntax and contract behavior:
   - `python -m py_compile tests/integration/test_tool_library.py` -> `py_compile: OK` (exit code 0).
   - Ran full suite in WSL: `/mnt/d/Packages/venv-cuprum-qual/bin/pytest -v tests/integration/test_tool_library.py` -> `7 passed in 134.91s (0:02:14)` (exit code 0).
   - Confirmed via `git diff` that only line 313 of `tests/integration/test_tool_library.py` changed.

## Notes
- `interfaces/python/tests/test_drive_bidirectional_and_oauth.py:380` contains `if "oauth2.googleapis.com/tokeninfo" in url:` inside a mock `fake_urlopen`, and `tests/integration/test_tool_library.py:273-274` checks full URLs in CLI error text. These are out of scope since they are not Alert #1; they are untouched.
- Once pushed to `main` (or a PR targeting `main`), `.github/workflows/codeql.yml` will re-run CodeQL analysis and close Alert #1 automatically.

## Handoff Summary
Single-line test assertion replacement in `tests/integration/test_tool_library.py:313`; no third-party dependencies, Rust rebuilds, or registry data changes required.
