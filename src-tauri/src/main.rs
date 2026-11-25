// 发布版在 Windows 上是图形程序，不带黑色的控制台窗口
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() { auraclash_lib::run() }
