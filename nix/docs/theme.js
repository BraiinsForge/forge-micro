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

// The theme of the pages that nix/docs.nix writes. It reads and writes
// the settings that the pages of rustdoc keep in the storage of the
// browser, so one choice holds for the whole site.
(function () {
  "use strict";

  var PREFIX = "rustdoc-";
  var DARK = "dark";
  var LIGHT = "light";

  // The storage throws in a browser that blocks it, and the page then
  // keeps the default.
  function read(name) {
    try {
      return localStorage.getItem(PREFIX + name);
    } catch (e) {
      return null;
    }
  }

  function write(name, value) {
    try {
      localStorage.setItem(PREFIX + name, value);
    } catch (e) {}
  }

  // Rustdoc has more dark themes than one, and each of them is dark here.
  function current() {
    if (read("use-system-theme") === "true") {
      return matchMedia("(prefers-color-scheme: dark)").matches ? DARK : LIGHT;
    }
    return read("theme") === LIGHT ? LIGHT : DARK;
  }

  function other(theme) {
    return theme === DARK ? LIGHT : DARK;
  }

  function show(theme) {
    document.documentElement.dataset.theme = theme;
    var button = document.getElementById("theme-toggle");
    if (button) {
      button.hidden = false;
      button.textContent = other(theme) === DARK ? "Dark mode" : "Light mode";
    }
  }

  // The script runs in the head, so the first paint has the theme.
  show(current());

  document.addEventListener("DOMContentLoaded", function () {
    show(current());
    document.getElementById("theme-toggle").addEventListener("click", function () {
      var next = other(current());
      write("use-system-theme", "false");
      write("theme", next);
      show(next);
    });
  });
})();
