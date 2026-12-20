# Modrinth / CurseForge 链接接管与直接下载设计文档

## 1. 背景与目标

玩家在浏览器浏览 Modrinth 或 CurseForge 时，经常希望直接把网页上的模组、整合包、光影、材质包或数据包交给本地 CraftShelf 下载与部署，而不必先在浏览器手动下载文件、再拖入窗口或在内置市场里重新搜索一遍。

CraftShelf 当前已经具备：
- 完整的 Modrinth / CurseForge 搜索、版本列表查询、递归前置依赖解析与校验下载管线（`src-tauri/src/core/marketplace.rs`、`dep_resolver.rs`）。
- 支持 Modrinth `.mrpack` 与 CurseForge `.zip` 等多格式整合包的解析、预览与一键部署游玩 / 仅导入预设管线（`src-tauri/src/core/modpack/`、`ImportModal.tsx`）。
- Windows 便携版与 NSIS 安装版双形态运行能力，以及现成的 `winreg` 注册表依赖。

本功能旨在打通“浏览器 → CraftShelf”与“应用内粘贴链接 → CraftShelf”两条路径，让 CraftShelf 可以作为 Windows 上的默认协议处理器接管 `modrinth://` 与 `curseforge://` 链接，同时在应用内直接解析并下载 Modrinth / CurseForge 的网页与 CDN 链接。

### 目标（Goals）
1. **双平台协议接管**：支持注册并接管 `modrinth://` 与 `curseforge://` 自定义 URL 协议（基于 `HKCU\Software\Classes\<scheme>`，免管理员权限，**安装版与便携版均可用**）。
2. **安全备份与无损还原**：接管前自动检测当前注册表归属（未注册 / 当前 CraftShelf / 便携版旧路径 / 其他程序如 Modrinth App、CurseForge App、Prism Launcher），接管时备份原程序命令行与图标，关闭接管时自动还原；若已被其他程序重新接管则不强行破坏。
3. **单实例唤醒与冷启动接管**：通过单实例转发机制，浏览器触发协议时若 CraftShelf 已运行则唤醒前置主窗口并传递链接；未运行时冷启动接管，避免多开冲突与数据库锁竞争。
4. **启动默认应用询问**：启动完成且不干扰新手引导/当前传入的深链任务时，若检测到协议未接管或便携版路径已变更（且用户未选择不再提示），主动弹窗询问是否设为默认下载应用，允许分别勾选 `modrinth://` 与 `curseforge://`。
5. **应用内链接导入**：在侧边栏、资源市场顶部以及欢迎页提供「通过链接导入」入口，且在资源市场搜索框粘贴受支持链接时可直接识别并触发解析。
6. **全资源类型支持**：统一支持两大平台的：
   - **模组 (`mod`)**：下载、前置依赖递归检查与安装到指定预设 / 游戏版本 / 中央库。
   - **整合包 (`modpack`)**：版本选择、下载 `.mrpack` 或 CurseForge `.zip` 至临时缓存并无缝转交现有 `ImportModal`（一键部署游玩 / 仅导入预设）。
   - **光影 (`shader`)**：下载安装至目标游戏版本的 `shaderpacks/`。
   - **材质包 (`resourcepack`)**：下载安装至目标游戏版本的 `resourcepacks/`。
   - **数据包 (`datapack`)**：下载安装至目标游戏版本下所选存档的 `saves/<world>/datapacks/` 或版本全局 `datapacks/` 目录。

### 非目标（Non-Goals）
- 不实现浏览器扩展或油猴脚本拦截 `https://` 网页普通下载按钮（浏览器接管依赖网站原生的 `modrinth://` / `curseforge://` 协议链接，网页 `https://` 链接通过应用内链接导入或粘贴处理）。
- 不实现后台剪贴板常驻轮询监控（避免隐私顾虑与误触发）。
- 不支持服务端插件（`plugin`）安装（遇到时展示项目卡片并清晰提示不支持，提供跳转原站按钮）。
- 不注册本地 `.mrpack` 文件双击关联（属于本地文件关联而非链接接管，可后续独立扩展）。
- 本期不实现 macOS / Linux 平台协议注册（非 Windows 平台优雅降级为 `unsupported_os`，但应用内链接导入全平台可用）。
- 本期不修改 NSIS 安装包卸载脚本（协议接管与备份还原统一由应用内管理，避免改动现有 CI/NSIS 打包流程；如便携版移动或重装后出现路径失效，启动时通过 `registered_stale` 自动提醒更新或取消）。

### 反目标（Anti-Goals）
- **绝不静默覆盖其他启动器的协议注册**：未经用户明确确认不得写入注册表。
- **绝不绕过安全校验或静默落盘**：来自浏览器深链的任何下载都必须经过用户弹窗确认，且复用 `expected_file` + 域名白名单 + 哈希/大小/ZIP 头校验，不直接信任链接本身拼出的下载地址。
- **绝不泄露 CurseForge API Key**：仅发往 `api.curseforge.com`，绝不随重定向转发至第三方域名。

---

## 2. 方案对比与选型

| 方案 | 做法摘要 | 权衡与取舍 |
| :--- | :--- | :--- |
| **方案 A（已选定）**：`winreg` 用户级可控注册 + 单实例唤醒 + 统一确认流 | 直接用现有 `winreg` 读写 `HKCU\Software\Classes\{modrinth,curseforge}`；配合 `tauri-plugin-single-instance` 转发参数；解析后复用增强版详情弹窗与现有 `ImportModal`。 | 便携版与安装版统一免提权；能准确检测原有占用者并支持无损还原；多一次确认弹窗但能选目标预设/版本、检前置，安全性最高。 |
| **方案 B**：官方 `tauri-plugin-deep-link` 托管 | 通过 `tauri.conf.json` 与 `tauri-plugin-deep-link` 注册协议。 | 跨平台样板少，但 Windows 上仅做简单覆写，无法识别当前接管者（Modrinth App / CurseForge App 等），也无法关闭时自动还原原程序，不符合安全无损接管诉求。 |
| **方案 C**：后台静默直下 | 收到协议链接后不弹窗，直接写入默认预设或默认根目录。 | 少点一次确认，但极易把模组下错 MC 版本/加载器，整合包无法选安装目录与模式，且网页任意触发协议即落盘风险过高。 |

用户已明确选定 **方案 A**，并确认：
1. 同时支持 **Modrinth 与 CurseForge 双平台**，以及 **模组、整合包、光影、材质包、数据包**。
2. **启动时询问是否设为默认接管应用**（可勾选协议，可选择不再提示）。

---

## 3. 架构与详细设计

### 3.1 Windows 协议注册与状态管理（`src-tauri/src/core/protocol_handler.rs`）

#### 支持协议列表
- `modrinth`（描述：`URL:Modrinth Protocol`）
- `curseforge`（描述：`URL:CurseForge Protocol`）

#### 注册表结构（仅 `#[cfg(windows)]`）
- 键路径：`HKCU\Software\Classes\<scheme>`
  - `(Default)` = `"URL:Modrinth Protocol"` / `"URL:CurseForge Protocol"`
  - `"URL Protocol"` = `""`
  - `DefaultIcon\(Default)` = `"\"<current_exe>\",0"`
  - `shell\open\command\(Default)` = `"\"<current_exe>\" \"%1\""`

#### 状态模型 `ProtocolHandlerStatus`
```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolHandlerStatus {
    pub scheme: String,                   // "modrinth" | "curseforge"
    pub state: String,                    // "registered_current" | "registered_stale" | "owned_by_other" | "unregistered" | "unsupported_os"
    pub current_command: Option<String>,  // 当前注册表 shell\open\command 值
    pub owner_label: Option<String>,      // 友好名称：CraftShelf / Modrinth App / CurseForge / Prism Launcher / 可执行文件名
    pub has_backup: bool,                 // SQLite 中是否保存了原接管程序备份
    pub backup_owner_label: Option<String>,
}
```
- **归属识别规则**：从 `shell\open\command` 解析首个可执行文件路径（剥离引号，处理大小写与 `\\?\` 前缀）：
  - 与 `std::env::current_exe()` 规范化后相等 → `registered_current`。
  - 不相等，但文件名（小写）等于 `craftshelf.exe`（或与当前 exe 文件名相同且父目录不同）→ `registered_stale`（便携版移动目录场景）。
  - 其他路径 → `owned_by_other`，根据可执行文件名/路径识别常见启动器友好名（`modrinth` → `Modrinth App`，`curseforge` → `CurseForge`，`prismlauncher` → `Prism Launcher`，`hmcl` → `HMCL`，`pcl` → `PCL2`，`atlauncher` → `ATLauncher`，其余展示 exe 文件名）。
  - 键不存在或无命令 → `unregistered`。

#### 注册、更新与还原逻辑
- **注册 `register_protocol_handler(db, scheme)`**：
  1. 读取当前注册表状态。
  2. 若当前为 `owned_by_other` 且尚未保存备份（或需更新备份），将原 `command`、`DefaultIcon`、`(Default)` 原子写入 SQLite `settings` 表的：
     - `protocol_backup_<scheme>_command`
     - `protocol_backup_<scheme>_icon`
     - `protocol_backup_<scheme>_desc`
  3. 写入 `HKCU\Software\Classes\<scheme>` 指向当前 `current_exe()`。
  4. 返回最新 `ProtocolHandlerStatus`。
- **取消接管 `unregister_protocol_handler(db, scheme)`**：
  1. 读取当前注册表状态。
  2. 仅当当前状态为 `registered_current` 或 `registered_stale` 时操作注册表（若已为 `owned_by_other`，不改动注册表，仅清理本地备份键并返回最新状态）。
  3. 若 SQLite 存在备份的 `command`：写回原 `command`（以及备份的 `icon` / `desc`），再清空备份键。
  4. 若无备份：递归删除 `HKCU\Software\Classes\<scheme>`。
  5. 返回最新 `ProtocolHandlerStatus`。
- **启动提示抑制配置与 `registered_stale` 例外**（架构决定）：
  - SQLite `settings` 键：`protocol_prompt_dismissed`（`"true"` / `"false"`，默认 `false`），暴露在 `AppConfig.protocol_prompt_dismissed: bool` 中，同时提供命令 `set_protocol_prompt_dismissed(dismissed: bool)`。
  - 当用户在启动提示弹窗中点击「设为默认接管」（哪怕只勾选了其中 1 个协议、故意不勾选另一个）或点击「不再提示」时，均写入 `protocol_prompt_dismissed = true`，避免每次启动反复打扰；用户在设置页手动点击「取消接管」时不会重新开启启动打扰。
  - **失效路径例外**：只要检测到任一协议处于 `registered_stale`（说明用户此前已启用 CraftShelf 接管，但便携版目录被移动导致 Windows 协议路径失效），即使 `protocol_prompt_dismissed == true`，每次启动仍会弹出轻量的「更新默认接管路径」提示（本会话仅一次），确保已接管的协议不会悄悄损坏。

---

### 3.2 单实例唤醒与深链分发（`src-tauri/src/lib.rs`）

1. **引入 `tauri-plugin-single-instance = "2"`**：
   - 在 `tauri::Builder::default()` 最前端注册 `.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| { ... }))`。
   - 当第二实例启动（例如浏览器执行 `"CraftShelf.exe" "modrinth://..."`）：
     - 在 `argv.iter().skip(1)` 中提取首个以 `modrinth://` 或 `curseforge://` 开头的参数（大小写不敏感）。
     - 无论是否带深链，都将主窗口 `unminimize()`、`show()`、`set_focus()`。
     - 若提取到受支持协议 URL：写入 `AppState.pending_deep_links: Arc<Mutex<VecDeque<String>>>` 并立即向前端 emit 事件 `deep-link-received`（payload 为 `String`）。
2. **冷启动参数捕获**：
   - 在 `.setup()` 中检查 `std::env::args().skip(1)`，若存在受支持协议 URL，压入 `AppState.pending_deep_links`。
3. **无竞态拉取机制**：
   - 前端挂载完成并注册 `deep-link-received` 监听器后，主动调用 `take_pending_deep_links()` 取走冷启动或挂载前缓存的所有待处理链接；同时事件监听器里接收的链接也要与队列去重（策略：**后端事件触发时直接携带 URL，仅在前端尚未就绪时依赖队列** — 更简洁无竞态的做法：引入 `frontend_ready: AtomicBool` 或由前端收到事件后直接处理、冷启动只放队列不提前 emit；具体地，冷启动只入队不 emit，二次唤醒若 `frontend_ready == true` 则 emit，否则入队，前端挂载后调用 `take_pending_deep_links()` 时把 `frontend_ready` 置 `true` 并一次性返回队列，彻底避免重复消费和丢失）。

---

### 3.3 统一链接解析器（`src-tauri/src/core/link_resolver.rs`）

#### 第一阶段：纯本地 URI 解析 `parse_external_link(raw: &str)`
支持前后空白与尖括号/引号清理，统一解析为 `ParsedExternalLink`：

| 平台 | 支持格式 | 解析结果 |
| :--- | :--- | :--- |
| Modrinth 协议 | `modrinth://project/<id_or_slug>[/version/<ver>]`<br>`modrinth://{mod\|modpack\|shader\|resourcepack\|datapack\|plugin}/<id_or_slug>[/version/<ver>]`<br>`modrinth://version/<version_id>`<br>`modrinth://install?...`（兼容 `project`/`slug`/`version`/`i`/`v` 查询参数） | `source = "modrinth"`，提取 `project_ref`、`version_hint`、`type_hint` |
| Modrinth 网页 | `https://modrinth.com/{mod\|modpack\|shader\|resourcepack\|datapack\|plugin\|project}/<id_or_slug>[/version/<ver>]`（兼容尾部 `/versions`、`/changelog`、`/gallery`、查询串、锚点） | 同上 |
| Modrinth CDN | `https://cdn.modrinth.com/data/<project_id>/versions/<version_id>/<filename>` | `source = "modrinth"`，`project_ref = project_id`，`version_hint = version_id` |
| CurseForge 协议 | `curseforge://install?addonId=<id>[&fileId=<id>]`（参数名大小写不敏感，兼容 `projectId`） | `source = "curseforge"`，`project_id = id`，`file_id = optional id` |
| CurseForge 网页 | `https://[www.\|legacy.]curseforge.com/minecraft/{mc-mods\|modpacks\|shaders\|texture-packs\|data-packs\|customization}/<slug>[/(files\|download)/<file_id>]`<br>`https://[www.\|legacy.]curseforge.com/projects/<id_or_slug>[/(files\|download)/<file_id>]` | `source = "curseforge"`，提取 `project_id` 或 `slug` + `class_id_hint` + 可选 `file_id` |

输入安全校验：
- 仅接受白名单 scheme（`modrinth`, `curseforge`, `https`, `http` 且仅限 `modrinth.com` / `cdn.modrinth.com` / `curseforge.com` 及其明确子域）。
- 提取的 `id` / `slug` / `version_hint` 做字符白名单校验（禁止 `/`, `\`, `..`, 控制字符，限制合理最大长度），URL 百分号解码后再校验，防止路径穿越和 API 路径注入。

#### 第二阶段：平台 API 解析 `resolve_external_link(db, raw_url)`
返回结构 `ResolvedExternalLink`：
```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedExternalLink {
    pub raw_url: String,
    pub source: String,                        // "modrinth" | "curseforge"
    pub project: Option<MarketProject>,        // 若需配置 CF Key 则为 None
    pub pinned_version: Option<MarketVersionFile>, // 链接明确指向某版本/文件时预拉取
    pub pinned_version_id: Option<String>,
    pub supported: bool,                       // false 例如 Modrinth plugin 或不支持的 CF classId
    pub unsupported_reason: Option<String>,
    pub needs_curseforge_key: bool,            // true 时前端引导配置 CurseForge API Key 后重试
}
```
解析流程：
- **Modrinth**：
  1. 若仅有 `version_id`（`modrinth://version/<id>`）：请求 `GET /v2/version/{id}` 得到 `project_id` 与 `pinned_version`，再请求 `GET /v2/project/{project_id}` 构造 `MarketProject`（`parse_modrinth_project` 需补齐 `modpack`、`datapack`、`plugin` 的 `page_url` 路径段与作者名；注：`/v2/project/{id}` 不直接含 `author` 字符串，可顺带查一次 `GET /v2/project/{id}/members` 取 owner 用户名，失败则优雅回退为空或 `"Modrinth"`，不阻塞主流程）。
  2. 若已有 `project_ref`（slug 或 ID）：请求 `GET /v2/project/{project_ref}` 构造 `MarketProject`；若带 `version_hint`，请求 `GET /v2/project/{actual_id}/version/{version_hint}`（Modrinth v2 原生同时支持 version ID 和 version number！）构造 `pinned_version`。
  3. **Modrinth 数据包与双形态项目分类规则**（架构决定，因 Modrinth v2 API 中纯数据包和双形态项目如 Terralith/Tectonic 的 `project_type` 往往仍返回 `"mod"` 且在 `loaders` 中包含 `"datapack"`）：
     - 在 `parse_modrinth_hit` 的 `known_loaders` 中加入 `"datapack"`，且在 `get_modrinth_versions` 中允许按 `loader = "datapack"` 过滤。
     - 若存在 `pinned_version` 且其 `loaders` 仅包含 `"datapack"`（不含 `fabric`/`forge`/`neoforge`/`quilt`），归一化为 `"datapack"`。
     - 否则，若项目的 `loaders` 仅包含 `"datapack"`，归一化为 `"datapack"`。
     - 若项目同时包含 `"datapack"` 与模组加载器（双形态项目）：保留可用模式信息（`supports_datapack_mode = true`），若链接带有 `type_hint == "datapack"`（如 `https://modrinth.com/datapack/terralith` 或 `modrinth://datapack/terralith`）则默认以 `"datapack"` 模式打开，否则默认以 `"mod"` 模式打开，并在弹窗内允许用户一键切换「作为模组安装 / 作为数据包安装」（切换时联动刷新版本列表的 loader 过滤与目标选择器）。
  4. 根据归一化后的 `project.project_type` 判断 `supported`：`mod` / `modpack` / `shader` / `resourcepack` / `datapack` 为 `true`，`plugin` 等其他类型为 `false` 并附清晰中文提示。
- **CurseForge**：
  1. 读取已配置的 CurseForge API Key；若未配置，不报错崩溃，而是返回 `needs_curseforge_key: true`（前端直接渲染配置 Key 引导卡片，配好立即自动重试同一链接）。
  2. 若已有数字 `project_id`：请求 `GET /v1/mods/{project_id}`；若仅有 `slug`：请求 `GET /v1/mods/search?gameId=432&slug={slug}[&classId={hint}]`（若带 `classId` 无结果则去掉 `classId` 回退一次），在返回数组中精确匹配 `slug`（大小写不敏感）。
  3. 根据返回对象的 `classId` 映射真实 `project_type`：
     - `6` → `"mod"`
     - `4471` → `"modpack"`
     - `6552` → `"shader"`
     - `12` → `"resourcepack"`
     - `6945` → `"datapack"`
     - 其他 → `supported = false`，附清晰提示（如世界存档/服务端插件暂不支持自动安装）。
  4. 若带 `file_id`：请求 `GET /v1/mods/{project_id}/files/{file_id}`，沿用现有 `parse_curseforge_versions` 与 `curseforge_cdn_fallback`（`edge.forgecdn.net` 回退策略，与现有市场/整合包保持一致）构造 `pinned_version`；若 CDN 实际下载失败（如 403/404 受限），下载阶段抛出明确提示，用户可直接点弹窗内的「原站页面」在浏览器下载。

---

### 3.4 扩展安装与整合包下载接力

#### A. 数据包（`datapack`）安装支持（`src-tauri/src/core/marketplace.rs` + `commands/market.rs`）
- 新增辅助命令 `list_version_saves(version_dir: String) -> AppResult<Vec<WorldSaveInfo>>`：
  - 安全校验 `version_dir`（复用 `valid_dir`），扫描 `<version_dir>/saves/` 下的子目录（过滤符号链接与非目录，优先检查含 `level.dat` 的真实存档目录），返回 `{ folderName, path, hasLevelDat }` 列表。
- 扩展 `InstallMarketItemRequest` 增加可选字段 `target_save_name: Option<String>`（`#[serde(default)]` 向后兼容）。
- 扩展 `validate_install` 与 `install_single`：
  - 当 `project_type == "datapack"`：
    - 校验文件扩展名为 `.zip`（避免误把双形态项目的 `.jar` 模组包放进 `datapacks/`）。
    - 校验 `target_version_dir`。
    - 若提供 `target_save_name`（校验不含路径分隔符、`..`、控制字符，且不是符号链接）：写入 `<version_dir>/saves/<target_save_name>/datapacks/<file_name>`。
    - 若未提供 `target_save_name`：写入 `<version_dir>/datapacks/<file_name>`（全局数据包目录，适用于 OpenLoader / Paxi 或尚未创建存档时先落盘）。
    - 同样执行 `canonicalize().starts_with(&base)` 路径越界检查与同卷暂存原子替换。
- 同时扩展 `parse_modrinth_hit`、`curseforge_class_id` 等函数正确映射 `"modpack"`、`"datapack"` 的 `page_url` 与 `classId`。

#### B. 远程整合包下载并转交 `ImportModal`（`src-tauri/src/core/marketplace.rs` + `commands/market.rs`）
- 新增命令 `download_market_modpack(app, state, req: DownloadMarketModpackRequest) -> AppResult<ModpackPreview>` 与取消支持（复用或独立的 `market_modpack_download_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>`，并允许 `cancel_market_modpack_download`）：
  ```rust
  #[derive(Debug, Clone, Serialize, Deserialize)]
  #[serde(rename_all = "camelCase")]
  pub struct DownloadMarketModpackRequest {
      pub source: String,        // "modrinth" | "curseforge"
      pub project_id: String,
      pub version_id: String,
      pub file_name: String,
      pub download_url: String,
  }
  ```
- 实现要点：
  1. 扩展文件名校验（新增 `validate_modpack_filename`，允许 `.mrpack` 与 `.zip`，原有 `validate_filename` 保持仅 `.jar`/`.zip` 以不影响模组/光影/材质安全边界）。
  2. 调用 `expected_file`（支持 `.mrpack`/`.zip` 校验分支）绑定上游 API 返回的精确大小与 SHA-512 / SHA-1 / MD5 哈希。
  3. 复用流式下载逻辑（加入取消标志检查，上限放宽/对齐整合包实际体积，如复用 `MAX_DOWNLOAD` 512 MiB，实时 emit `task-progress` 事件），下载至 `<data_dir>/tmp_modpacks/<uuid>/<file_name>`（不使用退出即删的 `TaskDir`，因为接下来 `ImportModal` 的 `install_modpack` 仍需读取该文件）。
  4. 下载与校验完成后，调用现有 `modpack::installer::preview_modpack(&db, &storage, &dest_path)`，直接返回 `ModpackPreview`！
  5. 启动清理：在 `lib.rs` 的 `.setup()` 中调用 `cleanup_stale_tmp_modpacks(&storage)`，删除 `<data_dir>/tmp_modpacks` 下超过 24 小时或上次残留的临时目录，防止磁盘占用增长。
- **获取整合包版本列表**：现有 `get_market_project_versions` 对 Modrinth 和 CurseForge 的整合包同样生效（Modrinth `/v2/project/{id}/version` 返回 `.mrpack` 文件，CurseForge `/v1/mods/{id}/files` 返回 `.zip` 整合包文件；只需在 `get_modrinth_versions` / `get_curseforge_versions` 中当 `project_type` 非 `mod` 时不传 `loader` 或允许整合包按 MC/loader 过滤，并在 `ProjectDetailModal` / 链接弹窗中默认对 `modpack` 展示所有兼容版本）。

---

### 3.5 前端交互与组件设计

#### 1. 全局状态（`src/store/useAppStore.ts`）
新增轻量状态与方法：
- `protocolStatuses: ProtocolHandlerStatus[]`
- `showLinkImportModal: boolean`
- `activeExternalLink: ResolvedExternalLink | null`（当前已解析待确认安装的外部链接项目）
- `resolvingExternalUrl: string | null`（正在解析的 URL，用于展示加载态或防重复）
- `showProtocolPrompt: boolean`（启动默认应用询问弹窗）
- `openLinkImportModal()` / `closeLinkImportModal()`
- `handleExternalLink(rawUrl: string)`：调用 `api.resolveExternalLink(rawUrl)`，成功后设置 `activeExternalLink`（同时自动关闭 `LinkImportModal`）；失败则 Toast 提示清晰原因。
- `refreshProtocolStatuses()` / `registerProtocol(scheme)` / `unregisterProtocol(scheme)` / `dismissProtocolPrompt(permanent: boolean)`

#### 2. 应用内入口（链接导入）
- **侧边栏 (`Sidebar.tsx`)**：在「导入整合包」附近或快捷操作区新增「链接导入」按钮（Link2 图标），随时可点开。
- **资源市场 (`DiscoverView.tsx`)**：
  - 搜索栏旁增加「链接导入」快捷按钮。
  - 当用户在资源市场搜索框粘贴或输入以 `modrinth://`、`curseforge://`、`https://modrinth.com/`、`https://cdn.modrinth.com/`、`https://www.curseforge.com/`、`https://curseforge.com/`、`https://legacy.curseforge.com/` 开头的链接并回车时，自动走 `handleExternalLink(query)` 而不是把它当普通关键字搜索！
- **欢迎空状态 (`App.tsx`)**：在快捷操作提示里补充说明也支持链接导入与浏览器协议接管。

#### 3. 链接导入弹窗（`src/components/modals/LinkImportModal.tsx`）
- 单行/多行防错粘贴输入框，占位提示给出常见链接示例（`modrinth://...`、`https://modrinth.com/mod/...`、`https://modrinth.com/modpack/...`、`curseforge://...`、`https://www.curseforge.com/...`）。
- 自动检测剪贴板？不自动静默读，但支持普通 `Ctrl+V` 粘贴与即时格式识别徽章（如识别为「Modrinth 模组/整合包链接」「CurseForge 链接」）。
- 底部显示一条简洁的协议接管状态提示：若 `modrinth://` 或 `curseforge://` 尚未注册，提供快捷跳转「设置 → 下载与服务」或一键启用。

#### 4. 统一外部链接安装弹窗（增强 `ProjectDetailModal.tsx` + 独立包装或整合包分支）
为了避免重复维护一套复杂的版本选择 + 递归依赖 UI，把目标选择器抽离/复用并增强 `ProjectDetailModal.tsx`：
- **弹窗内目标切换**：新增可选 `allowTargetSwitch?: boolean`（从链接进入时为 `true`，从资源市场进入时也可使用或保持当前行为），让用户在弹窗顶部直接切换安装目标（预设 / 游戏版本 / 中央仓库），切换目标时自动联动筛选条件（但若 `initialVersionId` 存在，优先锁定并展示该版本，不因筛选把它藏掉）。
- **版本预选 (`initialVersionId?: string | null` + `pinnedVersion?: MarketVersionFile | null`)**：
  - 若链接指定了具体版本，即使列表前 30 条里不含该历史版本，也把 `pinnedVersion` 置顶合入列表并高亮标记「链接指定版本」，默认选中它。
- **数据包 (`datapack`) 目标存档选择**：
  - 当 `project.projectType === "datapack"` 时，在目标游戏版本下方展示「目标存档」下拉框（列出该版本 `saves/` 下的世界列表 + 选项「全局数据包目录 (`datapacks/`)」），若该版本尚无存档则默认选中全局目录并附一句说明。
- **整合包 (`modpack`) 模式**：
  - 复用同样的项目头部（图标、名称、作者、下载量、平台徽章、原站页面/MC百科链接）与版本列表（显示 MC 版本、加载器徽章、发布类型、文件大小）。
  - 不显示模组前置依赖面板，底部主按钮为「下载并导入整合包」（带进度条与取消按钮）。
  - 点击后调用 `api.downloadMarketModpack(...)`，完成后直接 `set({ pendingModpackPreview: preview })` 并关闭本弹窗，无缝弹出 CraftShelf 现有的 `ImportModal` 完成一键部署游玩或仅导入预设！
- **CurseForge Key 缺失态**：
  - 若 `activeExternalLink.needsCurseforgeKey === true`，弹窗内直接复用现有的 `<CurseForgeKeyField />` 组件提示配置免费 API Key，保存成功后提供「立即重新解析该链接」按钮（或自动重试）。
- **不支持的项目类型态**：
  - 若 `activeExternalLink.supported === false`，展示项目基本信息 + 原因说明 +「在浏览器中打开」按钮。

#### 5. 启动询问弹窗（`src/components/modals/ProtocolPromptModal.tsx`）
- 触发时机（在 `App.tsx` 中监听）：
  - `initialized === true`
  - `onboardingMode === "none"`（绝不打断新手配置向导或功能导览）
  - 当前没有正在处理的传入深链（`!activeExternalLink && !resolvingExternalUrl`）
  - 本会话尚未弹窗询问过
  - 满足以下任一条件：
    1. 存在任一协议处于 `registered_stale`（便携版路径已变更，**无视 `protocol_prompt_dismissed`** 主动提醒更新路径）；或
    2. `!config.protocolPromptDismissed` 且存在至少一个协议不是 `registered_current`（即 `unregistered` 或 `owned_by_other`）。
- 展示内容：
  - 标题：若存在 `registered_stale` 显示「更新 CraftShelf 默认链接接管路径」，否则显示「将 CraftShelf 设为默认下载应用？」。
  - 列出 `modrinth://` 与 `curseforge://` 两个协议的复选框与当前状态徽章（未注册与旧路径默认勾选；已被 Modrinth App / CurseForge App 等其他程序占用的协议默认不勾选并显式提示「当前由 XX 接管，勾选开启将自动备份，随时可在设置中一键还原」）。
  - 按钮：「设为默认接管」（注册所选协议并写入 `protocol_prompt_dismissed = true`）、「暂不设置」（仅本次关闭）、「不再提示」（写入 `protocol_prompt_dismissed = true`）。

#### 6. 设置页扩展（`SettingsModal.tsx` →「下载与服务」Tab）
在 CurseForge API Key 配置区块下方新增「浏览器链接接管」区块：
- 分别展示 `modrinth://` 与 `curseforge://` 两张紧凑状态卡片：
  - 状态徽章：`已接管`（绿色）/ `路径已变更`（琥珀色）/ `由 XX 接管`（中性/提示色）/ `未启用`
  - 操作按钮：
    - 未启用 / 由其他程序接管 →「接管协议」
    - 路径已变更 →「更新路径」+「取消接管」
    - 已接管 →「取消接管」（若有备份则文案提示「取消并还原 XX」）
- 底部开关：「启动时检查并询问设为默认下载应用」（绑定 `protocol_prompt_dismissed` 的反值）。

---

## 4. 数据与接口清单

### 新增后端 Tauri Commands（注册于 `src-tauri/src/lib.rs`）
1. `get_protocol_handler_statuses() -> AppResult<Vec<ProtocolHandlerStatus>>`
2. `register_protocol_handler(scheme: String) -> AppResult<ProtocolHandlerStatus>`
3. `unregister_protocol_handler(scheme: String) -> AppResult<ProtocolHandlerStatus>`
4. `set_protocol_prompt_dismissed(dismissed: bool) -> AppResult<AppConfig>`
5. `take_pending_deep_links() -> AppResult<Vec<String>>`
6. `resolve_external_link(url: String) -> AppResult<ResolvedExternalLink>`
7. `list_version_saves(version_dir: String) -> AppResult<Vec<WorldSaveInfo>>`
8. `download_market_modpack(req: DownloadMarketModpackRequest) -> AppResult<ModpackPreview>`
9. `cancel_market_modpack_download() -> AppResult<bool>`

### 新增后端事件
- `deep-link-received`：payload 为 `String`（协议 URL）。

### 现有结构体扩展（向后兼容）
- `AppConfig`：新增 `protocol_prompt_dismissed: bool`（前端 `src/types/index.ts` 同步添加）。
- `InstallMarketItemRequest`：新增 `#[serde(default)] pub target_save_name: Option<String>`。
- `AppState`：新增 `pending_deep_links`、`frontend_ready`、`market_modpack_download_cancel`。

---

## 5. 测试与验证策略

1. **Rust 单元测试**：
   - `link_resolver` 全格式解析测试：Modrinth 所有 `modrinth://` 变体、网页链接（含 `/version/`、`/versions`、query、hash）、CDN 链接；CurseForge `curseforge://install?addonId=...&fileId=...`、网页各分区（`mc-mods`、`modpacks`、`shaders`、`texture-packs`、`data-packs`、`projects`）、`legacy.curseforge.com`；以及非法/恶意 URL 拒绝测试（路径穿越、未知域名、非白名单协议）。
   - `protocol_handler` 命令行解析与归属识别测试（带引号路径、无引号路径、大小写、`\\?\` 前缀、便携版旧路径识别、已知启动器名称识别）。
   - `validate_modpack_filename` 与 `datapack` 目标路径校验测试（拒绝 `..`、路径分隔符、符号链接）。
   - `AppConfig` 序列化与 `protocol_prompt_dismissed` 持久化测试。
2. **前后端构建与类型校验**：
   - `cargo test`（在 `src-tauri` 下全部通过）
   - `npm run build`（`tsc --noEmit && vite build` 零错误）

---

## 6. 留给实现阶段的合理决定（Left to the Builder）

以下实现细节可由开发者在不违背上述设计的前提下自主决策：
- `tauri-plugin-single-instance` 的精确版本号与 `Cargo.toml` 集成写法（以及单实例二次唤醒的去重/节流细节）。
- 整合包版本列表每页展示条数、默认排序方式与缓存目录具体命名细节。
- UI 图标、间距与 Tailwind 样式类，遵循现有 `SettingsModal`、`ProjectDetailModal`、`ImportModal` 的设计语言与 CSS 变量。
- 启动提示中“已被其他程序占用”协议的默认勾选策略（见 builder-check 如有疑问再确认，否则按安全原则：未注册与旧路径默认勾选，已被其他程序占用默认不勾选、由用户主动勾选接管）。
