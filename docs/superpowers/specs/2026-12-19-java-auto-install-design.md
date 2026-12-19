# CraftShelf Java 自动安装与运行环境管理设计文档

- **日期**：2026-12-19
- **状态**：已批准
- **适用项目**：CraftShelf（Tauri 2 + React + Rust Minecraft 模组与版本管理器）

---

## 1. 背景与意图

当前 CraftShelf 已具备本机 Java 探测（`JAVA_HOME`、`PATH`、常见安装目录、Windows 注册表、PCL2 发现）与手动添加 `java.exe` 能力，但**无法直接下载安装 Java**。当用户在新机器上使用，或尝试启动需要特定 Java 主版本（如 MC 1.21 需 Java 21、MC 1.20.1 需 Java 17、MC 1.12.2 需 Java 8）的游戏版本与 Forge/NeoForge 安装器时，只能收到报错提示并自行去外部网站寻找、下载、配置 Java。

本特性的目标是向成熟启动器（HMCL / PCL2 / Prism）的完整 Java 管理器演进：
1. 允许用户在「运行环境」页面按需一键在线安装、查看、打开目录与卸载托管的 Java 运行时，并**支持自定义安装目录**。
2. 当自动探测发现本机缺少可用 Java，或在启动游戏、安装加载器时缺少对应版本的兼容 Java，**主动提示用户一键安装**并在安装完成后无缝继续流程。

---

## 2. 目标、非目标与反目标

### 目标（Goals）
- **完整托管生命周期**：支持在线查询、下载、SHA-256 校验、原子解压、注册识别、打开目录、设为默认与安全卸载托管 Java。
- **主流版本全覆盖**：主打 **Java 21 / Java 17 / Java 8**（覆盖全部 Minecraft 生态），同时在管理器中支持展开选择 **Java 11 / Java 25**，并允许切换 **JRE（默认，体积小）** 或 **JDK**。
- **自定义安装目录**：默认安装在 CraftShelf 数据目录 `<data_dir>/runtimes/` 下（天然跟随便携模式），同时支持在环境管理或安装弹窗中自由指定其他磁盘目录，并支持保存为默认安装根目录。
- **国内高速 + 全球可用**：跟随 CraftShelf 现有的下载源设置（`bmclapi` / `official`），使用 **清华 TUNA 镜像** 与 **Eclipse Adoptium 官方源** 双源自动回退（并复用系统代理探测）。
- **多触点自动监测与引导**：覆盖启动游戏缺 Java、版本卡片缺 Java、安装 Forge/NeoForge 缺 Java、首次探测本机无任何可用 Java 四个核心场景。

### 非目标（Non-Goals）
- 不调用系统 `.msi` 安装包、不请求 UAC 管理员权限、不修改系统环境变量（`JAVA_HOME` / `PATH`）或 Windows 注册表。
- 不支持离线导入非标准 Java 压缩包解压（已有「手动添加 `java.exe`」覆盖本地已有环境）。
- 本期不引入多发行版切换（如 Azul Zulu / Corretto / GraalVM 商店），统一采用社区最稳定且国内镜像完备的 **Eclipse Adoptium (Temurin)**。
- 不改变现有 `.minecraft/runtime` 官方启动器内置运行时的排除策略。

### 反目标（Anti-Goals）
- **绝不误删用户目录**：允许用户选择自定义安装目录（如 `D:\Games`），但卸载时绝不能删除用户选定的父目录或非 CraftShelf 创建的文件。
- **绝不留残缺 Java**：下载中断、哈希校验失败、解压异常时必须彻底清理临时文件，绝不能把损坏的半成品目录注册进可用列表。
- **绝不频繁骚扰用户**：启动时的“无 Java 提示”不能每次刷新环境都重复弹窗打断操作。
- **绝不因大文件下载超时中断**：不能对 50–200 MB 的压缩包使用固定总时长 120 秒超时。

---

## 3. 约束条件

1. **平台与架构**：主要面向 Windows（`x64` / `arm64`），同时代码保持对非 Windows 平台的条件编译安全。
   - 特别约束：Eclipse Temurin **Java 8 不提供 Windows `arm64` 构建**。当宿主机为 Windows `arm64` 且目标主版本无 `arm64` 包时，自动降级解析 `x64` 构建（Windows 11 ARM64 原生支持 x64 仿真运行），并在 UI 明确展示实际架构标签（`x64`）。
2. **便携模式与数据迁移**：CraftShelf 支持便携模式（`CraftShelfData`）与数据目录迁移（`storage::migrate_data_directory_with_db`）。位于 `<data_dir>/runtimes/` 内的托管 Java 必须随数据目录一并迁移并保持可用；位于用户自定义外部路径的托管 Java 迁移后仍保持原路径引用。
3. **现有探测机制**：`env_detector::probe_java_executable` 优先零子进程读取 `<JAVA_HOME>/release` 文件。Temurin ZIP 解压后根目录自带标准 `release` 文件，可零开销被识别。
4. **现有进度通知机制**：通过 Tauri 事件 `"task-progress"`（`ProgressEvent { task, current, total, label }`）同步长任务进度。
5. **系统代理**：所有 HTTP 请求复用 `crate::core::marketplace::detect_windows_system_proxy()`。

---

## 4. 方案对比与选型

前期评估了三种底层下载与安装引擎方案：

| 方案 | 机制 | 优势 | 劣势与权衡 |
| :--- | :--- | :--- | :--- |
| **方案一（已选定）**：Eclipse Adoptium (Temurin) 绿色 ZIP + 国内镜像与官方源自动回退 | 拉取 Temurin 最新 Windows 绿色版 ZIP + SHA-256 校验，国内镜像模式优先走清华 TUNA 镜像、失败回退 Adoptium 官方源，解压到托管目录 | 单文件流式下载解压快、不受数百小文件 I/O 和杀软扫描拖慢；Java 8 为现代 `8u4xx`（彻底避开旧版 TLS 证书与 Mod 兼容性问题）；支持 JRE/JDK 与扩展 LTS 版本；适合向完整管理器演进 | 需维护 TUNA 目录索引与 Adoptium API 两套轻量元数据解析（均输出统一结构，维护成本低） |
| **方案二**：Mojang 官方 `java-runtime` 清单 + BMCLAPI | 复用 BMCLAPI 拉取 `java-runtime/all.json` 并并发下载数百个散文件 + SHA-1 校验 | 直接复用现有 BMCLAPI 域名重写和散文件校验机制 | 数百个小文件在 Windows 上下载/扫描偏慢；Java 8 停留在古老的 `8u51`（MC 1.12.2 Forge 及联网 Mod 易崩溃）；版本被 Mojang 清单锁死，不利于完整管理器扩展 |
| **方案三**：混合双引擎（Adoptium ZIP + Mojang 散文件兜底） | 同时内置方案一与方案二两套下载解压管线 | 极端网络环境下多一套完全不同的分发链路 | 两套异构管线使代码与测试复杂度翻倍；方案一本身已具备 TUNA 镜像 + Adoptium 官方双路回退，可用性已足够 |

**选型结论**：采用 **方案一**，并结合用户明确要求：**支持自定义 Java 安装目录**。

---

## 5. 详细设计

### 5.1 数据模型与持久化

#### SQLite Schema（`src-tauri/src/db/mod.rs`）
新增 `managed_javas` 表记录 CraftShelf 安装并托管的 Java 运行时：

```sql
CREATE TABLE IF NOT EXISTS managed_javas (
    id TEXT PRIMARY KEY,
    major_version INTEGER NOT NULL,
    full_version TEXT NOT NULL,
    image_type TEXT NOT NULL,         -- 'jre' | 'jdk'
    arch TEXT NOT NULL,               -- 'x64' | 'arm64' | 'x86'
    vendor TEXT NOT NULL,             -- 'Eclipse Adoptium'
    install_dir TEXT NOT NULL UNIQUE, -- 位于 <data_dir>/runtimes 下时存相对路径（如 runtimes/temurin-21-jre-x64），外部自定义目录存绝对路径
    java_exe_path TEXT NOT NULL,      -- 同上，相对或绝对路径
    installed_at TEXT NOT NULL
);
```

> **设计决策（相对路径存储）**：凡是安装在 `<data_dir>/runtimes/` 内的托管 Java，数据库一律保存相对于 `<data_dir>` 的路径（如 `runtimes/temurin-21-jre-x64`），运行时由 `storage.data_dir().join(...)` 动态解析；自定义外部目录保存规范化绝对路径。这样当用户将便携目录从 `D:\` 拷贝到 `E:\` 或迁移数据目录时，不会出现旧盘符路径残留或误删旧盘符 Java 的风险。

在现有 `settings` 表新增配置键：
- `java_install_dir`：用户自定义的默认 Java 安装根目录（`Option<String>`）。未设置时自动回退至 `<storage.data_dir()>/runtimes`。

#### 结构体扩展与新增（`src-tauri/src/models.rs` & `src/types/index.ts`）

1. **`AppConfig` 新增字段**：
   - `java_install_dir: Option<String>`（用户自定义默认安装目录；前端同时可结合 `dataDir` 展示默认目录 `<dataDir>/runtimes`）。
2. **`JavaRuntime` 新增字段**（均向后兼容）：
   - `managed_id: Option<String>`：非空表示由 CraftShelf 安装托管，对应 `managed_javas.id`，用于前端显示「CraftShelf 托管」样式并启用一键卸载。
   - `install_dir: Option<String>`：Java Home 目录（托管或系统运行时均可推导，便于「打开目录」操作）。
3. **新增模型**：
   - `RemoteJavaRelease`：
     - `major_version: u32`
     - `full_version: String`（如 `"21.0.6+7"` 或 `"8u442-b06"`）
     - `image_type: String`（`"jre" | "jdk"`）
     - `arch: String`（`"x64" | "arm64"`）
     - `vendor: String`（`"Eclipse Adoptium"`）
     - `file_name: String`
     - `download_url: String`
     - `fallback_urls: Vec<String>`
     - `sha256: String`（必须为合法 64 位小写 hex；所有源均强制校验）
     - `file_size: Option<u64>`
     - `source_label: String`（`"清华 TUNA 镜像"` 或 `"Adoptium 官方"`）
     - `mc_hint: String`（如 `"适用 MC 1.20.5 – 1.21.x+"`）
     - `recommended: bool`（21 / 17 / 8 标记为推荐）
   - `InstallJavaRequest`：
     - `major_version: u32`（允许 `8 | 11 | 17 | 21 | 25`）
     - `image_type: String`（`"jre" | "jdk"`，默认 `"jre"`）
     - `install_root_dir: Option<String>`（本次安装根目录；`None` 则使用 `settings.java_install_dir`，仍为 `None` 则使用 `<data_dir>/runtimes`）
     - `save_as_default_dir: bool`（若为 `true` 且 `install_root_dir` 为 `Some`，将其持久化到 `settings.java_install_dir`）
     - `set_as_default_java: bool`（可选：安装完成后是否设为全局默认 Java；默认 `false`，避免覆盖多版本自动匹配）
   - `InstallJavaResult`：
     - `runtime: JavaRuntime`
     - `install_dir: String`
     - `elapsed_ms: u64`

---

### 5.2 下载源解析与多路回退（`src-tauri/src/core/java_installer.rs`）

#### HTTP 客户端配置
- 复用 `detect_windows_system_proxy()`。
- 元数据请求：使用 `connect_timeout(15s)` + `timeout(25s)`。
- 二进制流下载：使用 `connect_timeout(15s)` + `read_timeout(45s)`，**不设固定总超时**，避免低带宽环境下下载 200 MB JDK 时在 120s 被误杀。

#### 双源元数据解析策略
根据 `settings.download_mirror`（`"bmclapi"` 或 `"official"`）决定优先顺序：

1. **清华 TUNA 镜像解析器**（`mirror == "bmclapi"` 时首选，`official` 时作为回退）：
   - 请求目录页：`https://mirrors.tuna.tsinghua.edu.cn/Adoptium/{major}/{image_type}/{arch}/windows/`
   - 解析目录中的 `href` 链接，筛选匹配 `OpenJDK{major}U-{image_type}_{arch}_windows_hotspot_*.zip`（排除 `.sig` / `.json` / `.sha256.txt`）的最新 `.zip` 文件名（按版本自然序取最新）。
   - 同时拉取同名 `{file_name}.sha256.txt`（格式 `<64位hex>  <filename>`），提取严格校验的 64 位小写 SHA-256 哈希。
   - 从文件名解析 `full_version`（如 `OpenJDK21U-jre_x64_windows_hotspot_21.0.6_7.zip` -> `21.0.6+7`，`OpenJDK8U-jre_x64_windows_hotspot_8u442b06.zip` -> `8u442-b06`）。
   - 构造主下载链接（TUNA）与兜底链接：若同时能从 Adoptium API 或固定 GitHub 规则构造官方 URL 则附加到 `fallback_urls`；或在安装阶段下载失败时自动切到另一解析器重新解析并下载。

2. **Eclipse Adoptium API v3 解析器**（`mirror == "official"` 时首选，`bmclapi` 时作为回退）：
   - 请求：`https://api.adoptium.net/v3/assets/latest/{major}/hotspot?os=windows&architecture={arch}&image_type={image_type}&vendor=eclipse`
   - 从 JSON 数组选取扩展名为 `.zip` 的二进制条目，读取：
     - `version.openjdk_version` -> `full_version`
     - `binary.package.name` -> `file_name`
     - `binary.package.link` -> `download_url`
     - `binary.package.size` -> `file_size`
     - `binary.package.checksum` -> `sha256`
   - 若请求为 `bmclapi` 模式下走此路径，将对应的 TUNA URL（`https://mirrors.tuna.tsinghua.edu.cn/Adoptium/{major}/{image_type}/{arch}/windows/{file_name}`）作为额外候选 URL 参与回退。

3. **架构回退**：
   - 本机 `arm64` 请求某主版本若返回空列表/404（典型为 Java 8），自动改用 `x64` 重新解析，并返回实际 `arch = "x64"`。

4. **安装时端到端镜像回退与强制校验策略（Fail-Closed）**：
   - **设计决策（强制 SHA-256 校验）**：由于下载并执行的是原生 `java.exe` 二进制，任何源都必须提供合法的 64 位 SHA-256（TUNA 的 `.sha256.txt` 或 Adoptium API v3 的 `binary.package.checksum`）。若首选源的 `.sha256.txt` 缺失/格式异常、ZIP 下载失败或哈希校验不匹配，视为该源失败，立即清理临时文件并自动切换到备选源重试；若所有源均无法提供有效校验和或全部失败，则中止安装并报错，**绝不安装未经校验的二进制包**。
   - 若用户主动点击取消，则返回专门的取消错误并立即中断流程，**不会触发备选源重试**。

---

### 5.3 安全下载、校验、原子解压与目录规范

#### 目录命名与隔离
无论用户使用默认目录（`<data_dir>/runtimes`）还是自定义目录（如 `D:\Java`），CraftShelf **始终**在该根目录下创建专属子目录：
- 命名规则：`temurin-{major}-{image_type}-{arch}`（例如 `temurin-21-jre-x64`、`temurin-8-jdk-x64`）。
- 根目录校验：
  - 必须是绝对路径；若不存在则自动 `create_dir_all`，并执行写入探测（临时探针文件写入后删除），不可写则立即报错。
  - 若目标专属子目录已存在且被当前运行中的游戏进程占用，则直接拒绝覆盖并提示先关闭游戏。

#### 五阶段原子安装流程与可取消支持
在 `AppState` 中维护安装互斥状态与取消令牌（`java_install_state: Arc<Mutex<Option<Arc<AtomicBool>>>>`），同一时刻仅允许执行一个 Java 安装任务（防止并发写冲突与重复弹窗竞争），并支持用户随时取消：
- **设计决策（支持中断取消）**：因 50–200 MB 安装包在慢速网络下可能耗时数分钟，流式下载循环与 ZIP 逐条目解压循环均协作检查 `cancel_flag.load(Ordering::Relaxed)`。一旦用户触发取消，立即停止写入/解压，RAII `TempFile` 与 `StagingDir` 自动清盘，且不触发备选镜像重试。

1. **阶段 1（解析）**：查询目标主版本/包类型的最新发行版信息与 64 位 SHA-256 校验和，发送进度 `task: "install-java"`, `current: 0, total: 100`。
2. **阶段 2（流式下载）**：
   - 在目标根目录下创建临时文件 `.craftshelf-java-{uuid}.zip.tmp`（RAII `TempFile` 保证异常或取消退出时自动删除）。
   - 流式写入同时增量计算 SHA-256，每次读取数据块前检查取消标记，按约 150ms 节流推送 `ProgressEvent`（进度区间 5%–80%，`label` 显示 `"正在下载 Java 21 (24.5 MB / 48.2 MB)..."`）。
3. **阶段 3（严格完整性校验）**：
   - 比对流式计算出的 SHA-256 与预期 64 位 hex 校验和；不匹配则删除临时文件并触发备选源回退。
4. **阶段 4（安全解压至同盘 Staging 目录）**：
   - 在目标根目录创建临时目录 `.craftshelf-java-stage-{uuid}`（RAII `StagingDir` 保证失败或取消时自动清理）。
   - 检查 ZIP 顶层结构：若所有条目共享唯一的顶层目录（Temurin ZIP 标准结构如 `jdk-21.0.6+7-jre/...`），自动剥离该顶层目录，使 `<staging>/bin/java.exe` 直接位于子目录根下。
   - **Zip-Slip 防护**：逐条校验解压路径，拒绝绝对路径、`..`、驱动器前缀及符号链接逃逸，使用 `safe_join_under` 约束所有落盘路径；每个条目解压前检查取消标记。
   - 解压完成后写入标记文件 `<staging>/.craftshelf-managed-java`（内容为 JSON 元数据：`managed_id`, `major_version`, `full_version`, `image_type`, `arch`, `installed_at`）。
   - 推送进度区间 80%–95%。
5. **阶段 5（验证与原子切换）**：
   - 使用 `env_detector::probe_java_executable(<staging>/bin/java.exe, "CraftShelf 托管")` 验证解压产物完整可用。
   - 原子替换目标目录 `install_dir`：若已有旧版本，先将旧目录 `rename` 至临时备份目录，再把 `staging` `rename` 为 `install_dir`，成功后再删除旧备份；若切换失败则回滚旧目录。
   - 写入/更新 SQLite `managed_javas` 表（位于 `<data_dir>/runtimes` 下存相对路径，外部目录存规范化绝对路径，相同 `install_dir` 使用 `ON CONFLICT(install_dir) DO UPDATE`）；如用户勾选 `save_as_default_dir` 则更新 `settings.java_install_dir`；如勾选 `set_as_default_java` 则更新 `settings.default_java_path`。
   - 推送 100% 完成事件，返回 `InstallJavaResult`。

---

### 5.4 运行时探测、安全卸载与数据迁移

#### 探测整合（`src-tauri/src/core/env_detector.rs`）
- 修改 `detect_java_runtimes` 接收托管 Java 列表与当前 `data_dir`（同时保留无参/兼容签名给现有测试或封装新函数 `detect_java_runtimes_with_managed`）：
  1. 优先收录 `managed_javas` 表中记录的 `java_exe_path`，`source = "CraftShelf 托管"`，填充 `managed_id` 和 `install_dir`。若某条 DB 记录在磁盘上已不存在（被用户手动删除），在探测时自动忽略（并不报错）。
  2. 额外扫描 `<data_dir>/runtimes/`（深度 2）中带有 `.craftshelf-managed-java` 标记文件的目录：即使用户将整个便携目录拷贝到新盘符、DB 里旧路径失效，也能自动发现并识别为 `"CraftShelf 托管"`。
  3. 对其他所有探测到的 Java（系统 / 注册表 / 手动添加 / PCL2），同样自动推导 `install_dir = bin_dir.parent()`，方便前端统一提供「打开目录」按钮。
- `probe_java_executable` 的 `metadata_only` 集合纳入 `"CraftShelf 托管"`（因 Temurin 必含 `release` 文件，零子进程秒级识别）。
- `check_java_requirement` 的 `is_compatible` 保持允许 `"CraftShelf 托管"`（仅排除 `.minecraft 内置` 与 `官方启动器内置`）。

#### 安全卸载（`uninstall_managed_java`）
接收 `managed_id: Option<String>` 与 `install_dir: String`（直接显式锚定用户当前选中的磁盘目录，杜绝跨盘符误删）：
1. **目标归属校验**：规范化 `install_dir`，必须同时满足以下条件之一才允许卸载：
   - 与 `managed_javas` 表中对应记录（按 `managed_id` 或规范化路径匹配，相对路径按当前 `storage.data_dir()` 解析）的 `install_dir` 完全一致；或
   - 严格位于当前 `<data_dir>/runtimes/` 直接子目录下且包含 `.craftshelf-managed-java` 标记文件（兼容手动拷贝进便携目录但尚未入库的托管运行时）。
2. **占用检查**：遍历 `state.running_games.list()`，若存在运行中游戏使用的 `java_path` 位于该 `install_dir` 下（大小写不敏感路径规范化比较），立即拒绝卸载并提示 `"该 Java 正在被运行中的游戏使用，请先关闭游戏再卸载"`。
3. **安全护栏**：若 `install_dir` 在磁盘存在，必须校验其内部存在 `.craftshelf-managed-java` 标记文件且不是磁盘根目录，然后仅删除该专属子目录 `install_dir`，绝不触碰其父目录；若已被用户提前手动删掉，则跳过文件删除、仅清理数据库记录。
4. 删除 `managed_javas` 对应行；若 `settings.default_java_path` 正指向该 `install_dir` 下的可执行文件，则自动清除 `default_java_path`（恢复自动选择）。
5. 返回刷新后的 `Vec<JavaRuntime>`。

#### 数据目录迁移兼容（`src-tauri/src/core/storage.rs`）
- 在 `migrate_data_directory_with_db` 复制 `vault/` 后，同步将 `<current_dir>/runtimes/` 复制到 `<target_dir>/runtimes/`（若存在）。
- 因 `<data_dir>/runtimes/` 内的托管记录在 `managed_javas` 中采用相对路径存储，复制完成后自动指向新数据目录、无需重写表记录；仅需检查目标数据库中的 `settings.default_java_path`（以及若旧版记录存在绝对前缀），若前缀指向旧 `<current_dir>/runtimes`，则重映射到新 `<target_dir>/runtimes`；用户自定义在其他磁盘（如 `D:\MyJava`）的记录原样保留。

---

### 5.5 后端 Tauri 命令清单

在 `src-tauri/src/commands/env.rs` 新增并注册至 `src-tauri/src/lib.rs`：

| 命令名 | 参数 | 返回值 | 说明 |
| :--- | :--- | :--- | :--- |
| `fetch_remote_java_releases` | `image_type: Option<String>`（默认 `"jre"`） | `Vec<RemoteJavaRelease>` | 并发查询 Java 21 / 17 / 8（及可选扩展 11 / 25）的最新版本元数据与体积；按当前下载镜像源解析，单版本失败不阻断其他版本返回 |
| `install_java_runtime` | `req: InstallJavaRequest` | `InstallJavaResult` | 执行下载、SHA-256 校验、原子解压、注册托管并实时推送 `"task-progress"` 事件 |
| `cancel_java_install` | 无 | `bool` | 向当前进行中的 Java 安装任务发送协作取消信号，立即中止下载/解压并清理临时文件 |
| `uninstall_managed_java` | `managed_id: Option<String>, install_dir: String` | `Vec<JavaRuntime>` | 安全校验并卸载指定目录的托管 Java，同步清理默认 Java 引用，返回最新列表 |
| `set_java_install_dir` | `path: Option<String>` | `AppConfig` | 设置或重置（`None` 恢复 `<data_dir>/runtimes`）默认 Java 安装根目录 |

同步更新现有命令 `scan_java_runtimes`、`add_custom_java`、`list_installed_versions` 以及 `game_launcher::pick_best_java`、`version_installer::install_new_version`，使它们统一加载 `managed_javas` 与 `<data_dir>/runtimes` 下的托管运行时。

---

### 5.6 前端交互与自动提示闭环

#### 1. 「运行环境」页（`src/components/EnvironmentView.tsx`）
- **Java 卡片顶栏**：
  - 主操作按钮：**「在线安装 Java」**（打开 `InstallJavaModal`）。
  - 辅助按钮：「手动添加 Java」、（当设置了默认 Java 时）「恢复自动选择」。
- **默认安装目录条**（位于 Java 卡片顶部子栏，紧凑单行）：
  - 显示当前 Java 托管安装目录（默认 `<dataDir>\runtimes`，或自定义路径），提供「更改目录」「打开目录」「恢复默认」快捷按钮。
- **Java 列表项升级**：
  - `managedId` 非空时，来源徽章显示为高亮样式 **「CraftShelf 托管」**。
  - 所有运行时项均新增「打开所在目录」图标按钮。
  - 托管 Java 新增 **「卸载」** 图标按钮，点击后展开与 `VersionsView` 一致的内联二次确认条（`卸载此 Java？ [确认卸载] [取消]`），确认后调用 `uninstallManagedJava`。
  - 「手动添加」保留现有「移除记录（不删磁盘文件）」按钮。
- **空状态升级**：当 `javaRuntimes.length === 0` 时，主按钮改为 **「一键在线安装 Java」**，副按钮为「手动添加 Java」。

#### 2. 「在线安装 Java」弹窗（`src/components/modals/InstallJavaModal.tsx`）
- 支持传入可选参数 `initialMajor?: number`（例如从版本卡片点击「安装 Java 8」直接预选中 Java 8）与 `onInstalled?: (result: InstallJavaResult) => void`。
- **版本选择区**：
  - 3 张主推卡片：**Java 21（推荐 · MC 1.20.5+）**、**Java 17（MC 1.18–1.20.4）**、**Java 8（MC 1.16.5 及更早）**；每张卡片展示：最新小版本号、安装包大小、架构标签、以及「本机已有」/「已托管」状态徽标。
  - 折叠区「更多版本（LTS）」：提供 **Java 11** 与 **Java 25**。
  - 顶部提供包类型切换：`JRE（推荐，约 45 MB）` / `JDK（完整开发包，约 190 MB）`，切换后重新拉取对应元数据。
- **安装目录选择区**：
  - 展示本次安装根目录，提供「选择目录」按钮（调用 `api.pickFolder`）与「恢复默认」按钮。
  - 勾选框：「将此目录设为默认 Java 安装目录」（当所选路径与当前配置不同时默认勾选）。
  - 实时展示最终子目录预览，如 `D:\JavaRuntimes\temurin-21-jre-x64`。
- **安装状态**：
  - 安装中禁用切换版本/目录与遮罩误关（`useEscapeKey(onClose, installing)`），弹窗底部展示实时进度条、当前阶段说明以及明确的 **「取消安装」** 按钮（点击后调用 `cancel_java_install` 立即中止并清理临时文件）；失败时在弹窗内展示可读错误并提供「重试」按钮。

#### 3. 「缺少 Java 引导」弹窗（`src/components/modals/MissingJavaModal.tsx`）与自动监测触发点
由 `useAppStore` 统一维护全局状态 `missingJavaPrompt: MissingJavaPrompt | null`，在 `App.tsx` 挂载渲染：

- **触发点 A —— 启动游戏缺兼容 Java（`VersionsView` / `useAppStore.launchGameVersion`）**：
  - 点击「一键启动游戏」前，先检查该版本当前的 `javaCompat.status`（或在后端 `launch_game` 返回缺少兼容 Java 错误时兜底捕获）。
  - 当 `status === "missing"` 或 `status === "warning"`（如 MC 1.12.2 仅有 Java 21 缺少 Java 8）且用户未显式覆盖 `javaPath` 时，**弹出 `MissingJavaModal`**：
    - 标题：`启动「{versionId}」需要 Java {recommendedMajor}`
    - 说明当前缺失原因及将安装的 Temurin JRE 版本与目标目录（支持在弹窗内点「更改安装目录」微调路径，无需跳出流程）。
    - 主按钮：**「一键安装 Java {recommendedMajor} 并启动」** -> 执行安装、刷新环境与版本兼容性，成功后自动续接 `launchGameVersion`。
    - 辅助按钮：「打开完整安装选项」（切换至预选 `recommendedMajor` 的 `InstallJavaModal`）、「取消」。

- **触发点 B —— 自动探测无可用 Java（启动后首次 `refreshEnvironment`）**：
  - 仅在每个应用会话首次完成环境探测后检查一次（store 记录 `hasCheckedInitialJava: boolean`）。
  - 若本机探测结果中**没有任何可用于启动的 Java**（即排除 `.minecraft 内置` 与 `官方启动器内置` 后数量为 0），且本地设置未开启「忽略启动缺 Java 提示」（`localStorage` 可选「不再自动提示」勾选），弹出温和的 `MissingJavaModal`：
    - 标题：`未检测到本机 Java 运行环境`
    - 推荐直接安装 **Java 21**（或根据已发现游戏版本中出现最多的所需 Java 版本智能推荐，若无游戏版本则默认 Java 21）。
    - 主按钮：**「一键安装 Java {recommendedMajor}」**；副按钮：「选择其他版本 / 目录」、「暂不安装」（带「不再自动提醒」可选项）。

- **触发点 C —— 版本卡片快捷入口（`VersionsView.tsx`）**：
  - 当 `ver.javaCompat.status !== "ok"` 时，在红色/琥珀色兼容性提示条右侧增加紧凑按钮 **「安装 Java {ver.javaCompat.recommendedMajor}」**，点击后打开预选该主版本的 `InstallJavaModal`（安装完成后自动刷新版本列表，提示条即刻变绿）。

- **触发点 D —— 安装新版本选择 Forge / NeoForge 时（`InstallVersionModal.tsx`）**：
  - 当用户选择 `forge` 或 `neoforge` 加载器，且根据所选 `selectedMc` 推算出的必需 Java 版本在当前 `javaRuntimes` 中缺失时，在表单中显示琥珀色提示条并附带 **「先一键安装 Java {req}」** 按钮，让用户在装加载器前即可补齐 Java，避免跳过客户端补丁处理。

---

## 6. 验证与测试策略

### Rust 单元测试
1. **TUNA 目录索引与 `.sha256.txt` 解析测试**：给定典型 HTML 目录列表（含多版本 `.zip`、`.msi`、`.sha256.txt`、`.sig`）验证正确筛选最新 `.zip`、解析 `full_version` 与提取 64 位 SHA-256。
2. **Adoptium API v3 JSON 解析测试**：验证正确选取 `.zip` 条目、提取 `link` / `checksum` / `size` / `openjdk_version`。
3. **安全解压测试**：
   - 验证剥离顶层单目录（`jdk-21.0.6+7-jre/bin/java.exe` -> `<dest>/bin/java.exe`）。
   - 验证包含 `../evil.txt` 或绝对路径的恶意 ZIP 被拒绝（Zip-Slip 防护）。
   - 验证写入 `.craftshelf-managed-java` 标记文件。
- **托管探测与安全卸载测试**：
  - 验证 `detect_java_runtimes_with_managed` 正确解析相对路径托管目录、外部自定义目录与便携目录兜底发现。
  - 验证便携复制到新目录后，卸载仅作用于当前 `install_dir`，绝不误删旧盘符目录。
  - 验证缺少 `.craftshelf-managed-java` 标记的目录拒绝卸载（防误删）。
  - 验证卸载后同步清理 `default_java_path`。
- **安全与取消测试**：
  - 验证缺失/非法 SHA-256 时严格 fail-closed 并回退到备选源；所有源无校验和时拒绝安装。
  - 验证取消令牌触发后立即中止且不清理已存在的其他文件、不触发备选镜像重试。
5. **数据目录迁移测试**：验证 `<data_dir>/runtimes` 随迁移复制且 DB 路径重映射，而外部自定义目录路径不被错误改写。

### 集成构建与回归验证
- `cargo test` 全量通过（含既有测试零回归）。
- `npm run build`（TypeScript 严格编译 + Vite 打包）通过。

---

## 7. 留给实现者决定的细节

以下低风险细节留给实现阶段结合现有代码风格自行决定：
- 进度事件推送的具体节流间隔（建议 100–200ms）与 MB/s 格式化文案。
- `InstallJavaModal` 与 `MissingJavaModal` 内部具体的 Tailwind 间距、配色微调（遵循 `src/index.css` 既有设计变量与 `.btn` / `.card` / `.callout` 体系）。
- `fetch_remote_java_releases` 在同一会话内的短时内存缓存策略（如避免频繁开关弹窗重复请求网络，同时支持手动刷新）。
- TUNA HTML 列表解析采用轻量字符串/正则解析即可，不强制引入大型 HTML 解析 crate。
