#![windows_subsystem = "windows"]
#![allow(dead_code)]
#[cfg(not(target_feature = "crt-static"))]
compile_error!("Build from Suite directory for static CRT");
include!("viewer_program.rs");
