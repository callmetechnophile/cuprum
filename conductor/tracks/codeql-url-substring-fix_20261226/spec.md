# Spec: Fix CodeQL Alert #1 (`py/incomplete-url-substring-sanitization`)

## Context
GitHub Code Scanning (CodeQL, rule `py/incomplete-url-substring-sanitization`, severity **High**, CWE-20) flagged [test_tool_library.py](file:///d:/cuprum/tests/integration/test_tool_library.py#L313):

```python
ovito = by_id["ovito"]
assert ovito["container"]["installation_method"] == "conda"
assert "conda.ovito.org" in ovito["sources"]["package_source"]
```

CodeQL flags domain substring membership tests (`in`) because a hostname could appear at an arbitrary position (e.g., as a subdomain or path of an untrusted host).

In [electronics-tools.json](file:///d:/cuprum/registry/data/electronics-tools.json), `ovito["sources"]["package_source"]` is:

```json
"conda:conda.ovito.org (ovito-basic | ovito-pro)"
```

## Requirements
1. Eliminate the `py/incomplete-url-substring-sanitization` alert at `tests/integration/test_tool_library.py:313` without suppressing or disabling the CodeQL rule.
2. Preserve or strengthen the contract test for the `ovito` entry in `test_special_entries_ovito_and_saleae_contract`.
3. Match the exact-equality assertion convention used immediately below for `saleae_logic` (`assert saleae["sources"]["package_source"] == "https://www.saleae.com/downloads"`).
4. Keep changes strictly scoped to Alert #1.

## Acceptance Criteria
- `tests/integration/test_tool_library.py:313` asserts exact equality:
  ```python
  assert ovito["sources"]["package_source"] == "conda:conda.ovito.org (ovito-basic | ovito-pro)"
  ```
- Python syntax check passes (`py_compile`).
- `test_special_entries_ovito_and_saleae_contract()` executes and passes.
- No unrelated files are modified.
