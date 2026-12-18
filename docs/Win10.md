# Win10 · 本地外观分支

基线：Lemxy/WinRust v0.8.4（0224b4990912e47ee91ba6f07fdad45e760eccb4）。
仅在选择 `win10` 时使用本分支的布局。试用入口通过 WinRust 原有的进程环境变量
`WINRUST_STYLE=win10` 选择外观，不需要改 ProgramData 下的全局主题、自启、文件关联或系统 Shell。

## 使用

独立版已包含完整运行文件，无需下载上游安装器。只有切换到上游覆盖试用版时，才需要在同级目录保留 `WinRust-0.8.4-trial`。

- `Use-Standalone.cmd`：仅本次会话退出 Explorer 桌面，进入 Win10 外观独立模式。请先完成文件操作并关掉 Explorer 文件夹；不要用管理员权限启动。
- `Use-Win10.cmd`：Win10 外观覆盖模式（保留 Explorer）。
- `Use-WinRust.cmd`：切回上游 0.8.4 覆盖试用版。
- `Restore-Windows.cmd`：结束本地试用，回到原生 Windows，不启用 Cairo。

## 独立模式：快捷键

- 播放/暂停、上一首、下一首和停止通过 Windows 媒体会话发送。长按只触发一次；能否切歌取决于播放器是否提供对应操作。
- 独立桌面启动时检查 Windows 媒体服务。仅当系统报告服务未注册时，才启动同目录的 `WinRustMedia.exe`，让播放器在开始播放时就能注册。它在隔离进程中加载本机微软签名的系统组件，不启动 Explorer、不写注册表，随桌面退出。该兼容路径使用非公开系统接口，仅支持本地 Windows 10 x64 客户端 19041–19045，检查不通过不加载。覆盖模式不接管。

- 单按左或右 Win 松开时切换开始菜单，Win+S 打开搜索。Win+Shift+S 优先于搜索，长按 S 不会重复打开截图层。任务栏设置中关闭截图接管后会同时注销备用系统热键。
- 本版按键状态按左右修饰键分别维护，不记录输入内容。开始菜单不再依赖合成 Win 松键事件。系统安全桌面和高权限程序仍可能限制快捷键。

## 独立模式：文件管理器、搜索和壁纸

- Win+I → 个性化 → 文件管理器 · Win+E。选择正在运行的 Arke 或浏览到本机的 arke.exe；选 Rust Explorer 即可还原。Win+E、此电脑、桌面目录、指向文件夹的快捷方式和“打开所在位置”遵循此设置。Arke 打开所在文件夹，不保证高亮指定文件。回收站、压缩包内部和系统虚拟位置仍走原先专用入口。不会替换系统文件关联，Arke 缺失或启动失败会回落。桌面图标仍由 rust-explorer --desktop 绘制。
- 搜索首页：最近启动（默认）、自定义、按名称。右键搜索结果或首页应用加入自定义列表，右键列表条目可置顶、上移、下移和移除。输入关键词时仍按匹配度搜索，Esc 清空关键词。仅记录从本桌面、开始菜单、搜索和任务栏主动发起的应用启动，不轮询进程或读取系统使用记录。最近列表上限 32 项，不足时按名称补齐。搜索首页和开始菜单固定项相互独立。
- 在 Explorer 不在运行且没有现成服务时，独立桌面临时提供 IDesktopWallpaper 静态壁纸服务，无需修改外部程序、系统 COM 注册表或启动额外进程。支持本地图片、分屏、位置和背景色；不实现幻灯片功能。会话结束时释放服务，程序应在会话重建后重新应用壁纸。

## 剪贴板和备用图片来源

- Win+V 支持文本、截图和常见 24/32 位 Windows 位图。点缩略图把原始位图放回剪贴板并向原窗口发送粘贴。共用 25 条、64 MiB 内存上限，超限淘汰最旧记录。不读取 Windows 的旧历史，不写入磁盘；退出任务栏会清空记录。
- 默认跟随系统壁纸。可选：在 `%LOCALAPPDATA%\rs-shell\wallpapers.txt` 中按行写入 `显示设备名|本地图片绝对路径`（UTF-8），为每块屏幕提供一张图。可用 PowerShell 的 `[System.Windows.Forms.Screen]::AllScreens` 查询 DeviceName。生成器覆写同名图片后，桌面异步重绘；写入未完成时保留上一帧。移除该配置恢复系统壁纸。配置不随软件分发。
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
Win+Shift+S 在按键时鼠标所在屏幕顶部居中显示工具栏。依次为矩形拖选、自由圈选（轮廓外填白）、
窗口（悬停高亮，点击截取画面中可见的窗口范围）、全屏（所有显示器）、关闭。
可用 Esc 或右键取消。图片不含工具栏，复制到剪贴板并保存至用户目录下的 Pictures\Screenshots。
PrtSc 默认直接截取整个虚拟桌面。
恢复入口异常时可从任务管理器运行本目录 Restore-Windows.cmd；若无任何桌面进程，可运行 explorer.exe。

## 复现

使用 MSVC Rust，加载仓库的 Cargo.lock。在仓库根目录执行：

```powershell
cargo build --release --locked -p rs-shell -p topbar -p rust-explorer -p rust-settings
# 独立媒体兼容组件：Windows 10 SDK、MSVC 头文件、clang++ / llvm-rc / lld-link
& .\plugins\topbar\media\build.ps1
cargo clippy --locked -p rs-shell -p topbar -p rust-explorer -p rust-settings -p winrust-common --all-targets -- -D warnings
$env:WINRUST_STYLE='win10'
$env:WIN10_PREVIEW_DIR=(Resolve-Path .).Path
cargo run --locked -p topbar --features theme-preview -- --render-theme
```

最后一条仅离屏绘制 Taskbar.png、Start.png 和 Search.png，不启动任务栏。重新编译后需要在本地试用入口
同步新文件与对应的 SHA-256。覆盖版保留官方 rs-shell 和 reshell，独立版另含按需运行的 WinRustMedia.exe。

## 来源

- [WinRust](https://github.com/Lemxy/WinRust/tree/v0.8.4)：MIT 或 Apache-2.0。
- [RexxColder 的 start10.rs](https://github.com/RexxColder/WinRust/blob/ca8c0a9677cbdef419f439c18b018acbf872bca5/plugins/topbar/src/start10.rs)
  （[PR #164](https://github.com/Lemxy/WinRust/pull/164)）：保留布局算法和尺寸，适配 0.8.4 的事件、图标和索引。
- 本地 NativeShell/bar.h 和 catalog.h：沿用任务栏比例、状态线和 ICU 拼音索引方案。
