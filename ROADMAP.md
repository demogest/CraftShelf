# CraftShelf 演进路线图（Roadmap）

> **当前基线**：**`v1.1.0`** 已打标发布（Phase 0–4 已归档，Phase 5 与 Phase 6 核心工程及 UI 已合入验证；`v1.1.0` 之后 `master` 已继续合入多镜像可达性路由、CI 并行化/ThinLTO 与持续安全扫描工作流）。下一阶段聚焦 **Phase 7（`v1.2.0`）**。
>
> **规划说明**：下文中的版本号代表目标里程碑，不构成发布日期承诺。各阶段以验收门禁和实际 Git 标签/发布页为准，允许根据安全性、稳定性与外部依赖情况调整交付顺序。

下一轮演进围绕三条产品主线展开——**可靠性、可恢复性、可移植性**，并将跨平台正式发行、完整国际化与供应链治理作为贯穿各版本的工程基线：

> 让玩家放心管理每一个 Minecraft 实例：下载可以继续，升级可以撤回，故障可以定位，数据可以迁移，环境可以重建。

---

## 一、平台支持现状矩阵

每个平台均按可验证的端到端交付标准独立分级，不因某一平台尚未满足正式发行条件而阻塞其余平台：

| 平台 | 当前等级 | 发行形态 | 当前边界说明 |
|---|---|---|---|
| **Windows x64** | **正式发行（Official）** | NSIS 安装包、Portable ZIP | 支持应用内 Ed25519 签名更新、DPAPI 凭证加密、协议接管与 `.mrpack` 关联；暂无 Authenticode 签名（详见[签名政策](docs/code-signing-policy.md)） |
| **Linux x64** | **预览构建（Preview）** | CI 产物（DEB、AppImage） | 已通过自动化构建与无头 Secret Service 测试；尚未合入正式 Release、原生 Java 自动安装与平台更新流程待补齐 |
| **macOS Apple Silicon** | **验证中（Verified Build）** | 当前仅编译与测试验证（`--no-bundle`） | 缺少 `icon.icns`、`RunEvent::Opened` 文件/协议打开接入、Apple Silicon Java 自动安装、Developer ID 签名与公证 |

---

## 二、外部依赖与发行前置条件

外部审批事项不阻塞无关功能版本的发布，但会严格限定对应能力的启用状态或平台支持等级：

| 事项 | 类别 | 当前状态 | 影响范围与启用路径 |
|---|---|---|---|
| **Microsoft OAuth（Azure / Minecraft 正版登录）** | 外部审批 | 审核中 | 设备码登录、令牌保护与编译开关已就绪；获批后按[配置说明](docs/configuration.md)在 Windows 与跨平台发布流水线统一配置 `CRAFTSHELF_MS_CLIENT_ID` 与 `CRAFTSHELF_MS_AUTH_ENABLED=true` |
| **SignPath Foundation 开源代码签名** | 外部审批 | 上次申请未获批准 | CI 已接入上传、回拉与 `Authenticode` 有效性校验，默认关闭；满足条件后重新申请。期间 Windows 发行包保持未签名并附 `SHA256SUMS.txt` 与 Ed25519 签名更新清单（详见[签名政策](docs/code-signing-policy.md)） |
| **Apple Developer ID 签名与公证** | 平台发行前置条件 | 尚未配置 | macOS 从「验证中 / 预览」毕业为「正式发行」的硬性前提 |

---

## 三、演进原则与明确 Non-Goals

### 坚持的原则
1. **玩家拥有自己的数据**：目录结构与核心清单可读、可备份、可迁移、可恢复，不绑定任何自营后端。
2. **把可靠性做成产品能力**：凡修改游戏环境的操作遵循「检查 → 预览 → 暂存 → 校验 → 提交 → 验证 → 恢复」闭环。
3. **尊重现有 Minecraft 生态**：兼容标准 `.minecraft` / 多启动器目录、Modrinth、CurseForge 与主流加载器，不强制锁定私有目录。
4. **轻量、原生、零遥测与离线可用**：坚持 Tauri + Rust + SQLite + CAS 技术栈，清晰披露所有功能性联网（含自动更新与内置镜像）并允许完全关闭。
5. **平台支持必须实测可验证**：仅完成安装、启动、更新与数据保留实测验证的发行形态才进入「正式发行」。

### 明确 Non-Goals（暂不投入）
- 不建设自营账号体系、云端社区、强制云同步或自建模组 CDN；
- 不引入常驻后台守护进程、内置资讯门户或广告推荐；
- 不演变为通用远程服务器运维面板（继续打磨服务端子集导出，但限于本地整合包工作流）；
- 不在接口冻结与权限沙箱成型前开放任意第三方代码插件市场；
- 不将崩溃诊断强绑定云端大模型，不替玩家做“无确认一键强行升级”；
- 不以 `v2.0` 名义推倒重写现有技术栈。

### 跨阶段工程约束
- 新增用户可见界面文本必须接入 `i18n`，不再引入新的硬编码语言文案或依赖中文文本判断状态；
- 新增破坏性操作必须在后端执行统一运行态校验并提供备份/恢复路径；
- 新增文件下载链路必须接入共享下载调度策略，同时保留各业务域来源白名单、格式与摘要校验；
- 凡涉及数据库或持久化格式变更，必须附带向前迁移与旧版 fixture 回归测试；
- 已启用的 CI 安全与质量门禁不得无说明降级，持续守住零遥测、离线可用与轻量资源占用基线。

---

## 四、下一代演进规划（Post-v1.0.0）

| 阶段 | 目标版本 | 主题 | 玩家可直接感知的核心价值 |
|---|---|---|---|
| **Phase 5** | `v1.0.x` | 稳定版收尾、数据保护与可信发布 | 消除误删、错平台下载与文档错位风险，补齐基础供应链门禁 |
| **Phase 6** | `v1.1.0` / `v1.1.x` | 统一下载、任务中心、镜像路由与安全扫描 | 大型整合包下载限速可控、可暂停/取消/续传，单文件失败无需重来，多镜像自动容灾 |
| **Phase 7** | `v1.2.0` | 实例健康检查、Mod 冲突检测、可恢复升级与 CAS 治理 | 启动前发现显式冲突与环境隐患，升级或崩溃可安全回退到最近可用状态，存档独立受保护 |
| **Phase 8** | `v1.3.0` | 跨平台正式发行与完整国际化 | Linux / macOS 按独立门禁毕业，全流程双语可用且交互经过实测验证 |
| **Phase 9** | `v2.0.0` | 可复现实例、确定性重建与升级分支 | 用版本化清单跨机重建与分享完整实例，支持不破坏原实例的大版本升级分支 |

---

### Phase 5 — `v1.0.x`：稳定版收尾、数据保护与可信发布

**目标**：让 `v1.0` 的文档承诺、平台行为、数据安全保护与 CI 供应链门禁完全对齐，优先发布维护版本 `v1.0.1`。

**核心交付**
- [x] 发布 `v1.0.0` 标签后的可靠性修复（加载器识别、跨平台路径、构建提交元数据、Maven 软版本范围、升级 `ed25519-dalek v3` 修复 `RUSTSEC-2026-0620`）。
- [x] 对齐中英文文档与元数据：更新 `README.md` / `README_EN.md` 过时版本示例与平台支持矩阵；补齐 `docs/code-signing-policy.md` 中三平台凭证加密、Yggdrasil / Authlib-Injector 与镜像联网披露；将原生窗口标题简化为语言无关的 `CraftShelf`。
- [x] 防护非 Windows 错配入口：在应用更新器与 Java 自动安装入口前置平台能力检查，非 Windows 平台在具备对应资产前仅展示明确的手动指引，禁止拉取 Windows 资产。
- [x] 统一后端破坏性操作保护：为 `delete_game_version`、`restore_preset_snapshot` 等操作补齐与世界恢复/整合包升级一致的后端运行实例检查与共享目录校验。
- [x] 消除自定义数据目录不可用时的静默回退：当移动盘或自定义路径缺失时展示显式恢复界面（重试 / 重新定位 / 明确回退默认目录），避免用户误以为模组库被清空。
- [x] 强化安装器与更新信任链：明确区分 Forge / NeoForge 安装器的官方摘要校验与结构校验状态，对第三方镜像优先要求可核实官方摘要或回退官方源；隔离正式发布签名作业并固定关键 GitHub Actions 提交哈希。
- [x] 补齐基础工程与供应链门禁：一次性修复 Rust 格式差异并将 `cargo fmt --check` 改为阻断门禁；接入 `cargo audit`、`npm audit` 与 SBOM（CycloneDX / SPDX）产物生成；新增 `SECURITY.md` 与密钥轮换/兼容策略说明。
- [x] 确定独立安全审计范围并记录于 `SECURITY.md`（获独立报告前不宣称审计完成）。

**发布门禁**
- [ ] Windows NSIS 安装版与便携版均完成自上一正式版原地升级回归（待实机手工回归确认）。
- [x] `fmt`、Clippy、前端构建/测试、Rust 单元测试与依赖扫描全部为阻断式 CI 检查（已在 `v1.0.2` Windows / Linux / macOS 三平台 CI 全绿通过）。
- [x] 非 Windows 平台在任何场景下均不会下载错误操作系统的安装包或 Java 运行时（已通过后端守卫、前端引导与平台矩阵测试验证）。

---

### Phase 6 — `v1.1.0` / `v1.1.x`：统一下载、任务中心、结构化错误与主干加固

**目标**：彻底打通已实现的下载调度器内核与多任务控制链路，让大型整合包、版本与模组更新可承受网络波动、镜像故障与主动中断；并在 `v1.1.0` 发布后补齐多镜像可达性路由与持续安全扫描门禁。

**核心交付**
- [x] 完善并接入共享下载调度器：在 `AppState` 维护全局 `DownloadScheduler`，补齐 SHA-1 / MD5 / 文件尺寸 / ZIP 校验支持、等待队列可取消性与退避期释放并发许可。
- [x] 全链路接入与设置项开放：将市场下载、整合包安装/升级、Mod 更新、MC 版本与启动资源补全、Java 与 Authlib-Injector 统一纳入全局并发上限、总带宽限速与代理策略（应用更新复用网络预算并保持独立 Ed25519 验签边界），并在设置页开放下载调度配置。
- [x] 统一任务中心与状态机：淘汰 `AppState` 分散的 7 个独立取消槽与前端单进度槽，推行强制 `taskId` 与 `queued → running → verifying → committing → completed / paused / cancelled / failed` 生命周期；明确不可取消的提交阶段，上线任务中心抽屉支持单任务取消、暂停/恢复、失败项单独重试及带过期清理的重启续传（严禁持久化令牌或敏感 URL 参数）。
- [x] 结构化错误契约与状态层拆解：将 `AppError` 升级为含稳定错误码、参数、可重试标记与脱敏详情的 `AppErrorDto`，彻底消除前端依赖 `"已取消"` 等中文字符串分支；率先从 `useAppStore.ts` 拆出 `useTaskStore` 任务与平台能力 store，并将 `download_scheduler.rs` 拆分为 8 个职责模块。
- [x] 清理历史重复 IPC（已移除旧版 `check_preset_updates` / `apply_preset_updates` v1 前后端封装），补充基于本地 HTTP fixture 的下载故障注入集成测试。
- [x] 多镜像可达性路由与下载链路修复（`v1.1.0` 后合入 `master`）：新增 `mirror_router.rs` 探测并按延迟/失败降级路由多镜像，修复 Java 镜像源与 Forge Mojmaps 绕过问题，提升国内与弱网环境下载可靠性。
- [x] 持续安全治理与 CI 提速（`v1.1.0` 后合入 `master`）：新增独立安全扫描工作流（[.github/workflows/security.yml](.github/workflows/security.yml)，覆盖 CodeQL SAST、npm/RustSec 审计、OSV-Scanner SARIF、PR Dependency Review 与 `zizmor`）与 `cargo-deny` 策略（[src-tauri/deny.toml](src-tauri/deny.toml)）；Release 切换 ThinLTO 并并行化三平台 CI 作业。

**发布门禁**
- [x] 多业务并发下载时全应用总并发与稳态带宽受配置约束，队列中取消任务无需等待阻塞项（已由 `download_scheduler::tests` 48 项测试验证）。
- [x] 断网重连、弱 ETag/内容变更、错误摘要、同目标并发下载与批量部分失败场景均通过本地 HTTP fixture 自动化验证，无效文件不进入 CAS 或正式目录。
- [x] 前端不再存在基于中文错误文本判断业务状态的逻辑。

---

### Phase 7 — `v1.2.0`：实例健康检查、Mod 冲突检测、可恢复升级与 CAS 治理

**目标**：让玩家在安装、启动、升级与清理前清晰掌握实例健康状态与模组冲突风险，在故障或异常中断后拥有可靠的一键恢复手段。

**核心交付**
- [x] 完整 Mod 冲突检测与启动前统一健康检查：已完成 `mod_parser`（v7 解析 Fabric `breaks` / `conflicts`、Quilt `breaks`、Forge / NeoForge `type = "incompatible"` / `discouraged`）、`marketplace`（Modrinth / CurseForge `incompatible` 关系解析，并在 `ProjectDetailModal` 与 `BatchInstallModal` 展示安装前与队列内不兼容提示）与 `analyzer` 显式冲突汇总，以及统一 `health_check` 引擎、`HealthCheckModal` 可预览安全修复计划、`repair_version_assets` 版本文件/客户端 JAR 修复与重装引导，以及 `SettingsModal` / `VersionsView` / `PresetHeader` 可选启动前健康检查拦截开关（尊重用户选择，不静默修改实例）。
- [x] 可恢复升级与故障定位闭环：已落地 `launch_history`（正常退出后记录实例最近一次成功启动的模组集合与配置摘要）、崩溃诊断自动关联最近变更与一键回退最近可用快照入口（`crash_analyzer` / `CrashReportModal`），以及整合包三方升级持久化磁盘崩溃恢复日志与按日志故障隔离的启动自动恢复（`modpack/upgrade.rs` + `lib.rs`）。
- [x] 独立存档保护与安全删版：已落地版本目录之外可配置的独立存档备份库（`WorldVaultModal` / `instance_assets`），删除版本默认提供「一键保留存档与备份至独立备份库」（`delete_game_version_safe`），并清晰区分预设快照、整合包回滚与世界存档备份语义。
- [x] CAS 健康体检与空间治理：已落地纯只读 CAS 完整性体检、损坏隔离与受影响预设反查、基于 `DownloadScheduler` 的可信源（Modrinth / CurseForge 白名单 + 精确 SHA-256 校验）重下载修复执行闭环、按预设可选的「复制隔离」模式（保留硬链接默认策略）、区分逻辑大小与真实磁盘释放空间的 GC 预览及删除失败重试队列（`cas_governance` / `commands/cas.rs` / `CasGovernanceModal` / `PresetFormModal`）。
- [x] SQLite 正式版本化迁移与核心模块拆分：已落地显式 Schema 版本控制（`PRAGMA user_version` + `schema_migrations`）、单版本事务迁移、升级前 `VACUUM INTO` + `integrity_check` 自动验证备份、高版本数据库防降级写入保护及 `v1.0.x` / `v1.1.x` 历史数据库 fixture 回归测试（`db/migrations.rs`）；已完成 `version_installer/`、`game_launcher/`、`marketplace/`、`db/queries/` 四个超大模块的职责拆分。

**可选增强**
- [x] 可选的交互式 Mod 冲突二分排查工作流：已落地 `mod_bisect` / `commands/bisect.rs` / `ModBisectModal`，基于 `<DataDir>/bisect_sessions/` 独立临时副本运行、自动计算显式依赖闭包、支持单罪魁与多模组交互冲突识别、步骤撤回与带自动快照的禁用操作，绝不改写原始实例。
- [x] 非 Mod 资产更新检测：已落地 `asset_updates` / `commands/asset_updates.rs` / `AssetUpdatesPanel`，覆盖光影包、材质包与世界/全局数据包（结合安装期来源记录与 Modrinth SHA-512 指纹反查），严禁自动覆盖未识别来源或本地已修改文件；世界数据包强制提供更新提示并在应用前自动创建世界存档备份。

**发布门禁**
- [ ] 显式冲突声明（Fabric / Quilt / Forge / NeoForge 清单与市场 `incompatible` 关系）与既有静态体检、Java/资产检查在启动前统一拦截并输出可预览修复计划（核心检测、批量冲突预检、版本文件修复与可选启动前拦截逻辑均已通过自动化单元测试，端到端桌面 GUI 交互待实机回归）。
- [x] 旧版 `v1.0.x` / `v1.1.x` 数据库升级后账号、预设、来源元数据、快照与整合包基线完整无损（已由 `db::migrations::tests` 15 表全量 fixture 回归测试验证）。
- [x] 断电/强杀模拟下，整合包升级与预设切换均可恢复至一致状态；运行中实例的破坏性操作在后端全部拦截（已由 `modpack::upgrade::tests`、`sync_engine::reliability_tests` 与 `versions::tests` 自动化验证）。
- [x] 损坏 CAS 对象可被识别、隔离并从可信源按精确 SHA-256 重下载修复，准确列出受影响预设，GC 严禁误删被快照或回滚记录引用的模组；独立存档备份在删除版本后可完整还原（已由 `cas_governance::tests` 与 `instance_assets::tests` 自动化验证）。

---

### Phase 8 — `v1.3.0`：跨平台正式发行与完整国际化

**目标**：将 Linux 与 macOS 从编译验证推进为按独立成熟度门禁可交付、可维护的发行形态，并完成全应用双语体验与交互测试闭环。

**核心交付**
- [ ] 扩展后端 `PlatformCapabilities` 动态能力探测契约（在 `v1.1.0` 已落地的静态平台能力矩阵基础上，补齐便携更新形态、Linux Secret Service 运行时可用性、macOS 协议与 `.mrpack` 关联就绪态的动态探测），界面按探测结果动态呈现。
- [ ] 跨平台核心运行时补齐：适配 Linux 与 macOS（Apple Silicon）的原生 Java 自动安装源、归档格式与权限校验；适配 macOS 原生窗口控制/全屏行为与 Linux WM 窗体兼容；完善 `TitleBar` 跨平台体验。
- [ ] 分平台正式发布流水线：
  - **Windows**：补齐便携版更新后新进程启动健康确认与失败自动回滚、Ed25519 公钥标识与轮换机制、镜像新鲜度校验。
  - **Linux**：将 DEB / AppImage 接入正式 Release 与校验清单，实测 XDG 协议与 `.mrpack` 关联、Secret Service 缺失检测与指引，区分 AppImage 受验证更新与包管理器手动更新指引。
  - **macOS**：补齐 `icon.icns` 与多分辨率图标、`.app`/`.dmg` 打包、`RunEvent::Opened` 与 URL Scheme / `.mrpack` 关联实测；在具备 Developer ID 签名与公证后晋升正式发行。
- [ ] 多平台签名更新清单（兼容旧版 Windows 客户端升级路径）与全平台构建产物校验/SBOM/来源证明；完成既定独立安全审计及高优先级问题复核。
- [ ] 全流程国际化闭环：完成剩余 32 个组件（当前已覆盖 27 / 59 个 `.tsx` 组件）、设置页、工作台、引导与后端 `AppErrorDto` / 进度事件的完整中英双语覆盖（含日期、数字、容量与复数格式），在 CI 中接入硬编码用户文案检测与 React 组件/Zustand 关键流程自动化测试。

**发布门禁**
- [ ] 每个宣布「正式发行」的平台均须实测通过完整闭环：`全新安装 → 首次启动 → 配置或安装 Java → 导入整合包 → 启动与关闭游戏 → 更新应用 → 验证原有数据完整`。
- [ ] 中英文切换覆盖核心流程且通过长文本布局、键盘导航与组件交互回归测试。

---

### Phase 9 — `v2.0.0`：可复现实例、确定性重建与升级分支

**目标**：充分发挥 CraftShelf 在 CAS 去重、来源追踪、快照、三方差异与依赖分析上的复利优势，让玩家从“管理一组模组”跃升为“确定性重建与长期演进整个 Minecraft 实例”。

**核心交付**
- [ ] 公开、版本化的本地优先**实例清单（Instance Manifest）**：声明 MC 版本、加载器精确版本、Java 要求、Mod 来源与内容摘要、客户端/服务端适用性、启用状态、配置覆盖摘要与受限手动项（默认严格排除账号凭证、机器绝对路径、私人存档与日志）。
- [ ] 确定性重建与跨机迁移：导入实例清单时优先命中本地 CAS 仅补齐缺失资源；上游原版本不可得时明确报告差异，不静默替换；支持离线重建包与不依赖本机系统凭证的换机迁移。
- [ ] 实例升级分支与大版本迁移：在保留原实例完好的前提下，支持创建跨 MC 大版本或跨加载器的独立升级分支，并提供双实例模组、加载器与配置差异对比。
- [ ] 透明的整合包分享预检：清晰区分「仅引用 / 离线备份 / 允许再分发」导出策略，导出前预检并展示因反查失败而内嵌的 JAR、未匹配项、手动获取项与潜在隐私文件；强化服务端子集未知项与兼容性差异报告。
- [ ] 数据契约与长期维护政策：发布实例清单 Schema 与向后兼容政策、正式 IPC 废弃周期说明及稳定版安全修复支持周期；在核心领域层与 Tauri 充分解耦后，按需提供只读校验/对比类轻量 CLI 能力。

**发布门禁**
- [ ] 在全新数据目录中可凭实例清单确定性重建受支持的完整测试实例，可用资源摘要与原实例逐项一致，不可得项逐条给出原因。
- [ ] `v1.x` 存量数据平滑升级至 `v2.0`，异常中断可回滚；大型实例重建完整复用 CAS 避免重复下载与存储。
- [ ] 仅当实例清单 Schema、迁移兼容与安全治理形成长期可承诺契约时正式标记 `v2.0.0`。

---

## 五、已识别但暂缓的 Backlog

以下方向具备一定玩家价值，但为防止主线范围膨胀或引入维护风险，暂不绑定具体版本承诺：
- **Quick Play 快速进服**（`--quickPlayMultiplayer` / `--server`）：待 `game_launcher` 启动计划抽象稳定后再行接入。
- **实例内服务器列表（`servers.dat`）**：优先以只读展示评估，暂不急于引入 NBT 写入与多版本兼容负担。
- **客户端 JVM GC 参数预设**：待建立多 Java 版本客户端实测基准后再审慎评估，不直接将偏服务端场景的参数（如 Aikar 参数）设为客户端默认项。

---

## 六、已归档历史里程碑（`v0.5.x` – `v1.0.0`）

以下记录 `v1.0.0` 已合入并可核对的阶段性成果；原 Phase 4 中未闭环的独立安全审计、依赖漏洞扫描、接口兼容政策与跨平台正式发行已显式结转至上文 Phase 5–9：

- **Phase 0（`v0.5.x`）— 安全加固、核心缺陷修复与 CI 门禁**
  - [x] 更新器 Ed25519 验签后强制通道一致性校验，拒绝 Stable 通道上的 `ci-latest` 清单；强化 Forge / NeoForge 域名白名单与结构完整性检查。
  - [x] `RunningGameRegistry` 区分主动停止与崩溃；Windows `@argfile` 安全覆写与过期普通文件回收；修正 `.mrpack` 导出 `client_side` / `server_side` 映射。
  - [x] 隔离 `publish` 并发组、串行化 `publish-ci` 并先传二进制后更新清单；接入前端 `npm test` 门禁。
- **Phase 1（`v0.6.0`）— 资源市场、任务控制与模组更新**
  - [x] Modrinth / CurseForge 多品类市场检索、链接导入、批量安装与依赖解析。
  - [x] 主要安装流程支持进度日志、取消、清理临时文件与终止子进程。
  - [x] 基于 Modrinth SHA-512 与 CurseForge 文件指纹的模组更新检查，以及更新前预设快照、差异查看与回滚。
- **Phase 2（`v0.7.0`）— 版本实例工作台与智能崩溃诊断**
  - [x] 实例内统一管理光影、材质、数据包、模组配置（自动 `.bak` 备份）与截图；支持世界存档 ZIP 备份与还原。
  - [x] 本地崩溃诊断器结合崩溃报告、JVM 日志与预设体检识别 Java、内存、依赖与 Mixin 问题，支持导出脱敏报告。
- **Phase 3（`v0.8.0`）— 外置登录、性能优化与整合包三方升级**
  - [x] 接入 Yggdrasil / Authlib-Injector 外置登录、角色选择与令牌刷新，以及目录迁移重启前安全拦截。
  - [x] 模组库与预设接入虚拟列表/网格与键盘导航；**下载调度器内核已实现**（并发、限速、断点续传、校验与重试，业务全链路接入结转至 Phase 6）。
  - [x] 实现整合包三方差异比较与增量升级，保留本地配置修改并自动创建升级前快照。
- **Phase 4（`v0.9.0` – `v1.0.0`）— 分享、国际化基础、跨平台构建矩阵与集成验证**
  - [x] 支持服务端子集导出，自动过滤已知仅客户端模组并提示人工复核未知项。
  - [x] **国际化基础设施及部分界面已接入**（简体中文 / 英语 / 跟随系统与词典键/插值一致性测试，全组件覆盖与结构化错误结转至 Phase 6–8）。
  - [x] 适配 Windows DPAPI、macOS Keychain 与 Linux Secret Service，支持 Windows / Linux `.mrpack` 文件关联。
  - [x] **建立 Windows 发布工作流与 macOS / Linux 跨平台构建测试矩阵**（[.github/workflows/windows.yml](.github/workflows/windows.yml)、[.github/workflows/cross-platform.yml](.github/workflows/cross-platform.yml)），完成集成回归并发布 `v1.0.0`。
