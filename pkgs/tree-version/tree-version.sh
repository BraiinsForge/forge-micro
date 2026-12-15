# Copyright (C) 2026  Braiins Systems s.r.o.
#
# This program is free software: you can redistribute it and/or modify
# it under the terms of the GNU General Public License as published by
# the Free Software Foundation, either version 3 of the License, or
# (at your option) any later version.
#
# This program is distributed in the hope that it will be useful,
# but WITHOUT ANY WARRANTY; without even the implied warranty of
# MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
# GNU General Public License for more details.
#
# You should have received a copy of the GNU General Public License
# along with this program.  If not, see <https://www.gnu.org/licenses/>.
#
# Braiins Systems s.r.o. reserves the right to grant any party a license
# to this program, or any part thereof, under any terms, and such a grant
# shall be considered distinct from the grant above.

# Prints the version of the git tree that holds the working directory.
# Call it with no argument from a directory of the tree. The tree is the
# outer repository when the directory is in a submodule, so a board of a
# nested tree gets the version of the checkout that builds it.
#
# A clean checkout of a release tag or a dev tag prints the tag, as
# `2026.12`, `2026.12.rc.1` or `2027.01.dev.1`. Any other checkout prints
# `<tag>.<yymmddHHMMSS>.<commit>[.dirty]`, with the UTC time of the
# stamp. In CI the time is the one that GitLab made the pipeline at, so
# all files of one pipeline have one version. A tree that has no release
# tag yet takes the tag `999.99`.
#
# The form of a tag comes from forms.sh, which default.nix puts in front
# of this file.

# The tag of a tree that has no release tag yet.
readonly NO_TAG="999.99"

# The size of the build id symbol in ubos-core, and so the longest
# version.
readonly MAX_LEN=48

# The digits of the commit in a version.
readonly COMMIT_LEN=7

err() {
  echo "tree-version: $*" >&2
}

main() {
  local root
  root="$(git rev-parse --show-superproject-working-tree)"
  if [[ -z "${root}" ]]; then
    root="$(git rev-parse --show-toplevel)"
  fi

  # `describe` with no `--tags` reads annotated tags only, so a local
  # lightweight tag names no release.
  local tag
  if ! tag="$(git -C "${root}" describe --abbrev=0 --match '20*' HEAD \
    2>/dev/null)"; then
    tag="${NO_TAG}"
  elif [[ ! "${tag}" =~ ${RELEASE_RE} && ! "${tag}" =~ ${DEV_RE} ]]; then
    err "The tag ${tag} is not a release tag, such as 2026.12.rc.1," \
      "and not a dev tag, such as 2027.01.dev.1."
    exit 1
  fi

  # `git status` compares the content of a file. `git diff-index` trusts
  # the times in the index and calls a file changed after a `touch`.
  local changes dirty=""
  changes="$(git -C "${root}" status --porcelain --untracked-files=no)"
  if [[ -n "${changes}" ]]; then
    dirty=".dirty"
  fi

  local head tagged="" version
  head="$(git -C "${root}" rev-parse HEAD)"
  if [[ "${tag}" != "${NO_TAG}" ]]; then
    tagged="$(git -C "${root}" rev-parse "${tag}^{commit}")"
  fi
  if [[ -z "${dirty}" && "${tagged}" == "${head}" ]]; then
    version="${tag}"
  else
    local time
    time="$(TZ=UTC0 date -d "${CI_PIPELINE_CREATED_AT:-now}" \
      +%y%m%d%H%M%S)"
    version="${tag}.${time}.${head:0:COMMIT_LEN}${dirty}"
  fi

  if (( ${#version} > MAX_LEN )); then
    err "The version ${version} is longer than ${MAX_LEN} bytes."
    exit 1
  fi
  echo "${version}"
}

main "$@"
