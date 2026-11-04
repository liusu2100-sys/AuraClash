//! Android / iOS 没有系统托盘。这些函数只为了让桌面命令在移动端也能编译。

use tauri::AppHandle;

pub fn show_main(app: &AppHandle) {
    crate::window::show(app);
}

pub fn create(_app: &AppHandle) -> tauri::Result<()> {
    Ok(())
}

pub fn refresh(_app: &AppHandle) {}

pub fn urlencode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}
