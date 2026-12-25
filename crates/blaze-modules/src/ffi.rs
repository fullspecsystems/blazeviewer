//! The part of libopenmpt's C interface that's used here (libopenmpt/libopenmpt.h).
use std::ffi::{c_char, c_int, c_void};

/// Only ever behind a pointer.
#[repr(C)]
pub struct Mod {
    _private: [u8; 0],
}

/// A name and a value; the list ends with two null pointers.
#[repr(C)]
pub struct Ctl {
    pub name: *const c_char,
    pub value: *const c_char,
}

pub type Log = Option<unsafe extern "C" fn(*const c_char, *mut c_void)>;
pub type OnError = Option<unsafe extern "C" fn(c_int, *mut c_void) -> c_int>;

extern "C" {
    pub fn openmpt_get_string(key: *const c_char) -> *const c_char;
    pub fn openmpt_free_string(text: *const c_char);
    pub fn openmpt_probe_file_header(
        flags: u64,
        data: *const c_void,
        size: usize,
        filesize: u64,
        log: Log,
        log_user: *mut c_void,
        on_error: OnError,
        error_user: *mut c_void,
        error: *mut c_int,
        message: *mut *const c_char,
    ) -> c_int;
    pub fn openmpt_module_create_from_memory2(
        data: *const c_void,
        size: usize,
        log: Log,
        log_user: *mut c_void,
        on_error: OnError,
        error_user: *mut c_void,
        error: *mut c_int,
        message: *mut *const c_char,
        ctls: *const Ctl,
    ) -> *mut Mod;
    pub fn openmpt_module_destroy(m: *mut Mod);
    pub fn openmpt_module_read_interleaved_float_stereo(
        m: *mut Mod,
        rate: i32,
        frames: usize,
        out: *mut f32,
    ) -> usize;
    pub fn openmpt_module_get_duration_seconds(m: *mut Mod) -> f64;
    pub fn openmpt_module_get_position_seconds(m: *mut Mod) -> f64;
    pub fn openmpt_module_set_position_seconds(m: *mut Mod, seconds: f64) -> f64;
    pub fn openmpt_module_get_metadata(m: *mut Mod, key: *const c_char) -> *const c_char;
    pub fn openmpt_module_get_current_estimated_bpm(m: *mut Mod) -> f64;
    pub fn openmpt_module_get_current_order(m: *mut Mod) -> i32;
    pub fn openmpt_module_get_current_row(m: *mut Mod) -> i32;
    pub fn openmpt_module_get_current_channel_vu_mono(m: *mut Mod, channel: i32) -> f32;
    pub fn openmpt_module_get_num_channels(m: *mut Mod) -> i32;
    pub fn openmpt_module_get_num_orders(m: *mut Mod) -> i32;
    pub fn openmpt_module_get_num_patterns(m: *mut Mod) -> i32;
    pub fn openmpt_module_get_num_instruments(m: *mut Mod) -> i32;
    pub fn openmpt_module_get_num_samples(m: *mut Mod) -> i32;
    pub fn openmpt_module_get_num_subsongs(m: *mut Mod) -> i32;
    pub fn openmpt_module_get_instrument_name(m: *mut Mod, i: i32) -> *const c_char;
    pub fn openmpt_module_get_sample_name(m: *mut Mod, i: i32) -> *const c_char;
    pub fn openmpt_module_get_order_pattern(m: *mut Mod, order: i32) -> i32;
    pub fn openmpt_module_get_pattern_num_rows(m: *mut Mod, pattern: i32) -> i32;
    pub fn openmpt_module_get_pattern_row_channel_command(
        m: *mut Mod,
        pattern: i32,
        row: i32,
        channel: i32,
        command: c_int,
    ) -> u8;
    pub fn openmpt_module_format_pattern_row_channel(
        m: *mut Mod,
        pattern: i32,
        row: i32,
        channel: i32,
        width: usize,
        pad: c_int,
    ) -> *const c_char;
}
