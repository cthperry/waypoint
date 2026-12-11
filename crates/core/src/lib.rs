//! Perry檔案總管的核心邏輯。不依賴介面框架，所有檔案系統操作都在這裡完成並有測試。

pub mod archive;
pub mod clipboard;
pub mod compare;
pub mod create;
pub mod delete;
pub mod drives;
pub mod hash;
pub mod listing;
pub mod locks;
pub mod natural;
pub mod paths;
pub mod places;
pub mod preview;
pub mod rename;
pub mod search;
pub mod session;
pub mod transfer;
pub mod undo;
