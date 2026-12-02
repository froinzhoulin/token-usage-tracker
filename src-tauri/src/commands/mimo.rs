//! MiMo Code watcher 状态查询(供前端看板展示)。

use tauri::State;

use crate::mimo_watcher::{self, WatcherInfo};
use crate::MimoWatcherState;

#[tauri::command]
pub fn mimo_status(state: State<'_, MimoWatcherState>) -> Result<WatcherInfo, String> {
    Ok(mimo_watcher::info(
        state.start_error.is_none(),
        state.start_error.as_deref(),
    ))
}
