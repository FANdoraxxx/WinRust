# Win10 · 本地外观分支

基线：Lemxy/WinRust v0.8.4（0224b4990912e47ee91ba6f07fdad45e760eccb4）。
仅在选择 `win10` 时使用本分支的布局。试用入口通过 WinRust 原有的进程环境变量
`WINRUST_STYLE=win10` 选择外观，不需要改 ProgramData 下的全局主题、自启、文件关联或系统 Shell。

## 使用

在同级输出目录中保留原版 `WinRust-0.8.4-trial`，用于切回原版和失败回退。

- `Use-Standalone.cmd`：仅本次会话退出 Explorer 桌面，进入 Win10 外观独立模式。请先完成文件操作并关掉 Explorer 文件夹；不要用管理员权限启动。
- `Use-Win10.cmd`：Win10 外观覆盖模式（保留 Explorer）。
- `Use-WinRust.cmd`：切回上游 0.8.4 覆盖试用版。
- `Restore-Windows.cmd`：结束本地试用，回到原生 Windows，不启用 Cairo。
- `powershell -NoProfile -File .\Switch.ps1 Status`：只读校验文件和窗口状态。独立模式应为 `Standalone: True`，`BarOK` 和 `DesktopOK` 均为 True。ShellOK 仅指原生 Windows Shell，独立时 ShellPID 可为任务栏或桌面进程，也可能是 0。

快捷方式和应用来自实际菜单目录及 AppsFolder。右键列表或磁贴可添加到开始菜单、取消固定。
未固定时，右侧按目录顺序展示可用应用，首次固定后改为固定项。右侧最多三列、18 个，
超出的固定项仍能从左侧列表选择。支持输入搜索和系统 ICU 可用时的中文拼音/首字母。
预览图使用隔离测试数据，发布版不包含示例应用。

此版本是 WinRust 的原生绘制外观，并非 Win10 Shell。搜索结果、日历、网络及音量面板沿用
WinRust 的功能与内容，切换为方角深色。磁贴不导入 Windows 开始菜单布局，也不显示动态内容。
独立版由 standalone 目录内的 rs-shell 监护 topbar 和 rust-explorer 桌面，不重放登录程序，
不改登录 Shell 或自启。关闭任务栏或运行恢复入口会将桌面交还给 Windows。子进程退出时尝试重启，
短时间内反复失败则请求 Windows 接管。不会强停搜索或开始菜单等系统进程。
独立模式下，Win+I、开始菜单齿轮、应用列表中的“设置”、Win+X 及桌面右键的显示设置和个性化
使用同目录的 `rust-settings.exe`，不启动 Explorer。首次打开显示页；再次按 Win+I 唤回已有窗口，
从具体设置入口打开则切换到相应页。关闭后设置窗口进程退出，监护程序不会重启它。
这是 WinRust 的内置设置，不是微软原版。包含显示、声音、电源和存储、网络、蓝牙、应用、
Windows 更新、个性化、右键菜单、关于。默认应用、系统通知等原生专属页未实现。
不注册或接管系统协议，其他软件直接调用的 ms-settings: 和依赖系统 Shell 的应用仍可能不可用。
截图快捷键由任务栏内置轻量裁剪器接管：Win+Shift+S 显示 Win10 风格的暗色全屏遮罩和顶部工具栏，
支持矩形、自由线、窗口、全屏图标；PrtSc 直接截取整个虚拟桌面。截图只在按键期间启动，结果复制到剪贴板并保存到图片\屏幕截图。
恢复入口异常时可从任务管理器运行本目录 Restore-Windows.cmd；若无任何桌面进程，可运行 explorer.exe。

## 复现

使用 MSVC Rust，加载仓库的 Cargo.lock。在仓库根目录执行：

```powershell
cargo build --release --locked -p rs-shell -p topbar -p rust-explorer -p rust-settings
cargo clippy --locked -p rs-shell -p topbar -p rust-explorer -p rust-settings -p winrust-common --all-targets -- -D warnings
$env:WINRUST_STYLE='win10'
$env:WIN10_PREVIEW_DIR=(Resolve-Path .).Path
cargo run --locked -p topbar --features theme-preview -- --render-theme
```

最后一条仅离屏绘制 Taskbar.png 和 Start.png，不启动任务栏。重新编译后需要在本地试用入口
同步新文件与对应的 SHA-256。覆盖版保留官方 rs-shell 和 reshell，独立版使用本分支编译的四个程序。

## 来源

- [WinRust](https://github.com/Lemxy/WinRust/tree/v0.8.4)：MIT 或 Apache-2.0。
- [RexxColder 的 start10.rs](https://github.com/RexxColder/WinRust/blob/ca8c0a9677cbdef419f439c18b018acbf872bca5/plugins/topbar/src/start10.rs)
  （[PR #164](https://github.com/Lemxy/WinRust/pull/164)）：保留布局算法和尺寸，适配 0.8.4 的事件、图标和索引。
- 本地 NativeShell/bar.h 和 catalog.h：沿用任务栏比例、状态线和 ICU 拼音索引方案。
