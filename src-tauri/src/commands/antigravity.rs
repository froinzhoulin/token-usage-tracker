//! Antigravity watcher 状态查询(供前端看板展示)。

use tauri::State;

use crate::antigravity_watcher::{self, WatcherInfo};
use crate::AntigravityWatcherState;

#[tauri::command]
pub fn antigravity_status(state: State<'_, AntigravityWatcherState>) -> Result<WatcherInfo, String> {
    Ok(antigravity_watcher::info(
        state.start_error.is_none(),
        state.start_error.as_deref(),
    ))
}
