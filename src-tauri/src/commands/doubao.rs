//! 豆包 watcher 状态查询(供前端看板展示)。

use tauri::State;

use crate::doubao_watcher::{self, WatcherInfo};
use crate::DoubaoWatcherState;

#[tauri::command]
pub fn doubao_status(state: State<'_, DoubaoWatcherState>) -> Result<WatcherInfo, String> {
    Ok(doubao_watcher::info(
        state.start_error.is_none(),
        state.start_error.as_deref(),
    ))
}
