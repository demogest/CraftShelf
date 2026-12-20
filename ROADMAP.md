# CraftShelf 演进路线图（Roadmap）

> 本路线图经审核定稿，作为后续版本分阶段开发与发布的执行依据。所有版本均坚持**本地优先、零遥测、安全可验证**的核心原则，并采用**独立 Git Worktree 开发 → 审核 → 合并 → 统一签名提交并推送发布**的工程流程。

## 外部审批并行轨道（不阻塞研发推进）

以下两项依赖外部组织审批，与研发阶段并行推进；审批通过后按既有预留配置切换启用：

| 并行项 | 当前状态 | 接入方式 |
|---|---|---|
| **Microsoft OAuth（Azure / Minecraft 正版登录）审批** | 外部审核中 | 代码侧已完成编译开关与 DPAPI 令牌加密存储；审批通过后仅需配置 `CRAFTSHELF_MS_CLIENT_ID` 与 `CRAFTSHELF_MS_AUTH_ENABLED=true`。 |
| **SignPath Foundation 开源代码签名** | 等待项目知名度提升后重新申请 | CI 已预留签名上传、回拉与 `Status -eq 'Valid'` 强校验逻辑；启用前继续依靠 GitHub Actions 公开构建、`SHA256SUMS.txt` 与 Ed25519 签名更新清单保证完整性。 |

---

## 阶段规划

### Phase 0 — `v0.5.x`：安全加固、核心缺陷修复、CI 门禁与文档对齐
- **更新器与供应链安全**：
  - Ed25519 验签后强制校验 `manifest.channel` 与请求通道（`stable` / `ci`）严格一致，并拒绝 Stable 通道上的 `ci-latest` 清单。
  - Forge / NeoForge 安装器下载源域名白名单校验、ZIP 结构与 `mainClass`/`libraries`/清单完整性校验，以及 `verified_cached` 可选严格哈希校验模式。
- **启动器与整合包可靠性**：
  - `RunningGameRegistry` 记录用户主动停止意图，手动 `stop()` 退出不再误判为崩溃。
  - Windows 长命令行 `@argfile` 在进程退出或延迟兜底后经所属句柄尽力覆写并删除；每次启动时仅对经 `symlink_metadata()` 校验为普通文件的过期残留执行 `remove_file` 回收（不对未知历史文件按路径重新打开覆写）。
  - 修正 `.mrpack` 在线导出硬编码 `client = "required", server = "required"` 的问题，按 Modrinth 项目 `client_side` / `server_side` 映射并默认回退 `"optional"`。
- **CI、测试与文档**：
  - `publish` 按标签隔离并发组，`publish-ci` 串行化并发控制（`cancel-in-progress: false`）并先传二进制再更新清单，降低半更新与错配窗口（GitHub Release API 非跨文件事务原子）；增强 SignPath 签名状态校验；预留前端 `npm test` 门禁。
  - 刷新 `README.md` / `README_EN.md` 至 `v0.5.0` 真实能力并落地 `ROADMAP.md`。

### Phase 1 — `v0.6.0`：启动体验、诊断可观测性与质量基建
- 完善前端自动化测试覆盖（核心 store、导入导出与链接解析流程）。
- 增强游戏崩溃日志分析与常见错误提示（Java 版本不兼容、内存溢出、缺失依赖、Mixin 冲突高亮）。
- 优化启动前预检体验、任务队列状态持久化与异常恢复提示。
- 持续打磨 `cargo fmt` / `clippy` 零告警门禁与关键模块回归测试。

### Phase 2 — `v0.7.0`：多实例管理与内容生态扩展
- 强化版本/实例级独立配置（光影包、材质包、存档与数据包的一站式管理视图）。
- 支持预设与实例之间的差异对比、快照回滚与更细粒度的批量操作。
- 优化大型整合包（300+ 模组）的并发下载重试策略、限速/断点续传与磁盘占用分析。

### Phase 3 — `v0.8.0`：协作分享与跨平台能力预研
- 拓展整合包更新比对能力（识别上游 `.mrpack` / CurseForge 新版本与模组增量变更）。
- 增强本地化与无障碍键盘操作覆盖，完善长列表虚拟滚动与内存占用优化。
- 评估并推进 macOS / Linux 基础构建与路径/协议适配预研（在保持 Windows 一流体验前提下解耦平台层）。

### Phase 4 — `v0.9.0 ~ v1.0.0`：稳定版收敛与正式发布
- 完成全链路安全审计（更新器、深链协议、解压防穿越、凭证存储、依赖漏洞扫描）。
- 收敛 IPC 接口契约、数据库迁移兼容测试与便携版/安装版升级回归测试。
- 冻结 Breaking Changes，产出完整用户手册与故障排查指南，达成 `v1.0.0` 长期稳定版标准。
