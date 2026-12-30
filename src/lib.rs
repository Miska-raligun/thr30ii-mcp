//! THR30II 蓝牙调音台：蓝牙协议、音色逻辑、本机接口、MCP 服务、内置 AI 和窗口。

pub mod ai;
pub mod api;
pub mod app;
#[cfg(all(feature = "desktop", not(windows)))]
#[path = "ble_other.rs"]
pub mod ble;
#[cfg(all(feature = "desktop", windows))]
#[path = "ble_windows.rs"]
pub mod ble;
pub mod client;
pub mod control;
mod companion;
pub mod error;
pub mod guitar;
pub mod mcp;
pub mod patch;
pub mod preset;
pub mod score;
pub mod sim;
pub mod store;
pub mod symbols150;
pub mod sysex;
#[cfg(feature = "desktop")]
pub mod window;
pub mod update;
pub mod worker;
