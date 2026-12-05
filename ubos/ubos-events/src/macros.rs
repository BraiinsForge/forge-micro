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

/// Maps a type token to the corresponding [`ArgWidth`] variant.
///
/// This is an internal helper invoked by the [`events!`] macro.
#[doc(hidden)]
#[macro_export]
macro_rules! __arg_width {
    (u8) => {
        $crate::ArgWidth::U8
    };
    (u16) => {
        $crate::ArgWidth::U16
    };
    (u32) => {
        $crate::ArgWidth::U32
    };
    (i8) => {
        $crate::ArgWidth::I8
    };
    (i16) => {
        $crate::ArgWidth::I16
    };
    (i32) => {
        $crate::ArgWidth::I32
    };
    (Temperature) => {
        $crate::ArgWidth::Temperature
    };
    (Frequency) => {
        $crate::ArgWidth::Frequency
    };
    (Voltage) => {
        $crate::ArgWidth::Voltage
    };
    (Power) => {
        $crate::ArgWidth::Power
    };
    (Efficiency) => {
        $crate::ArgWidth::Efficiency
    };
    ($cause:tt) => {
        $crate::ArgWidth::Cause(<$cause as $crate::Cause>::WORDS)
    };
}

/// Wraps a value expression in the corresponding [`Arg`] variant.
#[doc(hidden)]
#[macro_export]
macro_rules! __arg_value {
    (u8,  $val:expr) => {
        $crate::Arg::U8($val)
    };
    (u16, $val:expr) => {
        $crate::Arg::U16($val)
    };
    (u32, $val:expr) => {
        $crate::Arg::U32($val)
    };
    (i8,  $val:expr) => {
        $crate::Arg::I8($val)
    };
    (i16, $val:expr) => {
        $crate::Arg::I16($val)
    };
    (i32, $val:expr) => {
        $crate::Arg::I32($val)
    };
    (Temperature, $val:expr) => {
        $crate::Arg::I32($val.millicelsius())
    };
    (Frequency, $val:expr) => {
        $crate::Arg::U32($val.khz())
    };
    (Voltage, $val:expr) => {
        $crate::Arg::U32($val.mv())
    };
    (Power, $val:expr) => {
        $crate::Arg::U32($val.mw())
    };
    (Efficiency, $val:expr) => {
        $crate::Arg::U32($val.mj_per_th())
    };
    ($cause:tt, $val:expr) => {
        $crate::Arg::U8($crate::Cause::code($val))
    };
}

/// Passes a value to the log line of an event. A cause logs as its word.
#[doc(hidden)]
#[macro_export]
macro_rules! __log_arg {
    (u8, $val:expr) => {
        $val
    };
    (u16, $val:expr) => {
        $val
    };
    (u32, $val:expr) => {
        $val
    };
    (i8, $val:expr) => {
        $val
    };
    (i16, $val:expr) => {
        $val
    };
    (i32, $val:expr) => {
        $val
    };
    (Temperature, $val:expr) => {
        $val
    };
    (Frequency, $val:expr) => {
        $val
    };
    (Voltage, $val:expr) => {
        $val
    };
    (Power, $val:expr) => {
        $val
    };
    (Efficiency, $val:expr) => {
        $val
    };
    ($cause:tt, $val:expr) => {
        $crate::Cause::word($val)
    };
}

/// Maps the severity keyword to the [`Severity`] variant.
#[doc(hidden)]
#[macro_export]
macro_rules! __severity {
    (info) => {
        $crate::Severity::Info
    };
    (warn) => {
        $crate::Severity::Warn
    };
    (error) => {
        $crate::Severity::Error
    };
}

/// Maps the severity keyword to the matching `ubos_logging` macro name.
#[doc(hidden)]
#[macro_export]
macro_rules! __log_sev {
    (info,  $fmt:expr $(, $arg:expr)*) => { $crate::ubos_logging::info!($fmt $(, $arg)*)  };
    (warn,  $fmt:expr $(, $arg:expr)*) => { $crate::ubos_logging::warn!($fmt $(, $arg)*)  };
    (error, $fmt:expr $(, $arg:expr)*) => { $crate::ubos_logging::error!($fmt $(, $arg)*) };
}

/// Declares a group of typed events, generating typed emit functions and a catalog.
///
/// # Syntax
///
/// ```rust,ignore
/// ubos_events::events! {
///     fn_name(arg0: u16, arg1: u32) warn  = "format string {} {}",
///     fn_name2()                    error = "no-arg format",
/// }
/// ```
///
/// `severity` is one of `info`, `warn`, or `error`. Each `ty` is one of
/// `u8`, `u16`, `u32`, `i8`, `i16`, `i32`, or one of the units
/// `Temperature`, `Frequency`, `Voltage`, `Power` and `Efficiency`, which
/// must be in scope where the macro is called. A unit renders in degrees,
/// MHz, volts, watts or J/TH, in the log line and in the browser alike.
/// A type declared by [`cause!`](crate::cause) is a cause: it records as one
/// byte and renders as its word, in the log line and in the browser alike.
///
/// # Output
///
/// Expands to `pub mod events { ... }` containing:
/// - `pub const CATALOG: &[EventDef]` — one entry per declared event.
/// - One [`EventDef`](crate::EventDef) per entry in the link section that
///   [`catalog`](crate::catalog) reads.
/// - One `pub fn fn_name(arg0: ty0, ...)` per entry that calls [`crate::record`]
///   and emits a paired `ubos_logging` line at the declared severity.
#[macro_export]
macro_rules! events {
    (
        $(
            $fn_name:ident ( $($arg_name:ident : $arg_type:tt),* )
                $sev:ident = $fmt:literal
        ),* $(,)?
    ) => {
        pub mod events {
            #[allow(unused_imports)]
            use super::*;

            /// Event definitions for the enclosing module, one entry per declared event.
            ///
            /// A `const`, not a `static`, so firmware can aggregate the
            /// per-crate catalogs into one `&[&[EventDef]]` in a `const`
            /// initialiser; a `static` referring to another `static` is rejected.
            pub const CATALOG: &[$crate::EventDef] = &[
                $(
                    $crate::EventDef {
                        code:     $crate::const_fnv1a(stringify!($fn_name)),
                        severity: $crate::__severity!($sev),
                        fmt:      $fmt,
                        args:     &[ $( $crate::__arg_width!($arg_type) ),* ],
                    },
                )*
            ];

            // `ubos_events::catalog` reads this section. A `static` holds
            // each definition, because a section takes no `const`. The
            // linker refuses two definitions of one symbol, so two events
            // of one name stop the build of the image that links both. With
            // LTO that error reads `failed to load bitcode of module`.
            $(
                const _: () = {
                    #[used]
                    #[unsafe(link_section = "ubos_events")]
                    #[unsafe(export_name = concat!("ubos_event_", stringify!($fn_name)))]
                    static DEFINITION: $crate::EventDef = $crate::EventDef {
                        code:     $crate::const_fnv1a(stringify!($fn_name)),
                        severity: $crate::__severity!($sev),
                        fmt:      $fmt,
                        args:     &[ $( $crate::__arg_width!($arg_type) ),* ],
                    };
                };
            )*

            // See `MAX_FMT_LEN`.
            $(
                const _: () = assert!(
                    $fmt.len() <= $crate::MAX_FMT_LEN,
                    "event fmt string exceeds MAX_FMT_LEN catalog JSON budget"
                );
            )*

            // See `MAX_CAUSE_JSON`.
            $(
                const _: () = assert!(
                    $crate::cause_json_len(&[ $( $crate::__arg_width!($arg_type) ),* ])
                        <= $crate::MAX_CAUSE_JSON,
                    "event cause words exceed MAX_CAUSE_JSON catalog JSON budget"
                );
            )*

            $(
                #[doc = concat!("Records a `", stringify!($fn_name), "` event into the global ring and emits a paired log line.")]
                pub fn $fn_name( $($arg_name: $arg_type),* ) {
                    $crate::record(
                        $crate::const_fnv1a(stringify!($fn_name)),
                        $crate::__severity!($sev),
                        &[ $( $crate::__arg_value!($arg_type, $arg_name) ),* ],
                    );
                    $crate::__log_sev!($sev, $fmt $(, $crate::__log_arg!($arg_type, $arg_name))*);
                }
            )*
        }
    };
}
