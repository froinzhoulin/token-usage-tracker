//! Qoder / Trae / Cursor watcher 状态查询(供前端看板展示)。

use tauri::State;

use crate::ide_watchers::{self, IdeKind, WatcherInfo};
use crate::{CursorWatcherState, QoderWatcherState, TraeWatcherState};

#[tauri::command]
pub fn qoder_status(state: State<'_, QoderWatcherState>) -> Result<WatcherInfo, String> {
    Ok(ide_watchers::info(
        IdeKind::Qoder,
        state.start_error.is_none(),
        state.start_error.as_deref(),
    ))
}

#[tauri::command]
pub fn trae_status(state: State<'_, TraeWatcherState>) -> Result<WatcherInfo, String> {
    Ok(ide_watchers::info(
        IdeKind::Trae,
        state.start_error.is_none(),
        state.start_error.as_deref(),
    ))
}

#[tauri::command]
pub fn cursor_status(state: State<'_, CursorWatcherState>) -> Result<WatcherInfo, String> {
    Ok(ide_watchers::info(
        IdeKind::Cursor,
        state.start_error.is_none(),
        state.start_error.as_deref(),
    ))
}
