# CraftShelf 演进路线图（Roadmap）

Phase 0 至 Phase 4 的勾选项记录已合入的开发与验证工作。阶段版本号表示原计划里程碑，仓库版本仍为 `v0.5.0`。正式发布以 Git 标签和发布页为准。

## 待审批的外部依赖

- [ ] **Microsoft OAuth（Azure / Minecraft 正版登录）** 外部审核中。设备码登录、令牌保护和编译开关已就绪。获批后按[配置说明](docs/configuration.md)设置 `CRAFTSHELF_MS_CLIENT_ID` 与 `CRAFTSHELF_MS_AUTH_ENABLED=true`。
- [ ] **SignPath Foundation 开源代码签名** 上次申请未获批准，待满足条件后重新申请。CI 已接入签名上传、回拉与有效性校验。当前 Windows 发行包无 Authenticode 签名，发布页提供 `SHA256SUMS.txt`，应用内更新使用 Ed25519 签名清单。详见[签名政策](docs/code-signing-policy.md)。

## 已集成的阶段成果

### Phase 0 — `v0.5.x`：安全加固、核心缺陷修复、CI 门禁与文档对齐
- **更新器与供应链安全**：
  - [x] Ed25519 验签后强制校验 `manifest.channel` 与请求通道（`stable` / `ci`）严格一致，并拒绝 Stable 通道上的 `ci-latest` 清单。
  - [x] Forge / NeoForge 安装器下载源域名白名单校验、ZIP 结构与 `mainClass`/`libraries`/清单完整性校验，以及 `verified_cached` 可选严格哈希校验模式。
- **启动器与整合包可靠性**：
  - [x] `RunningGameRegistry` 记录用户主动停止意图，手动 `stop()` 退出不再误判为崩溃。
  - [x] Windows 长命令行 `@argfile` 在进程退出或延迟兜底后经所属句柄尽力覆写并删除；每次启动时仅对经 `symlink_metadata()` 校验为普通文件的过期残留执行 `remove_file` 回收（不对未知历史文件按路径重新打开覆写）。
  - [x] 修正 `.mrpack` 在线导出硬编码 `client = "required", server = "required"` 的问题，按 Modrinth 项目 `client_side` / `server_side` 映射并默认回退 `"optional"`。
- **CI、测试与文档**：
  - [x] `publish` 按标签隔离并发组，`publish-ci` 串行化并发控制（`cancel-in-progress: false`）并先传二进制再更新清单，降低半更新与错配窗口（GitHub Release API 非跨文件事务原子）；增强 SignPath 签名状态校验；接入前端 `npm test` 门禁。
  - [x] 同步中英文 README、路线图与版本一致性检查。

### Phase 1 — `v0.6.0`：资源市场、任务控制与模组更新

- [x] 在 Modrinth 与 CurseForge 市场统一检索模组、整合包、光影包、材质包与数据包，支持链接导入、批量安装与依赖解析。
- [x] 展示安装进度与日志，支持取消任务、清理临时文件和终止安装子进程。
- [x] 通过 Modrinth SHA-512 与 CurseForge 文件指纹检查模组更新，支持更新前创建预设快照、查看差异和回滚。
- [x] 为链接解析、整合包安装结果、迁移写入限制和更新状态补充前端回归测试。

### Phase 2 — `v0.7.0`：版本实例工作台与智能崩溃诊断

- [x] 集中管理实例的光影、材质、数据包、模组配置与截图，支持配置文件备份。
- [x] 支持世界存档 ZIP 备份、历史记录和还原，游戏运行期间限制破坏性操作。
- [x] 在本地分析崩溃报告、JVM 错误、游戏日志与预设问题，识别 Java 版本、内存、依赖和 Mixin 冲突，展示证据、建议与脱敏报告。

### Phase 3 — `v0.8.0`：外置登录、性能与整合包升级

- [x] 接入 Yggdrasil / Authlib-Injector，支持服务器发现、角色选择、令牌校验与刷新。迁移数据目录后，重启前拦截外置账号启动。
- [x] 为模组库和预设实现虚拟列表、网格及键盘导航。下载调度器内核支持并发控制、限速、断点续传、校验和失败重试。
- [x] 比较安装基线、本地实例和上游整合包，预览增量变更，保留本地修改并处理配置冲突，升级前自动创建预设快照。

### Phase 4 — `v0.9.0 ~ v1.0.0`：分享、本地化、跨平台与集成验证

- [x] 支持服务端模组子集导出，排除已知仅客户端模组并提示复核未知项。
- [x] 接入简体中文、英语与跟随系统选项，对两份词典的键集合和插值变量执行一致性测试。
- [x] 适配 Windows DPAPI、macOS 钥匙串与 Linux Secret Service，支持 Windows 和 Linux 的 `.mrpack` 文件关联。macOS 通过应用内导入整合包。
- [x] 建立 [Windows 发布工作流](.github/workflows/windows.yml)与 [macOS / Linux 构建验证矩阵](.github/workflows/cross-platform.yml)，覆盖版本检查、前端构建、Clippy 与回归测试。
- [x] 联合验证账号与数据库迁移、更新清单、深链、解压路径、凭证保护和便携版更新逻辑，更新[中文说明](README.md)和[英文说明](README_EN.md)。

原规划中的独立安全审计、依赖漏洞扫描、破坏性接口冻结与长期稳定版发布需以相应审计记录和正式发布材料为准。此处仅记录本次集成可核对的成果。
