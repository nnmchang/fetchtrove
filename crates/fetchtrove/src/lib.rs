//! `fetchtrove` バイナリ本体が使う、
//! プラグイン(wasm)のロード/HTTP取得/ダウンロード実行/cbz書き出しの共通ロジック。

pub mod append;
pub mod cbz;
pub mod concurrency;
pub mod debrid;
pub mod download;
pub mod folder_template;
pub mod folder_use;
pub mod http;
pub mod import;
pub mod legacy_env;
pub mod library;
pub mod model;
pub mod page_edit;
pub mod pdf;
pub mod plugin_manager;
pub mod plugin_source;
pub mod progress;
pub mod reporter;
pub mod series;
pub mod staging;
pub mod tools;
pub mod trash;
pub mod user_folder;
pub mod webshare;
pub mod ytdlp;
