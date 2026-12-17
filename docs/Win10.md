# Win10 · 本地外观分支

基线：Lemxy/WinRust v0.8.4（0224b4990912e47ee91ba6f07fdad45e760eccb4）。
仅在选择 `win10` 时使用本分支的布局。试用入口通过 WinRust 原有的进程环境变量
`WINRUST_STYLE=win10` 选择外观，不需要改 ProgramData 下的全局主题、自启、文件关联或系统 Shell。

## 使用

在同级输出目录中保留原版 `WinRust-0.8.4-trial`，用于切回原版和失败回退。

- `Use-Win10.cmd`：由 Windows 或当前 WinRust 试用版切入 Win10 外观。
- `Use-WinRust.cmd`：切回上游 0.8.4 试用版。
- `Restore-Windows.cmd`：结束本地试用，回到原生 Windows，不启用 Cairo。
- `powershell -NoProfile -File .\Switch.ps1 Status`：只读校验两套文件、查看活动窗口状态。

快捷方式和应用来自实际菜单目录及 AppsFolder。右键列表或磁贴可添加到开始菜单、取消固定。
未固定时，右侧按目录顺序展示可用应用，首次固定后改为固定项。右侧最多三列、18 个，
超出的固定项仍能从左侧列表选择。支持输入搜索和系统 ICU 可用时的中文拼音/首字母。
预览图使用隔离测试数据，发布版不包含示例应用。

此版本是 WinRust 的原生绘制外观，并非 Win10 Shell。搜索结果、日历、网络及音量面板沿用
WinRust 的功能与内容，切换为方角深色。磁贴不导入 Windows 开始菜单布局，也不显示动态内容。
试用入口为覆盖模式，保留 Explorer，不启动安装器。

## 复现

使用 MSVC Rust，加载仓库的 Cargo.lock。在仓库根目录执行：

```powershell
cargo build --release --locked -p topbar -p rust-explorer
cargo clippy --locked -p topbar -p rust-explorer --all-targets -- -D warnings
$env:WINRUST_STYLE='win10'
$env:WIN10_PREVIEW_DIR=(Resolve-Path .).Path
cargo run --locked -p topbar --features theme-preview -- --render-theme
```

最后一条仅离屏绘制 Taskbar.png 和 Start.png，不启动任务栏。重新编译后需要在本地试用入口
同步新文件与对应的 SHA-256。保留官方 rs-shell 和 reshell。

## 来源

- [WinRust](https://github.com/Lemxy/WinRust/tree/v0.8.4)：MIT 或 Apache-2.0。
- [RexxColder 的 start10.rs](https://github.com/RexxColder/WinRust/blob/ca8c0a9677cbdef419f439c18b018acbf872bca5/plugins/topbar/src/start10.rs)
  （[PR #164](https://github.com/Lemxy/WinRust/pull/164)）：保留布局算法和尺寸，适配 0.8.4 的事件、图标和索引。
- 本地 NativeShell/bar.h 和 catalog.h：沿用任务栏比例、状态线和 ICU 拼音索引方案。
