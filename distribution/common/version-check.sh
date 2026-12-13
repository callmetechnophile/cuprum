#!/usr/bin/env bash
set -euo pipefail

# Checks the latest published Cuprum application release from GitHub Releases over HTTPS.
# Strictly independent from engineering tool 14-day version discovery.

REPO="${CUPRUM_RELEASE_REPO:-callmetechnophile/cuprum}"
INSTALLED_VERSION="${1:-0.1.0}"
API_URL="https://api.github.com/repos/${REPO}/releases/latest"

usage() {
  echo "Usage: version-check.sh [installed_version]"
  exit 1
}

if [[ "${INSTALLED_VERSION}" == "-h" ]] || [[ "${INSTALLED_VERSION}" == "--help" ]]; then
  usage
fi

if ! command -v curl >/dev/null 2>&1; then
  echo "ERROR: curl is required to query Cuprum application releases." >&2
  exit 2
fi

json_escape() {
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g; s/\t/\\t/g'
}
SAFE_VER="$(json_escape "${INSTALLED_VERSION}")"
json="$(curl -fsSL --proto '=https' --tlsv1.2 -H 'Accept: application/vnd.github+json' "${API_URL}" 2>/dev/null || true)"
if [[ -z "${json}" ]]; then
  echo '{"status":"unavailable","installed_version":"'"${SAFE_VER}"'","latest_version":null,"update_available":false,"note":"No published GitHub release or network unavailable."}'
  exit 0
fi

latest_tag=""
if command -v python3 >/dev/null 2>&1; then
  latest_tag="$(printf '%s' "${json}" | python3 -c "import json,sys; d=json.load(sys.stdin); print((d.get('tag_name') or '').lstrip('v'))")"
else
  latest_tag="$(printf '%s' "${json}" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"v\{0,1\}\([^"]*\)".*/\1/p' | head -n 1)"
fi

if [[ -z "${latest_tag}" ]]; then
  echo '{"status":"unavailable","installed_version":"'"${SAFE_VER}"'","latest_version":null,"update_available":false}'
  exit 0
fi

norm_installed="$(json_escape "${INSTALLED_VERSION#v}")"
latest_tag_esc="$(json_escape "${latest_tag}")"
update_available=false
if [[ "${norm_installed}" != "${latest_tag}" ]]; then
  newest="$(printf '%s\n%s\n' "${INSTALLED_VERSION#v}" "${latest_tag}" | sort -V | tail -n 1)"
  if [[ "${newest}" == "${latest_tag}" ]]; then
    update_available=true
  fi
fi

cat <<EOF
{"status":"ok","repository":"https://github.com/${REPO}","installed_version":"${norm_installed}","latest_version":"${latest_tag_esc}","update_available":${update_available},"policy":"notify_only"}
EOF
