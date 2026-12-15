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

# Runs tree-version in git trees that it makes, one case for each rule
# of the version. Call it with no argument from an empty directory.

# The time that GitLab made the pipeline at, and the same time as the
# version holds it.
readonly PIPELINE_TIME="2026-12-10T12:00:00Z"
readonly STAMP="261210120000"

# A tag that breaks the form of a release, and one whose version with a
# time and a commit is longer than the build id symbol.
readonly WRONG_TAG="2026.13"
readonly LONG_TAG="2026.12.9.rc.1000000000000000000"

# Dev tags that break the form: a count of 0, and a second separator.
readonly WRONG_DEV_TAGS=("2027.02.dev.0" "2027.02-dev.1")

err() {
  echo "tree-version-test: $*" >&2
}

# Fails unless tree-version prints the text `want`.
expect() {
  local want="$1" got
  got="$(tree-version)"
  if [[ "${got}" != "${want}" ]]; then
    err "The version is ${got}, and the test expects ${want}."
    exit 1
  fi
}

# Fails unless tree-version stops with an error.
expect_error() {
  local got
  if got="$(tree-version 2>/dev/null)"; then
    err "The version is ${got}, and the test expects an error."
    exit 1
  fi
}

# Commits a change to the one file of the tree.
commit() {
  echo "$1" >>file
  git add file
  git commit -q -m "$1"
}

# The first digits of the commit, as a version holds them.
short_head() {
  git rev-parse HEAD | cut -c1-7
}

main() {
  export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.com
  export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.com
  export CI_PIPELINE_CREATED_AT="${PIPELINE_TIME}"

  git init -q -b master tree
  cd tree
  commit one
  expect "999.99.${STAMP}.$(short_head)"

  git tag 2026.11
  expect "999.99.${STAMP}.$(short_head)"

  GIT_COMMITTER_DATE="2026-12-01T00:00:00Z" git tag -a -m rc 2026.12.rc.1
  expect "2026.12.rc.1"

  GIT_COMMITTER_DATE="2026-12-02T00:00:00Z" git tag -a -m release 2026.12
  expect "2026.12"

  echo change >>file
  expect "2026.12.${STAMP}.$(short_head).dirty"
  git checkout -q file

  touch untracked
  expect "2026.12"

  commit two
  expect "2026.12.${STAMP}.$(short_head)"

  local version
  version="$(CI_PIPELINE_CREATED_AT="" tree-version)"
  if [[ ! "${version}" =~ ^2026\.12\.[0-9]{12}\.[0-9a-f]{7}$ ]]; then
    err "The version ${version} holds no time of the stamp."
    exit 1
  fi

  git tag -a -m wrong "${WRONG_TAG}"
  expect_error
  git tag -d "${WRONG_TAG}" >/dev/null

  git tag -a -m long "${LONG_TAG}"
  echo change >>file
  expect_error
  git checkout -q file
  git tag -d "${LONG_TAG}" >/dev/null

  # The cut of a release: an empty commit on the release branch takes the
  # candidate, and the commit of master under it takes the dev tag.
  git tag -a -m dev 2027.02.dev.1
  expect "2027.02.dev.1"
  git checkout -q -b release-2027.01
  git commit -q --allow-empty -m cut
  git tag -a -m rc 2027.01.rc.1
  expect "2027.01.rc.1"
  commit fix
  expect "2027.01.rc.1.${STAMP}.$(short_head)"
  git checkout -q master
  commit three
  expect "2027.02.dev.1.${STAMP}.$(short_head)"

  local wrong
  for wrong in "${WRONG_DEV_TAGS[@]}"; do
    git tag -a -m wrong "${wrong}"
    expect_error
    git tag -d "${wrong}" >/dev/null
  done

  cd ..
  git init -q -b master outer
  cd outer
  git -c protocol.file.allow=always submodule add -q "${PWD}/../tree" inner
  git commit -q -m outer
  cd inner
  expect "999.99.${STAMP}.$(git -C .. rev-parse HEAD | cut -c1-7)"
}

main "$@"
