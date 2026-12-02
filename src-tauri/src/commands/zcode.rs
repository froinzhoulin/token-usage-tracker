//! ZCode watcher 状态查询(供前端看板展示)。

use tauri::State;

use crate::zcode_watcher::{self, WatcherInfo};
use crate::ZcodeWatcherState;

#[tauri::command]
pub fn zcode_status(state: State<'_, ZcodeWatcherState>) -> Result<WatcherInfo, String> {
    Ok(zcode_watcher::info(
        state.start_error.is_none(),
        state.start_error.as_deref(),
    ))
}
