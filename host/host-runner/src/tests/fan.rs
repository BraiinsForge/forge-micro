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

//! Unit tests for the hwmon fan controller against a temporary tree.

use std::os::unix::fs::symlink;

use super::*;

/// A directory under the system temporary directory that is removed on
/// drop, so each test builds its own stand-in for the platform tree.
struct Tree(PathBuf);

impl Tree {
    fn new(test: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("host-runner-fan-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temporary tree is creatable");
        Self(root)
    }

    /// Creates the directory `relative` with a `name` file holding `name`.
    fn device(&self, relative: &str, name: &str) -> PathBuf {
        let dir = self.0.join(relative);
        fs::create_dir_all(&dir).expect("device directory is creatable");
        fs::write(dir.join("name"), name).expect("name file is writable");
        dir
    }

    /// Creates a file `relative` to stand in for a `pwm1` attribute.
    fn pwm(&self, relative: &str) -> PathBuf {
        let path = self.0.join(relative);
        fs::write(&path, "").expect("pwm file is writable");
        path
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn read_pwm(path: &Path) -> String {
    fs::read_to_string(path).expect("pwm file is readable")
}

#[test]
fn set_speed_never_writes_below_the_pwm_floor() {
    let tree = Tree::new("floor");
    let pwm = tree.pwm("pwm1");
    let controller = FanHwmonController {
        pwm_paths: vec![pwm.clone()],
    };

    controller.set_speed(0);
    assert_eq!(read_pwm(&pwm), MIN_PWM_VALUE.to_string());
    controller.set_speed(5);
    assert_eq!(read_pwm(&pwm), MIN_PWM_VALUE.to_string());
}

#[test]
fn park_at_full_speed_writes_full_scale_to_every_fan() {
    let tree = Tree::new("park");
    let first = tree.pwm("first");
    let second = tree.pwm("second");
    let controller = FanHwmonController {
        pwm_paths: vec![first.clone(), second.clone()],
    };

    controller.park_at_full_speed();

    assert_eq!(read_pwm(&first), "255");
    assert_eq!(read_pwm(&second), "255");
}

#[test]
fn set_speed_scales_percent_to_the_pwm_range_and_clamps_above_full() {
    let tree = Tree::new("scale");
    let pwm = tree.pwm("pwm1");
    let controller = FanHwmonController {
        pwm_paths: vec![pwm.clone()],
    };

    controller.set_speed(50);
    assert_eq!(read_pwm(&pwm), "128");
    controller.set_speed(200);
    assert_eq!(read_pwm(&pwm), "255");
}

#[test]
fn set_speed_still_writes_the_fans_after_one_that_fails() {
    let tree = Tree::new("failing");
    let missing = tree.0.join("absent").join("pwm1");
    let pwm = tree.pwm("pwm1");
    let controller = FanHwmonController {
        pwm_paths: vec![missing, pwm.clone()],
    };

    controller.set_speed(100);

    assert_eq!(read_pwm(&pwm), "255");
}

#[test]
fn find_returns_every_directory_whose_name_file_says_pwmfan() {
    let tree = Tree::new("find");
    // The kernel ends the attribute with a newline, so the match trims it.
    let shallow = tree.device("fan0", "pwmfan\n");
    let nested = tree.device("soc/bus/fan1", "pwmfan\n");
    tree.device("soc/sensor", "lm75\n");
    tree.device("soc/other", "pwmfan-extra\n");

    let mut found = find_pwmfan_devices(&tree.0, 0);
    found.sort();

    assert_eq!(found, vec![shallow, nested]);
}

#[test]
fn find_does_not_follow_a_symlink_back_up_the_tree() {
    let tree = Tree::new("symlink");
    let device = tree.device("fan0", "pwmfan\n");
    symlink(&tree.0, device.join("subsystem")).expect("symlink is creatable");
    symlink(&device, tree.0.join("alias")).expect("symlink is creatable");

    assert_eq!(find_pwmfan_devices(&tree.0, 0), vec![device]);
}

#[test]
fn find_stops_below_the_search_depth_ceiling() {
    let tree = Tree::new("depth");
    // A device is reported by the walk of its parent, and the deepest
    // parent the walk reads is the one MAX_SEARCH_DEPTH levels down.
    let deepest_parent = "d/".repeat(MAX_SEARCH_DEPTH);
    let reachable = tree.device(&format!("{deepest_parent}fan"), "pwmfan\n");
    tree.device(&format!("{deepest_parent}d/fan"), "pwmfan\n");

    assert_eq!(find_pwmfan_devices(&tree.0, 0), vec![reachable]);
}

#[test]
fn find_returns_nothing_for_a_root_that_cannot_be_read() {
    let tree = Tree::new("missing");

    assert_eq!(
        find_pwmfan_devices(&tree.0.join("absent"), 0),
        Vec::<PathBuf>::new()
    );
}
