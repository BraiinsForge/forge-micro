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

# The forms of a version tag, for every tool that reads or checks a tag.
# A tag is a DateVer version (date-ver.com): the year, the month with
# its zero, and identifiers after it, with `.` as the one separator.

# The year and the month of a release line, as `2026.12`, and a count
# from 1 with no leading zero.
readonly MONTH_RE='20[0-9]{2}\.(0[1-9]|1[0-2])'
readonly COUNT_RE='[1-9][0-9]*'

# A release tag: a month, an optional fix and an optional candidate, as
# `2026.12`, `2026.12.1`, `2026.12.rc.1` or `2026.12.1.rc.1`. A fix
# stops at 9, because `2026.12.10` reads as a day.
readonly RELEASE_RE="^${MONTH_RE}(\.[1-9])?(\.rc\.${COUNT_RE})?$"

# A dev tag: the month of the next release and a count, as
# `2027.01.dev.1`. Master takes it when a release branch leaves it, so
# a build of master names the release that comes next.
readonly DEV_RE="^${MONTH_RE}\.dev\.${COUNT_RE}$"
