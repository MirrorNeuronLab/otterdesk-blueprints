#!/usr/bin/env bash
# Fast-forward development in the catalog, then in every nested repository it lists.
set -euo pipefail

usage() {
  printf 'Usage: %s\n' "$(basename "$0")"
  printf 'Pulls development in the catalog and then its submodules, cloning any that are missing.\n'
  printf 'Only fast-forwards. Local commits and changes are kept, and a repository that\n'
  printf 'cannot be updated safely is left as it is and listed at the end.\n'
}

if [[ $# -eq 1 && ( "$1" == --help || "$1" == -h ) ]]; then
  usage
  exit 0
fi
if [[ $# -ne 0 ]]; then
  usage >&2
  exit 1
fi

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
branch=refs/heads/development
upstream=refs/remotes/origin/development
skipped=()

skip() {
  printf 'Skipped: %s\n' "$2" >&2
  skipped[${#skipped[@]}]="$1: $2"
}

fetch_development() {
  git -C "$1" fetch --no-recurse-submodules origin "+$branch:$upstream"
}

# Clone a submodule that is not checked out yet and put it on development.
initialize_submodule() {
  local parent=$1 module_path=$2 repository=$1/$2
  if [[ -d "$repository" && -n "$(ls -A "$repository")" ]]; then
    skip "$repository" "The folder has files but is not a Git checkout. Move it aside, then rerun."
    return 1
  fi
  if ! git -C "$parent" submodule update --init --checkout -- "$module_path" ||
    ! fetch_development "$repository"; then
    skip "$repository" "Could not clone the submodule."
    return 1
  fi
  if git -C "$repository" show-ref --verify --quiet "$branch"; then
    git -C "$repository" switch development
  else
    git -C "$repository" switch --create development --track origin/development
  fi || {
    skip "$repository" "Could not switch to development."
    return 1
  }
}

update_repository() {
  local repository=$1 actual_root git_directory state ahead
  # A broken checkout must not resolve to the parent through Git's directory search.
  actual_root=$(git -C "$repository" rev-parse --show-toplevel 2>/dev/null) || actual_root=
  if [[ "$actual_root" != "$repository" ]]; then
    skip "$repository" "Not a Git repository."
    return
  fi
  git_directory=$(git -C "$repository" rev-parse --absolute-git-dir)
  for state in MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD rebase-merge rebase-apply; do
    if [[ -e "$git_directory/$state" ]]; then
      skip "$repository" "Finish the in-progress Git operation first."
      return
    fi
  done
  if [[ "$(git -C "$repository" symbolic-ref --quiet HEAD)" != "$branch" ]]; then
    skip "$repository" "Switch to development first."
    return
  fi
  if ! fetch_development "$repository"; then
    skip "$repository" "Could not fetch development from origin."
    return
  fi

  if git -C "$repository" merge-base --is-ancestor "$upstream" HEAD; then
    ahead=$(git -C "$repository" rev-list --count "$upstream..HEAD")
    if [[ "$ahead" -eq 0 ]]; then
      printf 'Already up to date.\n'
    else
      printf 'Already up to date, with %s local commit(s) to push.\n' "$ahead"
    fi
  elif ! git -C "$repository" merge-base --is-ancestor HEAD "$upstream"; then
    skip "$repository" "Local and remote development have diverged. Merge or rebase, then rerun."
  elif ! git -C "$repository" -c submodule.recurse=false merge --ff-only "$upstream"; then
    skip "$repository" "Local changes block the update. Commit or stash them, then rerun."
  fi
}

# Update the parent first, because the pull can add submodules.
pull_tree() {
  local repository=$1 entry module_path child
  printf '\nPulling %s (development)\n' "$repository"
  update_repository "$repository"

  [[ -f "$repository/.gitmodules" ]] || return 0
  # Read the list on descriptor 3 so that SSH cannot consume it from standard input.
  while IFS= read -r -d '' -u 3 entry; do
    module_path=${entry#*$'\n'}
    child=$repository/$module_path
    if [[ ! -e "$child/.git" ]]; then
      printf '\nInitializing %s\n' "$child"
      initialize_submodule "$repository" "$module_path" || continue
    fi
    pull_tree "$child"
  done 3< <(git config --null --file "$repository/.gitmodules" --get-regexp '^submodule\..*\.path$' || [[ $? -eq 1 ]])
}

pull_tree "$root"

if [[ ${#skipped[@]} -gt 0 ]]; then
  printf '\nNot updated:\n' >&2
  printf '  %s\n' "${skipped[@]}" >&2
  exit 1
fi
printf '\nPulled the catalog and all blueprint repositories.\n'
