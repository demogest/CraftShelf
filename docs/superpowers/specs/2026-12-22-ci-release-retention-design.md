# CI Release 历史版本保留与自动滚动清理设计

## 目标与背景

当前 [windows.yml](../../../.github/workflows/windows.yml) 的 `publish-ci` 任务将所有 CI 构建覆写到单一的 `ci-latest` 预发布并删除旧版安装包，导致用户无法在 GitHub Releases 页面按版本回退。

本设计改为**每次 CI 构建发布独立的不可变 Pre-release**，保留 `ci-latest` 作为自动更新器固定入口指针，并**自动滚动保留最近 10 个历史 CI 版本**。

## 关键约束

1. **旧客户端零升级兼容**：已安装的客户端在 CI 通道固定拉取 `releases/download/ci-latest/update-manifest.json`（见 `src-tauri/src/core/updater_config.rs`），下载安装包时按清单内 `manifest.tag` 拼接 `releases/download/<manifest.tag>/<filename>`（见 `src-tauri/src/core/app_updater.rs`）。
2. **标签命名安全**：
   - 不能以 `v` 开头（避免触发 `on.push.tags: ["v*"]` 正式版流水线，避免干扰 `scripts/check-ci-release-trigger.mjs` 和 `scripts/generate-changelog.mjs` 的 `v*` 基线检测）。
   - 不能包含 `/`、`\`、`..` 或空白（客户端 `verify_manifest_envelope` 会拒绝此类标签）。
   - 因此采用 `ci-v<ci_version>`（例如 `ci-v1.2.3-ci.3.ga8fc4b1`）。
3. **非目标**：不改变正式版（`v*`）发布流程，不修改客户端更新弹窗 UI 或自动更新拉取地址。

## 方案对比与决策

| 方案 | 做法 | 权衡 | 结论 |
|---|---|---|---|
| 方案一 | 每个 CI 版本发布独立不可变 Pre-release（`ci-v<ci_version>`），`ci-latest` 仅保留 `update-manifest.json` 与指向最新版本的说明；自动清理超出最近 10 个的旧版本 | 回退最清晰、无双份大文件、消除跨文件撕裂读窗口、旧客户端无缝兼容 | **采用** |
| 方案二 | 独立 Pre-release + `ci-latest` 同时保留最新版安装包 | 每次上传双份大文件，且最新版在列表重复展示 | 放弃 |
| 方案三 | 仅保留单个 `ci-latest` 但不删旧附件 | 所有版本堆在单一附件列表难查找，且旧版 Changelog 与校验和仍被覆盖 | 放弃 |

## 具体设计

### 1. 签名更新清单指向版本化标签
- 在 `.github/workflows/windows.yml` 的 `sign-and-package` 步骤中，CI 渠道传入 `generate-update-manifest.mjs` 的 `--tag` 由 `ci-latest` 改为 `ci-v<effective_version>`。
- 生成的 `update-manifest.json` 中：
  - `tag`: `ci-v<ci_version>`
  - `channel`: `ci`
  - `releaseUrl`: `https://github.com/<repo>/releases/tag/ci-v<ci_version>`
  - 资产 SHA-256 与文件名均对应 `ci-v<ci_version>` 下的不可变产物。

### 2. 两阶段发布与 `ci-latest` 轻量指针
在 `publish-ci` 中按顺序执行（仍保持 `concurrency.group: windows-publish-ci-...` 串行）：
1. **发布不可变版本 Pre-release（`ci-v<ci_version>`）**：
   - 使用 `--prerelease`、`--target "$TARGET_SHA"`、标题 `CraftShelf CI v<ci_version>`、正文 `release-meta/release-notes.md`，上传完整 `assets/*`（NSIS 安装包、便携 ZIP、SBOM、`update-manifest.json`、`SHA256SUMS.txt`）。
   - 若同一提交重试导致该 tag 已存在，使用 `--clobber` 覆盖上传并更新标题与说明，保证幂等。
2. **更新 `ci-latest` 指针**：
   - 仅在第 1 步成功后执行。将 `ci-latest` 标签移动到 `$TARGET_SHA`，仅上传 `assets/update-manifest.json`（`--clobber`）。
   - 更新 `ci-latest` 标题为 `CraftShelf CI Latest (v<ci_version>)`，正文明确说明此条为 CI 自动更新通道指针，附上当前版本 `ci-v<ci_version>` 链接及本次更新摘要。
   - 清理 `ci-latest` 上除 `update-manifest.json` 外的历史遗留附件（一次性清除迁移前挂载的旧 `.exe`/`.zip`/SBOM/`SHA256SUMS.txt`）。

### 3. 自动滚动保留最近 10 个 CI 版本
新增零依赖脚本 `scripts/prune-ci-releases.mjs`（附 `scripts/__tests__/prune-ci-releases.test.mjs` 单元测试）：
- 通过 GitHub Releases API 分页列出仓库 Release，仅筛选满足全部条件的条目：
  - `prerelease === true` 且 `draft === false`
  - `tag_name` 严格匹配 `/^ci-v\d+\.\d+\.\d+-ci\.\d+\.g[0-9a-f]+$/i`
  - 绝不匹配 `ci-latest`、任何 `v*` 正式版或其他手动预发布。
- 按 `published_at || created_at` 降序（同时间戳按 `id` 降序）排序，固定保留最新 `--keep 10` 个，且始终强制保护本次刚发布的 `--keep-tag ci-v<ci_version>`。
- 对超出 10 个的旧版本，依次删除对应的 GitHub Release 及其对应的 Git 标签（`refs/tags/<tag>`），避免留下孤立标签；单条清理失败记录告警但不回滚已发布成功的新版本。

### 4. 客户端纵深防御与文档同步
- **纵深防御（`src-tauri/src/core/app_updater.rs`）**：在 `validate_manifest_channel` 中将 Stable 通道对 `ci-latest` 标签的拒绝规则扩展为所有 `ci-` 前缀标签（含 `ci-v*`），并补充单元测试验证 CI 通道正常接收 `ci-v*` 标签。
- **文档同步**：更新 `docs/configuration.md`、`README.md`、`README_EN.md` 中对 `ci-latest` 与历史 CI 预发布保留策略的描述。
