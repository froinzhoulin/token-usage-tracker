# Token Usage Tracker 项目约定

## 构建与版本号管理

- **每次构建程序时自动更新版本号**：在本项目执行构建（如 `npm run build`、`npm run tauri build`）发布新产物前，先根据本次改动级别自动递增并同步版本号：
  - 修复问题或小优化：运行 `npm run version:patch`（例如 `1.1.0` -> `1.1.1`）
  - 新增功能或较大优化：运行 `npm run version:minor`（例如 `1.1.0` -> `1.2.0`）
  - 重大/破坏性升级：运行 `npm run version:major`（例如 `1.1.0` -> `2.0.0`）
- **同一轮构建只递增一次**：若本轮构建已递增过版本号，因排查编译错误而重试构建时无需重复递增。
- **统一通过脚本维护版本号**：不要手动逐个修改版本号，一律使用 [scripts/bump-version.mjs](scripts/bump-version.mjs) 自动同步 `package.json`、`package-lock.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json` 和 `README.md`；前端代码统一使用 Vite 注入的 `__APP_VERSION__`，禁止硬编码版本号。
