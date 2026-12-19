#!/usr/bin/env bash
set -euo pipefail

# Packages COMPLY // VR into a self-contained Linux distributable .tar.gz archive.
# Usage:
#   ./scripts/package-linux.sh [--variant audio-only|full] [--profile release|debug] [--openxr] [--ffmpeg-lib-dir PATH] [--skip-build] [--offline]

VARIANT="audio-only"
PROFILE="release"
ENABLE_OPENXR="0"
FFMPEG_LIB_DIR="${FFMPEG_LIB_DIR:-}"
OUT_DIR="dist"
SKIP_BUILD="0"
OFFLINE="0"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --variant) VARIANT="$2"; shift 2 ;;
    --profile) PROFILE="$2"; shift 2 ;;
    --openxr) ENABLE_OPENXR="1"; shift ;;
    --ffmpeg-lib-dir) FFMPEG_LIB_DIR="$2"; shift 2 ;;
    --out-dir) OUT_DIR="$2"; shift 2 ;;
    --skip-build) SKIP_BUILD="1"; shift ;;
    --offline) OFFLINE="1"; shift ;;
    *) echo "Unknown argument: $1" >&2; exit 1 ;;
  esac
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

FEATURES="desktop,audio-symphonia"
if [[ "$ENABLE_OPENXR" == "1" ]]; then
  FEATURES="${FEATURES},openxr"
fi
if [[ "$VARIANT" == "full" ]]; then
  FEATURES="${FEATURES},video-ffmpeg"
fi

if [[ "$SKIP_BUILD" != "1" ]]; then
  CARGO_ARGS=(build -p comply_app --no-default-features --features "$FEATURES")
  if [[ "$PROFILE" == "release" ]]; then
    CARGO_ARGS+=(--release)
  fi
  if [[ "$OFFLINE" == "1" ]]; then
    CARGO_ARGS+=(--offline)
  fi
  echo "[COMPLY // VR] Building Linux package ($VARIANT / $PROFILE, features: $FEATURES)..."
  cargo "${CARGO_ARGS[@]}"
fi

BIN_PATH="${REPO_ROOT}/target/${PROFILE}/comply-vr"
if [[ ! -f "$BIN_PATH" ]]; then
  echo "Compiled binary not found at $BIN_PATH" >&2
  exit 1
fi

XR_TAG="desktop"
[[ "$ENABLE_OPENXR" == "1" ]] && XR_TAG="pcvr"
STAGE_NAME="comply-vr-linux-x64-${VARIANT}-${XR_TAG}"
DIST_ROOT="${REPO_ROOT}/${OUT_DIR}"
STAGE_DIR="${DIST_ROOT}/${STAGE_NAME}"
TAR_PATH="${DIST_ROOT}/${STAGE_NAME}.tar.gz"

rm -rf "$STAGE_DIR" "$TAR_PATH"
mkdir -p "$STAGE_DIR/lib"

cp "$BIN_PATH" "$STAGE_DIR/comply-vr"
chmod +x "$STAGE_DIR/comply-vr"
cp -R "${REPO_ROOT}/assets" "$STAGE_DIR/assets"

for doc in README.md THIRD_PARTY_NOTICES.md LICENSE LICENSE-MIT LICENSE-APACHE; do
  if [[ -f "${REPO_ROOT}/${doc}" ]]; then
    cp "${REPO_ROOT}/${doc}" "$STAGE_DIR/${doc}"
  fi
done

if [[ "$VARIANT" == "full" ]]; then
  SEARCH_DIRS=()
  [[ -n "$FFMPEG_LIB_DIR" ]] && SEARCH_DIRS+=("$FFMPEG_LIB_DIR")
  SEARCH_DIRS+=(/usr/lib /usr/lib/x86_64-linux-gnu /usr/local/lib)

  for lib_prefix in libavcodec libavformat libavutil libswscale libswresample; do
    FOUND=""
    for dir in "${SEARCH_DIRS[@]}"; do
      [[ -d "$dir" ]] || continue
      MATCH="$(find "$dir" -maxdepth 1 -name "${lib_prefix}.so.*" -print -quit 2>/dev/null || true)"
      if [[ -n "$MATCH" ]]; then
        FOUND="$MATCH"
        break
      fi
    done
    if [[ -z "$FOUND" ]]; then
      echo "Required FFmpeg LGPL shared library '${lib_prefix}.so.*' not found. Pass --ffmpeg-lib-dir." >&2
      exit 1
    fi
    cp -L "$FOUND" "$STAGE_DIR/lib/"
  done
fi

cat > "$STAGE_DIR/run.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export LD_LIBRARY_PATH="${SCRIPT_DIR}/lib:${LD_LIBRARY_PATH:-}"
exec "${SCRIPT_DIR}/comply-vr" "$@"
EOF
chmod +x "$STAGE_DIR/run.sh"

mkdir -p "$DIST_ROOT"
tar -C "$DIST_ROOT" -czf "$TAR_PATH" "$STAGE_NAME"
echo "[COMPLY // VR] Created Linux release archive: $TAR_PATH"
