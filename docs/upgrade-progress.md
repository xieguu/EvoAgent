# 0.11.0 验证记录

上游基线为 main 上的 be14065559a6cf57e23bd5801b9f954f79c66597（0.10.0）。开发和测试使用隔离的临时项目与数据目录。除列出的两个最小实测外，集成测试使用本地服务、临时 Git 仓库或模拟成员。

## 功能与证据

| 范围 | 关键实现 | 验证结果 |
| --- | --- | --- |
| 任务计划 | src/studio.rs、src/studio/plan.rs、web/studio.js | 验证了编辑保存、过期版本、重复提交、环路、未知成员、启动前撤权和同一成员的多阶段任务。 |
| 执行与验收 | src/studio/execution.rs、src/integration.rs、src/verification.rs | 两个写入节点真实并行，复核者能读到双方的修改。用 Git 验证补丁可应用。冲突、测试失败、测试改动候选都会停止交付。 |
| 返工与恢复 | src/engine.rs、src/model.rs | 指定成员收到失败证据后重做。无关分支不重复执行。强制中断后需手动重试，原交付快照跨重启保持一致。 |
| 离线体验 | src/simulator.rs、src/demo_timer.html | 用自身子进程模拟三种命令行消息协议。浏览器下载含自选标题的 37 分钟计时器并实测启动、暂停、重置与主题。 |
| 仅 curl 的编辑任务 | src/api_tools.rs、tests/studio-api.cjs | 本机模型服务给出文件动作，验证独立授权、工作树内落盘、补丁导出以及运行中撤权。 |
| 图片生成 | src/images.rs、web/images.js | 测试模拟图、单次确认、密钥隔离、Base64、同源地址、拒绝重定向、防重复、历史和下载。 |
| 旧版能力 | src/prompts.rs、src/room.rs、web/app.js | 回归了统筹派单、顺序与并行、讨论与追问、旧会话、画布、计费、定时投递、停止和重启。 |

## 可复验的命令

- 在 Linux 原生环境运行 cargo test --locked --offline，45 项通过。cargo clippy --all-targets --locked --offline -- -D warnings 通过。
- 使用新编译的本机程序，串行运行 tests/studio.cjs、studio-api.cjs、images.cjs、protocols.cjs、workflow.cjs、canvas.cjs、shared-room.cjs 和 room09.cjs。PowerShell 7 版本的 tests/smoke.ps1 传入同一原生程序，覆盖 parallel.cjs 和 methods.cjs。每个脚本的执行方式见[开发者验证](guide.md#开发者验证)。
- 使用 Python Playwright 和 Chromium 运行 tests/browser.py，检查首开、保存计划、刷新、返工、下载、离线计时器、图片预览与下载、API 预设、明暗切换、窄屏和旧导航。
- 采用 Rust 1.100.1 和 MinGW-w64，执行 cargo build --release --locked --offline --target x86_64-pc-windows-gnu。去除调试符号，检查 x64 PE 格式及导入表，未发现需随包另装的 MinGW 动态库。没有在 Windows 实机运行，不将交叉编译计为 Windows 端到端测试。

## 真实服务抽查

- 文本请求用 Chat Completions 协议调用 gpt-6-luna 一次，HTTP 200，返回 EVO_OK。没有发送用户的项目源码。此检查只确认一次文本请求成功。
- 图片模块向 gpt-image-2.6 提交一次生成请求，成功取回并解码 1672 × 941 PNG。验证的是单张静态图片。未测试视频或多张并发。
- 没有登录或调用真实的 Codex、Claude、agy 账户。三个协议使用本地替身验证，真实厂商版本兼容性仍需结合用户本机工具确认。

## 边界与后续

本次实现了任务中心的编排、集成、验收、返工、下载和单图生成。计划采用本地模板。未实现自由增删任务节点、无人值守地按费用自动扩编团队、自动推送、市场或任意媒体管线。真实项目的工具和测试受本机环境影响，建议先在副本上试运行。保留工作树便于人工复核，长期运行时需要自行管理磁盘空间。

## 旧数据与构建文件

用 0.10.0 程序新建临时项目，保存成员改名、核心记忆、暂停状态和夜间时段。随后用 0.11.0 打开同一个数据目录并再次重启。对比了配置原文、成员、记忆、时段、事件、任务和工作流，均与测试前一致。此项只覆盖临时测试数据，升级自己的项目时仍请先备份。

Windows 程序的 SHA-256 为 6ffe81ac506bc6f9523e7a6d9595f76f75febf0c9af403c6a18ea5769dca7f75。原版本校验清单保存在 docs/SHA256SUMS-0.10.0.txt。请使用根目录的 SHA256SUMS.txt 检查本次发行包。
