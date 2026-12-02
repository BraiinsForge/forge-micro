// Copyright (C) 2026  Braiins Systems s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. reserves the right to grant any party a license
// to this program, or any part thereof, under any terms, and such a grant
// shall be considered distinct from the grant above.

//! Tests of the command line: each drives `run` with the arguments a
//! shell would pass and checks the error or the file it leaves.

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use crate::UsageError;

const FIXTURE: &str = include_str!("fixtures/snapshot.json");

/// A directory of one test, holding the fixture snapshot as a file. It
/// exists so that tests running at once do not share an output path.
struct Workspace(PathBuf);

impl Workspace {
    fn new(test: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("snapshot-{}-{test}", std::process::id()));
        fs::create_dir_all(&directory).expect("temp dir is writable");
        fs::write(directory.join("snapshot.json"), FIXTURE).expect("temp dir is writable");
        Self(directory)
    }

    fn path(&self, name: &str) -> OsString {
        self.0.join(name).into_os_string()
    }

    /// The command line that renders the fixture, with `rest` after the
    /// input path.
    fn arguments(&self, rest: &[&str]) -> Vec<OsString> {
        let mut arguments = vec![OsString::from("snapshot"), self.path("snapshot.json")];
        arguments.extend(rest.iter().map(|name| self.path(name)));
        arguments
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs the command line `arguments` and returns what it printed.
fn run(arguments: impl IntoIterator<Item = OsString>) -> Result<String, Box<dyn Error>> {
    let mut stdout = Vec::new();
    crate::run(arguments, &mut stdout)?;
    Ok(String::from_utf8(stdout).expect("the report is text"))
}

#[test]
fn no_input_path_is_a_usage_error() {
    let error = run([OsString::from("snapshot")]).expect_err("an input path is required");
    assert!(error.is::<UsageError>());
}

#[test]
fn unknown_output_extension_is_a_usage_error() {
    let workspace = Workspace::new("extension");
    let error = run(workspace.arguments(&["report.pdf"])).expect_err("pdf is not an output");
    assert!(error.is::<UsageError>());
    assert!(!workspace.0.join("report.pdf").exists());
}

#[cfg(unix)]
#[test]
fn non_utf8_argument_is_reported() {
    use std::os::unix::ffi::OsStringExt;

    let error = run([OsString::from("snapshot"), OsString::from_vec(vec![0xff])])
        .expect_err("the path is not UTF-8");
    assert_eq!(
        error.to_string(),
        "command-line argument is not valid UTF-8"
    );
}

#[test]
fn missing_input_file_is_an_error() {
    let workspace = Workspace::new("missing");
    let arguments = [OsString::from("snapshot"), workspace.path("absent.json")];
    let error = run(arguments).expect_err("the input does not exist");
    assert!(error.is::<std::io::Error>());
}

#[test]
fn invalid_snapshot_is_an_error() {
    let workspace = Workspace::new("invalid");
    fs::write(workspace.0.join("snapshot.json"), "{}").expect("temp dir is writable");
    let error = run(workspace.arguments(&[])).expect_err("the envelope has no version");
    assert!(error.is::<serde_json::Error>());
}

#[test]
fn input_alone_renders_to_stdout() {
    let workspace = Workspace::new("stdout");
    let printed = run(workspace.arguments(&[])).expect("the fixture renders");
    assert!(printed.contains("Device summary"));
    assert!(!printed.contains("<html"));
}

#[test]
fn md_output_is_the_markdown_report() {
    let workspace = Workspace::new("markdown");
    let printed = run(workspace.arguments(&["report.MD"])).expect("the fixture renders");
    assert_eq!(printed, "");
    let report = fs::read_to_string(workspace.0.join("report.MD")).expect("report was written");
    assert!(report.contains("Device summary"));
    assert!(!report.contains("<html"));
}

#[test]
fn html_output_is_the_html_report() {
    let workspace = Workspace::new("html");
    let printed = run(workspace.arguments(&["report.html"])).expect("the fixture renders");
    assert_eq!(printed, "");
    let report = fs::read_to_string(workspace.0.join("report.html")).expect("report was written");
    assert!(report.contains("<html"));
}
