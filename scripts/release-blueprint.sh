#!/usr/bin/env bash
# Release catalog blueprints to the hosted catalog in Google Artifact Registry (GAR).
# mn-deploy owns packaging, upload and activation. This script checks the source here,
# then adds the blueprint to the live release through that tool.
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/release-blueprint.sh BLUEPRINT... [--version X.Y.Z] [--apply]

Release one or more blueprint folders to the hosted catalog (MN_BLUEPRINT_SOURCE=host).
Blueprints that are already live stay published. Without --apply, the script only
builds and checks the release.

  BLUEPRINT        Folder name listed in index.json
  --version X.Y.Z  Hosted catalog version (default: next patch after the live release)
  --apply          Upload to the private GAR repository and activate the release

Environment:
  MN_DEPLOY_ROOT   mn-deploy checkout (default: the sibling MirrorNeuron workspace)
  MN_SDK_BIN       mn-sdk executable (default: mn-sdk on PATH)

Releasing needs `gcloud auth login` with GAR upload and Cloud Run update rights.
EOF
}

fail() {
  printf 'Error: %s\n' "$*" >&2
  exit 1
}

names=()
version=
apply=false
while [[ $# -gt 0 ]]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --apply) apply=true ;;
    --version)
      [[ $# -ge 2 ]] || fail "--version needs a value such as 5.1.2."
      version=${2#v}; shift ;;
    --version=*) version=${1#*=}; version=${version#v} ;;
    -*) usage >&2; exit 2 ;;
    *) names+=("${1%/}") ;;
  esac
  shift
done
[[ ${#names[@]} -gt 0 ]] || { usage >&2; exit 2; }
number='(0|[1-9][0-9]*)'
[[ -z "$version" || "$version" =~ ^$number\.$number\.$number$ ]] ||
  fail "--version must be MAJOR.MINOR.PATCH."

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
deploy=${MN_DEPLOY_ROOT:-}
if [[ -z "$deploy" ]]; then
  for deploy in "$root/../mirror-neuron-set/mn-deploy" "$root/../mn-deploy"; do
    [[ ! -d "$deploy" ]] || break
  done
fi
host_tool=$deploy/scripts/release/blueprints-host.sh
[[ -f "$host_tool" ]] || fail "mn-deploy was not found. Set MN_DEPLOY_ROOT to its checkout."
command -v python3 >/dev/null || fail "Python 3 is required."
command -v "${MN_SDK_BIN:-mn-sdk}" >/dev/null ||
  fail "mn-sdk was not found. Install MirrorNeuron or set MN_SDK_BIN."

# Release only committed source, so every hosted package can be traced to a revision.
for name in "${names[@]}"; do
  python3 - "$root/index.json" "$name" <<'PY' || fail "$name is not listed in index.json."
import json, sys
sys.exit(sys.argv[2] not in json.load(open(sys.argv[1], encoding="utf-8")))
PY
  folder=$root/$name
  [[ -f "$folder/manifest.json" ]] || fail "$name has no manifest.json. Initialize its submodule first."
  git -C "$folder" ls-files --error-unmatch manifest.json >/dev/null 2>&1 ||
    fail "$name is not committed to Git. Initialize its submodule or commit the folder first."
  changes=$(git -C "$folder" status --porcelain=v1 --untracked-files=normal -- .)
  if [[ -n "$changes" ]]; then
    ! "$apply" || fail "Commit the changes in $name before releasing it."
    printf 'Warning: %s has uncommitted changes. Commit them before you use --apply.\n' "$name" >&2
  fi
done
if "$apply"; then
  # Fail before the build: the upload is its last step.
  "${MN_GCLOUD_BIN:-gcloud}" auth print-access-token >/dev/null 2>&1 </dev/null ||
    fail "Google Cloud access is not available. Run: gcloud auth login"
fi

if [[ -z "$version" ]]; then
  listing=$(bash "$host_tool" list)
  [[ "$listing" =~ ^Hosted\ release\ v$number\.$number\.$number ]] ||
    fail "Could not read the live hosted release. Pass --version."
  version=${BASH_REMATCH[1]}.${BASH_REMATCH[2]}.$((BASH_REMATCH[3] + 1))
fi

# A new workspace always starts from the live release. A shared one could also hold
# edits that somebody staged for another release.
work=$(mktemp -d "${TMPDIR:-/tmp}/blueprint-release.XXXXXXXX")
for name in "${names[@]}"; do
  printf '==> Adding %s at %s\n' "$name" "$(git -C "$root/$name" rev-parse --short=12 HEAD)"
  bash "$host_tool" add "$root/$name" --replace --work-dir "$work"
done
publish=(publish --version "$version" --work-dir "$work")
if "$apply"; then
  printf '==> Publishing v%s\n' "$version"
  bash "$host_tool" "${publish[@]}" --apply
  rm -rf -- "$work"
else
  printf '==> Building v%s\n' "$version"
  bash "$host_tool" "${publish[@]}"
  printf 'Next: scripts/release-blueprint.sh %s --version %s --apply\n' "${names[*]}" "$version"
fi
