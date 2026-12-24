#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

SOURCE_ROOT="${SOURCE_ROOT:-${HOME}/Developer/FIR/src/2026Rebuilt/src/main/deploy/pathplanner}"
DEST_ROOT="${DEST_ROOT:-${REPO_ROOT}/apps/comp/public/pathplanner}"
GPUI_ROOT="${GPUI_ROOT:-${REPO_ROOT}/apps/comp-gpui}"
GPUI_DEST="${GPUI_ROOT}/data/pathplanner"

APPLY_CHANGES=false
AUTOS_ONLY=false
SYNC_COMP=true
SYNC_GPUI=true

print_help() {
  cat <<'EOF'
Sync PathPlanner files from FIR into this dashboard repo.

Usage:
  ./scripts/sync-pathplanner-from-fir.sh [--apply] [--autos-only] [--gpui-only | --no-gpui]

Flags:
  --apply       Perform the copy (default is dry-run, which writes nothing).
  --autos-only  Sync only autos (skip paths).
  --gpui-only   Skip apps/comp; only refresh the GPUI dashboard copy and export.
  --no-gpui     Skip the GPUI dashboard step (apps/comp only).
  --help        Show this help.

The GPUI step copies autos/, paths/ and settings.json to
apps/comp-gpui/data/pathplanner, then precomputes every auto with the official
PathPlannerLib (tools/pathplanner/export_autos.py, run with uv) into
apps/comp-gpui/data/autos.

Env overrides:
  SOURCE_ROOT   Defaults to ~/Developer/FIR/src/2026Rebuilt/src/main/deploy/pathplanner
  DEST_ROOT     Defaults to apps/comp/public/pathplanner in this repo
  GPUI_ROOT     Defaults to apps/comp-gpui in this repo
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --apply)
      APPLY_CHANGES=true
      shift
      ;;
    --autos-only)
      AUTOS_ONLY=true
      shift
      ;;
    --gpui-only)
      SYNC_COMP=false
      shift
      ;;
    --no-gpui)
      SYNC_GPUI=false
      shift
      ;;
    --help|-h)
      print_help
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      print_help >&2
      exit 1
      ;;
  esac
done

if [[ "${SYNC_COMP}" == false && "${SYNC_GPUI}" == false ]]; then
  echo "--gpui-only and --no-gpui together leave nothing to sync" >&2
  exit 1
fi

if ! command -v rsync >/dev/null 2>&1; then
  echo "rsync is required. On Windows, Git Bash lacks it: copy rsync.exe and its DLLs from MSYS2 into Git's usr/bin (see apps/comp-gpui/README.md)." >&2
  exit 1
fi

if [[ ! -d "${SOURCE_ROOT}" ]]; then
  echo "Source root not found: ${SOURCE_ROOT}" >&2
  exit 1
fi

if [[ "${SYNC_COMP}" == true && "${APPLY_CHANGES}" == true ]]; then
  mkdir -p "${DEST_ROOT}/autos"
  mkdir -p "${DEST_ROOT}/paths"
fi

rsync_flags=(-avh --delete)
if [[ "${APPLY_CHANGES}" == false ]]; then
  rsync_flags+=(-n -c)
fi

sync_dir() {
  local name="$1"
  local dest_root="${2:-${DEST_ROOT}}"
  local src="${SOURCE_ROOT}/${name}/"
  local dest="${dest_root}/${name}/"

  if [[ ! -d "${src}" ]]; then
    echo "Missing source directory: ${src}" >&2
    exit 1
  fi

  echo "Syncing ${name}: ${src} -> ${dest}"
  rsync "${rsync_flags[@]}" "${src}" "${dest}"
}

if [[ "${APPLY_CHANGES}" == false ]]; then
  echo "Running in dry-run mode. Use --apply to copy files."
fi

if [[ "${SYNC_COMP}" == true ]]; then
  sync_dir "autos"
  if [[ "${AUTOS_ONLY}" == false ]]; then
    sync_dir "paths"
  fi
fi

if [[ "${SYNC_GPUI}" == true ]]; then
  if [[ ! -d "${GPUI_DEST}" ]]; then
    echo "GPUI PathPlanner directory not found: ${GPUI_DEST}" >&2
    exit 1
  fi
  sync_dir "autos" "${GPUI_DEST}"
  if [[ "${AUTOS_ONLY}" == false ]]; then
    sync_dir "paths" "${GPUI_DEST}"
  fi
  echo "Syncing settings.json: ${SOURCE_ROOT}/settings.json -> ${GPUI_DEST}/settings.json"
  rsync "${rsync_flags[@]}" "${SOURCE_ROOT}/settings.json" "${GPUI_DEST}/settings.json"

  robot_src="$(cd "${SOURCE_ROOT}/../../../.." 2>/dev/null && pwd || true)"
  export_cmd=(uv run --quiet --script tools/pathplanner/export_autos.py)
  if [[ -n "${robot_src}" && -f "${robot_src}/src/main/java/frc/robot/RobotContainer.java" ]]; then
    export_cmd+=(--robot-src "${robot_src}")
  fi
  java_dump=("${GPUI_ROOT}/tools/pathplanner/run_java_dump.sh")
  if [[ "${APPLY_CHANGES}" == false ]]; then
    echo "Would dump the robot's Java trajectories: ${java_dump[*]}"
    echo "Would export autos: (cd ${GPUI_ROOT} && ${export_cmd[*]})"
  else
    if ! command -v uv >/dev/null 2>&1; then
      echo "uv is required for the GPUI export step (https://docs.astral.sh/uv/)" >&2
      exit 1
    fi
    echo "Dumping the robot's Java trajectories"
    if [[ -n "${robot_src}" ]]; then
      FIR_SRC="${robot_src}" "${java_dump[@]}" 2> >(grep -v '^WARNING' >&2) \
        || echo "Java trajectory dump failed; the export only succeeds if the paths are unchanged" >&2
    else
      echo "No robot project next to ${SOURCE_ROOT}; keeping the existing Java trajectory dump" >&2
    fi
    echo "Exporting autos for the GPUI dashboard"
    (cd "${GPUI_ROOT}" && "${export_cmd[@]}")
  fi
fi

if [[ "${APPLY_CHANGES}" == false ]]; then
  echo "Dry-run complete."
else
  echo "Sync complete."
fi
