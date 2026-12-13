#!/usr/bin/env bash
set -euo pipefail

# Verifies cryptographic signature on release manifest.json using a pinned trusted certificate/key,
# then verifies SHA-256 digest of the downloaded release archive against the authenticated manifest.

MANIFEST_FILE=""
SIGNATURE_FILE=""
ARTIFACT_FILE=""
TARGET_ARCH=""
CERT_FILE="${CUPRUM_RELEASE_CERT:-}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --manifest) MANIFEST_FILE="${2:?}"; shift 2 ;;
    --signature) SIGNATURE_FILE="${2:?}"; shift 2 ;;
    --artifact) ARTIFACT_FILE="${2:?}"; shift 2 ;;
    --arch) TARGET_ARCH="${2:?}"; shift 2 ;;
    --cert) CERT_FILE="${2:?}"; shift 2 ;;
    *)
      echo "ERROR: Unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

if [[ -z "${MANIFEST_FILE}" || -z "${SIGNATURE_FILE}" || -z "${ARTIFACT_FILE}" || -z "${TARGET_ARCH}" ]]; then
  echo "Usage: checksum-verify.sh --manifest <manifest.json> --signature <manifest.json.sig> --artifact <file> --arch <amd64|arm64> --cert <trusted-cert.pem>" >&2
  exit 2
fi

if [[ -z "${CERT_FILE}" ]] || [[ ! -f "${CERT_FILE}" ]]; then
  echo "SECURITY ERROR: Trusted release verification certificate not provided or missing ('${CERT_FILE}'). Refusing unauthenticated manifest." >&2
  exit 3
fi

if [[ ! -f "${MANIFEST_FILE}" ]] || [[ ! -f "${SIGNATURE_FILE}" ]] || [[ ! -f "${ARTIFACT_FILE}" ]]; then
  echo "ERROR: Required file missing among manifest, signature, or artifact." >&2
  exit 4
fi

if ! command -v openssl >/dev/null 2>&1; then
  echo "ERROR: openssl is required for cryptographic signature verification." >&2
  exit 5
fi

if ! command -v sha256sum >/dev/null 2>&1; then
  echo "ERROR: sha256sum is required for integrity verification." >&2
  exit 5
fi

PUBKEY_TMP="$(mktemp)"
trap 'rm -f "${PUBKEY_TMP}"' EXIT

if ! openssl x509 -in "${CERT_FILE}" -pubkey -noout > "${PUBKEY_TMP}" 2>/dev/null; then
  # Support raw PEM public key directly if provided cleanly
  cp "${CERT_FILE}" "${PUBKEY_TMP}"
fi

# Step 1 (Fail-Closed): Verify detached RSA-SHA256 signature on manifest.json BEFORE trusting any hash.
if ! openssl dgst -sha256 -verify "${PUBKEY_TMP}" -signature "${SIGNATURE_FILE}" "${MANIFEST_FILE}" >/dev/null 2>&1; then
  echo "SECURITY ERROR: Cryptographic signature verification FAILED for '${MANIFEST_FILE}'. Aborting installation." >&2
  exit 10
fi

# Step 2: Parse expected filename and sha256 ONLY from the authenticated manifest.
expected_sha=""
expected_filename=""
if command -v python3 >/dev/null 2>&1; then
  parsed="$(python3 -c '
import json, sys
doc = json.load(open(sys.argv[1], "r", encoding="utf-8"))
art = (doc.get("artifacts") or {}).get(sys.argv[2])
if not art:
    sys.exit(1)
print(art.get("filename", ""))
print(art.get("sha256", ""))
' "${MANIFEST_FILE}" "${TARGET_ARCH}" 2>/dev/null || true)"
  expected_filename="$(printf '%s\n' "${parsed}" | sed -n '1p')"
  expected_sha="$(printf '%s\n' "${parsed}" | sed -n '2p')"
else
  # Strict block-scoped awk fallback for bare Debian minimal without python3
  block="$(awk -v arch="\"${TARGET_ARCH}\"" '
    $0 ~ arch "[[:space:]]*:[[:space:]]*\\{" { in_block=1; next }
    in_block && /\}/ { in_block=0 }
    in_block { print }
  ' "${MANIFEST_FILE}")"
  expected_filename="$(printf '%s\n' "${block}" | sed -n 's/.*"filename"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  expected_sha="$(printf '%s\n' "${block}" | sed -n 's/.*"sha256"[[:space:]]*:[[:space:]]*"\([a-f0-9]\{64\}\)".*/\1/p' | head -n 1)"
fi

if [[ -z "${expected_sha}" || -z "${expected_filename}" ]]; then
  echo "ERROR: Authenticated manifest does not define artifact metadata for architecture '${TARGET_ARCH}'." >&2
  exit 11
fi

actual_base="$(basename "${ARTIFACT_FILE}")"
if [[ "${actual_base}" != "${expected_filename}" ]]; then
  echo "ERROR: Artifact filename '${actual_base}' does not match manifest filename '${expected_filename}'." >&2
  exit 12
fi

actual_sha="$(sha256sum "${ARTIFACT_FILE}" | awk '{print $1}')"
if [[ "${actual_sha}" != "${expected_sha}" ]]; then
  echo "SECURITY ERROR: SHA-256 checksum mismatch for '${actual_base}': expected '${expected_sha}', got '${actual_sha}'." >&2
  exit 13
fi

echo "VERIFIED: ${actual_base} (arch=${TARGET_ARCH}, sha256=${actual_sha})"
