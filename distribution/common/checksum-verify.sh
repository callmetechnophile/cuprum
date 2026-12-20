#!/usr/bin/env bash
set -euo pipefail

# Verifies cryptographic signature on release manifest.json using a pinned trusted certificate/key
# (and optional Cosign OIDC bundle), checks signing identity & version/arch metadata, then verifies
# SHA-256 digest and byte size of the release archive against the authenticated manifest.

MANIFEST_FILE=""
SIGNATURE_FILE=""
ARTIFACT_FILE=""
TARGET_ARCH=""
EXPECTED_VERSION=""
COSIGN_BUNDLE=""
EXPECTED_IDENTITY='^https://github\.com/callmetechnophile/cuprum/\.github/workflows/release\.yml@refs/tags/v.*$'
EXPECTED_ISSUER="https://token.actions.githubusercontent.com"
ALLOW_UNSIGNED_DEV=0
CERT_FILE="${CUPRUM_RELEASE_CERT:-}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --manifest) MANIFEST_FILE="${2:?}"; shift 2 ;;
    --signature) SIGNATURE_FILE="${2:?}"; shift 2 ;;
    --artifact) ARTIFACT_FILE="${2:?}"; shift 2 ;;
    --arch) TARGET_ARCH="${2:?}"; shift 2 ;;
    --cert) CERT_FILE="${2:?}"; shift 2 ;;
    --version) EXPECTED_VERSION="${2:?}"; shift 2 ;;
    --cosign-bundle) COSIGN_BUNDLE="${2:?}"; shift 2 ;;
    --expected-identity) EXPECTED_IDENTITY="${2:?}"; shift 2 ;;
    --expected-oidc-issuer) EXPECTED_ISSUER="${2:?}"; shift 2 ;;
    --allow-unsigned-dev) ALLOW_UNSIGNED_DEV=1; shift ;;
    *)
      echo "ERROR: Unknown argument '$1'" >&2
      exit 2
      ;;
  esac
done

if [[ -z "${MANIFEST_FILE}" || -z "${ARTIFACT_FILE}" || -z "${TARGET_ARCH}" ]]; then
  echo "Usage: checksum-verify.sh --manifest <manifest.json> --signature <manifest.json.sig> --artifact <file> --arch <amd64|arm64> --cert <trusted-cert.pem> [--version <ver>] [--cosign-bundle <bundle>] [--allow-unsigned-dev]" >&2
  exit 2
fi

if [[ ! -f "${MANIFEST_FILE}" || ! -f "${ARTIFACT_FILE}" ]]; then
  echo "ERROR: Required file missing among manifest or artifact." >&2
  exit 4
fi

if ! command -v sha256sum >/dev/null 2>&1; then
  echo "ERROR: sha256sum is required for integrity verification." >&2
  exit 5
fi

if [[ "${ALLOW_UNSIGNED_DEV}" -eq 0 ]]; then
  if [[ -z "${CERT_FILE}" ]] || [[ ! -f "${CERT_FILE}" ]]; then
    echo "SECURITY ERROR: Trusted release verification certificate not provided or missing ('${CERT_FILE}'). Refusing unauthenticated manifest." >&2
    exit 3
  fi
  if [[ -z "${SIGNATURE_FILE}" ]] || [[ ! -f "${SIGNATURE_FILE}" ]]; then
    echo "SECURITY ERROR: Detached signature file missing ('${SIGNATURE_FILE}')." >&2
    exit 4
  fi
  if ! command -v openssl >/dev/null 2>&1; then
    echo "ERROR: openssl is required for cryptographic signature verification." >&2
    exit 5
  fi

  PUBKEY_TMP="$(mktemp)"
  trap 'rm -f "${PUBKEY_TMP}"' EXIT

  if ! openssl x509 -in "${CERT_FILE}" -pubkey -noout > "${PUBKEY_TMP}" 2>/dev/null; then
    cp "${CERT_FILE}" "${PUBKEY_TMP}"
  fi

  # Step 1 (Fail-Closed): Verify detached RSA-SHA256 signature on manifest.json BEFORE trusting any hash.
  if ! openssl dgst -sha256 -verify "${PUBKEY_TMP}" -signature "${SIGNATURE_FILE}" "${MANIFEST_FILE}" >/dev/null 2>&1; then
    echo "SECURITY ERROR: Cryptographic signature verification FAILED for '${MANIFEST_FILE}'. Aborting installation." >&2
    exit 10
  fi

  if [[ -n "${COSIGN_BUNDLE}" ]]; then
    if ! command -v cosign >/dev/null 2>&1; then
      echo "SECURITY ERROR: --cosign-bundle provided but cosign CLI is unavailable." >&2
      exit 10
    fi
    if [[ ! -f "${COSIGN_BUNDLE}" ]]; then
      echo "SECURITY ERROR: Cosign bundle '${COSIGN_BUNDLE}' not found." >&2
      exit 10
    fi
    cosign verify-blob \
      --bundle "${COSIGN_BUNDLE}" \
      --certificate-identity-regexp "${EXPECTED_IDENTITY}" \
      --certificate-oidc-issuer "${EXPECTED_ISSUER}" \
      "${ARTIFACT_FILE}" >/dev/null
  fi
else
  echo "WARNING: DEVELOPMENT-ONLY UNSIGNED MODE ENABLED (--allow-unsigned-dev). Signature verification skipped." >&2
fi

# Step 2: Parse expected filename, sha256, version, arch, size, and signing identity ONLY from authenticated manifest.
expected_filename=""
expected_sha=""
expected_size=""
manifest_ver=""
manifest_arch=""
manifest_issuer=""
manifest_identity=""
if command -v python3 >/dev/null 2>&1; then
  parsed="$(python3 -c '
import json, sys
doc = json.load(open(sys.argv[1], "r", encoding="utf-8"))
art = (doc.get("artifacts") or {}).get(sys.argv[2])
if not art:
    sys.exit(1)
signing = doc.get("signing") or {}
print(art.get("filename", ""))
print(art.get("sha256", ""))
print(art.get("size_bytes", ""))
print(doc.get("version", ""))
print(art.get("architecture", ""))
print(signing.get("oidc_issuer", ""))
print(signing.get("certificate_identity_pattern", ""))
' "${MANIFEST_FILE}" "${TARGET_ARCH}" 2>/dev/null || true)"
  expected_filename="$(printf '%s\n' "${parsed}" | sed -n '1p')"
  expected_sha="$(printf '%s\n' "${parsed}" | sed -n '2p')"
  expected_size="$(printf '%s\n' "${parsed}" | sed -n '3p')"
  manifest_ver="$(printf '%s\n' "${parsed}" | sed -n '4p')"
  manifest_arch="$(printf '%s\n' "${parsed}" | sed -n '5p')"
  manifest_issuer="$(printf '%s\n' "${parsed}" | sed -n '6p')"
  manifest_identity="$(printf '%s\n' "${parsed}" | sed -n '7p')"
else
  block="$(awk -v arch="\"${TARGET_ARCH}\"" '
    $0 ~ arch "[[:space:]]*:[[:space:]]*\\{" { in_block=1; next }
    in_block && /\}/ { in_block=0 }
    in_block { print }
  ' "${MANIFEST_FILE}")"
  expected_filename="$(printf '%s\n' "${block}" | sed -n 's/.*"filename"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
  expected_sha="$(printf '%s\n' "${block}" | sed -n 's/.*"sha256"[[:space:]]*:[[:space:]]*"\([a-f0-9]\{64\}\)".*/\1/p' | head -n 1)"
  expected_size="$(printf '%s\n' "${block}" | sed -n 's/.*"size_bytes"[[:space:]]*:[[:space:]]*\([0-9]*\).*/\1/p' | head -n 1)"
  manifest_ver="$(sed -n 's/.*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "${MANIFEST_FILE}" | head -n 1)"
  manifest_arch="$(printf '%s\n' "${block}" | sed -n 's/.*"architecture"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
fi

if [[ -z "${expected_sha}" || -z "${expected_filename}" ]]; then
  echo "ERROR: Authenticated manifest does not define artifact metadata for architecture '${TARGET_ARCH}'." >&2
  exit 11
fi

if [[ -n "${manifest_arch}" && "${manifest_arch}" != "${TARGET_ARCH}" ]]; then
  echo "SECURITY ERROR: Manifest artifact architecture '${manifest_arch}' != requested '${TARGET_ARCH}'." >&2
  exit 11
fi

if [[ -n "${EXPECTED_VERSION}" && "${manifest_ver#v}" != "${EXPECTED_VERSION#v}" ]]; then
  echo "SECURITY ERROR: Release version mismatch (expected '${EXPECTED_VERSION#v}', got '${manifest_ver#v}')." >&2
  exit 11
fi

if [[ "${ALLOW_UNSIGNED_DEV}" -eq 0 && -n "${manifest_issuer}" ]]; then
  if [[ "${manifest_issuer}" != "${EXPECTED_ISSUER}" ]]; then
    echo "SECURITY ERROR: Unexpected OIDC issuer '${manifest_issuer}' (expected '${EXPECTED_ISSUER}')." >&2
    exit 10
  fi
  if [[ -n "${manifest_identity}" && "${manifest_identity}" != *"callmetechnophile/cuprum"* ]]; then
    echo "SECURITY ERROR: Unexpected certificate identity pattern '${manifest_identity}'." >&2
    exit 10
  fi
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

if [[ -n "${expected_size}" ]]; then
  actual_size="$(wc -c < "${ARTIFACT_FILE}" | tr -d '[:space:]')"
  if [[ "${actual_size}" != "${expected_size}" ]]; then
    echo "SECURITY ERROR: Checksum / size mismatch for '${actual_base}': expected ${expected_size} bytes, got ${actual_size}." >&2
    exit 13
  fi
fi

if [[ "${ALLOW_UNSIGNED_DEV}" -eq 1 ]]; then
  echo "VERIFIED (DEVELOPMENT-ONLY UNSIGNED): ${actual_base} (arch=${TARGET_ARCH}, sha256=${actual_sha})"
else
  echo "VERIFIED: ${actual_base} (version=${manifest_ver}, arch=${TARGET_ARCH}, sha256=${actual_sha})"
fi
