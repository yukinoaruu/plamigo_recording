#[cfg(target_os = "macos")]
pub mod macos_sck {
    use std::os::raw::c_void;

    pub type SCKAudioCallback = extern "C" fn(ptr: *const f32, count: i32);

    unsafe extern "C" {
        pub fn sck_has_permission() -> bool;
        pub fn sck_request_permission() -> bool;
        pub fn sck_start_audio_capture(callback: SCKAudioCallback) -> *mut c_void;
        pub fn sck_stop_audio_capture(handle: *mut c_void);
    }
}
