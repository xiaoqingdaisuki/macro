# 老情按键

一款基于 Rust 编写的 Windows x64 键鼠连发和宏录制工具。单个 EXE 即可运行，无需安装任何驱动或注入 DLL。

## 快速上手

1. 双击运行，选择一个方案。点击「添加按键」，按下要连发的键，例如 A，并确认已勾选。
2. 切到目标窗口，按 **F3** 启用。默认使用开关模式，按一次 A 开始连发，再按一次 A 停止。长按模式下，松开就停。
3. 按 **F4** 停止全部连发并停用。可点击右侧的「启用」「停止」键名重新绑定。紧急停用快捷键为 **Ctrl + Alt + F12**。

## 功能

- **独立连发**　支持键盘、鼠标左键、中键、右键及两个侧键。只连发实际触发的键，多个键可同时执行或按列表顺序轮流执行。
- **四套方案**　仅当前方案生效。默认同时执行，间隔 5 ms，可点击数字修改为 1–60000 ms。切换前台窗口会停止当前连发。
- **录制宏命令**　点击「录制宏命令」，在工具窗口内操作。结束录制后可编辑按键和间隔，绑定独立快捷键，再点击「确定」保存。单次最多录制 60 秒或 1024 个事件。

配置保存在 `%LOCALAPPDATA%\macro\settings.json`。

## 技术栈

- Rust 2024、Cargo
- `windows-sys` 调用 Win32 和 GDI 绘制界面，使用低级键鼠钩子、可等待计时器和 `SendInput` 处理输入与回放
- Serde 和 `serde_json` 读写本地配置

## Code signing policy

本项目的 Windows 发布包使用 GitHub Actions 构建；SignPath Foundation 审核通过并完成仓库配置后，签名请求由 SignPath.io 执行。

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/)。

- Committers and reviewers：仓库维护者及经仓库权限授予的贡献者。
- Approvers：仓库所有者，仅批准由本仓库源代码构建的发布包。
- Privacy policy：本程序不会向用户指定以外的网络系统传输信息。
