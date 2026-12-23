#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod app_updater;
pub mod binary_finder;
pub mod color_grade;
pub mod command_builder;
pub mod error;
pub mod models;
pub mod obs_ws;
pub mod parsers;
pub mod photo_stream;
pub mod platform;
pub mod process_controller;
pub mod scrcpy_downloader;
pub mod storage;
pub mod tauri_app;
pub mod window_mirror;
pub mod wireless_adb;
