//! 移动端没有全局快捷键。

use std::sync::Mutex;
use tauri::AppHandle;

#[derive(Default)]
pub struct Bindings(pub Mutex<Vec<()>>);

pub fn register_all(_app: &AppHandle) -> Vec<String> {
    vec![]
}
