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

# The packages of the output rows of every board, the `nix run` apps
# that write them with the version of the tree into the repo's build/
# directory, and the check that holds the CI jobs to the rows.
#
# `nix run .#rp2350-image` writes `build/ubos-rp2350-<version>.bin`, and
# the board that runs it reports the same version. `nix run
# .#firmware-files` writes every file of every board, with SHA256SUMS.
# A package holds the file of the unstamped build, which reports
# `unstamped`.
{
  pkgs,
  # Which brand each board ships, from nix/brands.nix.
  brands,
  # The output rows of every board, by output key, each made by `mkRow`
  # in nix/lib.nix.
  outputs,
}:
let
  inherit (pkgs) lib;

  treeVersion = pkgs.callPackage ../pkgs/tree-version { };
  stampId = pkgs.callPackage ../pkgs/stamp-id { };

  # The shell lines that set the directory "$dest" in build/, the
  # version "$version" of the tree, and a directory "$work" that is
  # removed at the exit. They run in the checkout, outside nix, because
  # only there git has the tags that make the version.
  prologue = ''
    set -euo pipefail
    root="$(${pkgs.git}/bin/git rev-parse --show-toplevel)"
    dest="$root/build"
    mkdir -p "$dest"
    version="$(${lib.getExe treeVersion})"
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
  '';

  # The shell lines that write the file of `row` to "$file" in "$dest",
  # cut from a copy of its ELF that holds "$version". The cut tools print
  # to stderr, so the last line on stdout stays the path of the file.
  writeRow = row: ''
    elf="$work/${row.name}-${row.ext}.elf"
    install -m644 ${row.elf} "$elf"
    ${lib.getExe stampId} "$elf" "$version"
    file="$dest/${baseNameOf (brands.dirFor row.name)}-${row.name}-$version.${row.ext}"
    ${row.pack} "$elf" "$file" >&2
  '';

  # The name `sha256sum -c` is given in the directory of the files.
  sumsFile = "SHA256SUMS";

  # Write the one file of an output row into the repo's build/ directory
  # and print the absolute path of the written file as the last stdout
  # line, so the artifact survives `nix run` without dangling
  # /nix/store symlinks.
  mkCopyApp = row: {
    type = "app";
    program = toString (
      pkgs.writeShellScript "${row.name}-${row.ext}-to-build" (
        prologue
        + writeRow row
        + ''
          echo "${row.name} ${row.what} $version written to:" >&2
          echo "$file"
        ''
      )
    );
    meta.description = "Write the ${row.name} ${row.what} into the repo build/ directory";
  };

  # Every file of `outputs` in one directory, with the checksums a
  # download is checked against. The files are links, so the package
  # costs no second copy of an ELF.
  mkFirmwareFiles =
    outputs:
    pkgs.runCommand "firmware-files" { } ''
      mkdir -p "$out"
      cd "$out"
      ln -s ${
        lib.concatMapStringsSep " " (output: "${output.drv}/*.${output.ext}") (lib.attrValues outputs)
      } .
      files=(*)
      sha256sum "''${files[@]}" > ${sumsFile}
    '';

  # Write every file of `outputs` into the repo's build/ directory with
  # one version, with the checksums a download is checked against, and
  # print that directory as the last stdout line.
  mkFirmwareFilesApp = outputs: {
    type = "app";
    program = toString (
      pkgs.writeShellScript "firmware-files-to-build" (
        prologue
        + ''
          files=()
        ''
        + lib.concatMapStrings (
          row:
          writeRow row
          + ''
            files+=("$(basename "$file")")
          ''
        ) (lib.attrValues outputs)
        + ''
          (cd "$dest" && sha256sum "''${files[@]}" > ${sumsFile})
          echo "firmware files $version written to:" >&2
          echo "$dest"
        ''
      )
    );
    meta.description = "Write every firmware file and ${sumsFile} into the repo build/ directory";
  };

  # Fail when the jobs of the CI file `jobs` are not the rows of
  # `outputs`. A row with no job is a file that no pipeline keeps, and a
  # job with no row finds no app once it runs on the default branch.
  mkJobsCheck =
    outputs: jobs:
    let
      rows = pkgs.writeText "firmware-rows" (lib.concatLines (lib.attrNames outputs));
    in
    pkgs.runCommand "firmware-jobs" { } ''
      export LC_ALL=C
      sed -n 's/^\([^.#[:space:]][^:]*\):$/\1/p' ${jobs} | sort > jobs
      unkept=$(sort ${rows} | comm -23 - jobs)
      stale=$(sort ${rows} | comm -13 - jobs)
      for asset in $unkept; do
        echo "the firmware stage has no job for $asset" >&2
      done
      for job in $stale; do
        echo "the firmware stage has the job $job, and no output row has that name" >&2
      done
      if [ -n "$unkept" ]; then
        echo "add a job of each name to ${baseNameOf jobs}" >&2
      fi
      if [ -n "$stale" ]; then
        echo "remove each job with no output row from ${baseNameOf jobs}" >&2
      fi
      if [ -n "$unkept$stale" ]; then
        exit 1
      fi
      touch "$out"
    '';

  firmwareFiles = mkFirmwareFiles outputs;
  # A tree with no row has no `firmware-files`, because the package
  # needs a file to link.
  hasRows = outputs != { };
in
{
  packages =
    lib.mapAttrs (_: output: output.drv) outputs
    // lib.optionalAttrs hasRows {
      firmware-files = firmwareFiles;
    };

  apps =
    lib.mapAttrs (_: mkCopyApp) outputs
    // lib.optionalAttrs hasRows {
      firmware-files = mkFirmwareFilesApp outputs;
    };

  jobsCheck = mkJobsCheck outputs;
}
