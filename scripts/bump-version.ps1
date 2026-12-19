param(
    [Parameter(Position = 0)]
    [string]$Target = "",
    [switch]$DryRun,
    [switch]$Commit,
    [switch]$Tag,
    [switch]$Push,
    [switch]$Force,
    [string]$Root = "",
    [switch]$Help
)

$ErrorActionPreference = "Stop"

. (Join-Path $PSScriptRoot "common.ps1")

function Show-Usage {
    Write-Host @"
CraftShelf 一键版本号升级工具

用法:
  pwsh -File scripts/bump-version.ps1 <patch|minor|major|X.Y.Z[-pre]> [选项]

示例:
  pwsh -File scripts/bump-version.ps1 patch -DryRun
  pwsh -File scripts/bump-version.ps1 minor
  pwsh -File scripts/bump-version.ps1 0.2.0 -Commit -Tag
  pwsh -File scripts/bump-version.ps1 v0.2.0-beta.1 -Commit -Tag -Push

选项:
  -DryRun   预览目标版本、5 个待改文件及 Changelog 摘要，不写入任何文件
  -Commit   校验通过后仅暂存并提交 5 个版本文件 (chore(release): bump version to v<ver>)
  -Tag      自动启用 -Commit，并在提交后创建附注标签 v<ver>（写文件前先检查标签是否冲突）
  -Push     自动启用 -Commit 与 -Tag，将当前分支与标签推送到 origin（默认绝不推送）
  -Force    允许设置为相同或更低的 SemVer 版本号
  -Root     指定仓库根目录（默认自动定位当前仓库，主要用于隔离测试）
  -Help     显示本帮助信息
"@
}

if ($Help) {
    Show-Usage
    exit 0
}

if ([string]::IsNullOrWhiteSpace($Target)) {
    Show-Usage
    throw "请提供目标版本参数（patch / minor / major / 具体 SemVer 如 0.2.0 或 v0.2.0-beta.1）。"
}

$repoRoot = if ([string]::IsNullOrWhiteSpace($Root)) {
    Get-CraftShelfRepoRoot
} else {
    (Resolve-Path -LiteralPath $Root).Path
}
$isCustomRoot = -not [string]::IsNullOrWhiteSpace($Root)
$bumpMjs = Join-Path $PSScriptRoot "bump-version.mjs"

if (-not (Test-Path -LiteralPath $bumpMjs -PathType Leaf)) {
    throw "未找到核心脚本：$bumpMjs"
}

if (-not (Get-Command node -ErrorAction SilentlyContinue)) {
    throw "未检测到 Node.js，请先安装 Node.js 22+。"
}

# Switch implication rules
$doPush = [bool]$Push
$doTag = [bool]$Tag -or $doPush
$doCommit = [bool]$Commit -or $doTag

$versionFiles = @(
    "package.json",
    "package-lock.json",
    "src-tauri/tauri.conf.json",
    "src-tauri/Cargo.toml",
    "src-tauri/Cargo.lock"
)

Push-Location $repoRoot
try {
    # 1. Resolve & validate version plan BEFORE touching any files or git state
    $planArgs = @($bumpMjs, $Target, "--plan-json", "--root", $repoRoot)
    if ($Force) { $planArgs += "--force" }

    $planRaw = & node @planArgs
    if ($LASTEXITCODE -ne 0) {
        throw "版本号解析或校验失败。"
    }
    $plan = $planRaw | ConvertFrom-Json
    $targetVersion = [string]$plan.targetVersion
    $tagName = [string]$plan.tagName
    $commitMessage = "chore(release): bump version to $tagName"

    # 2. Git preflight checks BEFORE modifying any files
    $currentBranch = $null
    if ($doCommit -or $doTag -or $doPush) {
        if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
            throw "启用了 -Commit/-Tag/-Push，但未检测到 git 命令。"
        }

        & git rev-parse --is-inside-work-tree *> $null
        if ($LASTEXITCODE -ne 0) {
            throw "当前目录不是 Git 仓库，无法执行 -Commit/-Tag/-Push。"
        }

        if ($doTag) {
            & git rev-parse -q --verify "refs/tags/$tagName" *> $null
            if ($LASTEXITCODE -eq 0) {
                throw "Git 标签 $tagName 已存在！已中止操作（未修改任何文件）。"
            }
        }

        if ($doCommit -and -not $DryRun) {
            $staged = @(& git diff --cached --name-only)
            if ($LASTEXITCODE -ne 0) {
                throw "无法检查 Git 暂存区状态。"
            }
            $unrelatedStaged = @($staged | Where-Object {
                -not [string]::IsNullOrWhiteSpace($_) -and ($versionFiles -notcontains $_.Replace("\", "/"))
            })
            if ($unrelatedStaged.Count -gt 0) {
                throw "Git 暂存区包含与版本号无关的文件，为避免误提交已中止（未修改任何文件）：$($unrelatedStaged -join ', ')"
            }
        }

        if ($doPush) {
            $branchOut = (& git symbolic-ref --short -q HEAD 2>$null)
            if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($branchOut)) {
                throw "当前处于分离头指针（detached HEAD），无法执行 -Push。请先切换到分支后再试。"
            }
            $currentBranch = $branchOut.Trim()

            & git remote get-url origin *> $null
            if ($LASTEXITCODE -ne 0) {
                throw "未配置名为 origin 的远程仓库，无法执行 -Push。"
            }
        }
    }

    # 3. Execute dry-run or atomic write (+ check-version.ps1 verification with auto-rollback)
    $execArgs = @($bumpMjs, $Target, "--root", $repoRoot)
    if ($Force) { $execArgs += "--force" }
    if ($DryRun) {
        $execArgs += "--dry-run"
    } elseif (-not $isCustomRoot) {
        $execArgs += "--verify"
    }

    & node @execArgs
    if ($LASTEXITCODE -ne 0) {
        throw "版本更新或一致性校验失败，已回滚全部变更。"
    }

    if ($DryRun) {
        if ($doCommit -or $doTag -or $doPush) {
            Write-Host "`n[DryRun] 计划执行的 Git 操作：" -ForegroundColor Cyan
            if ($doCommit) {
                Write-Host "  1. git add -- $($versionFiles -join ' ')"
                Write-Host "  2. git commit -m `"$commitMessage`""
            }
            if ($doTag) {
                Write-Host "  3. git tag -a $tagName -m `"Release $tagName`""
            }
            if ($doPush) {
                Write-Host "  4. git push origin $currentBranch"
                Write-Host "  5. git push origin $tagName"
            }
        }
        return
    }

    # 4. Execute requested Git actions (never push unless -Push was explicitly passed)
    if ($doCommit) {
        Write-Host "`n正在暂存并提交 5 个版本文件..." -ForegroundColor Cyan
        & git add -- @versionFiles
        if ($LASTEXITCODE -ne 0) { throw "git add 失败，退出码 $LASTEXITCODE" }

        & git commit -m $commitMessage
        if ($LASTEXITCODE -ne 0) { throw "git commit 失败，退出码 $LASTEXITCODE" }
        Write-Host "已创建提交：$commitMessage" -ForegroundColor Green
    }

    if ($doTag) {
        & git tag -a $tagName -m "Release $tagName"
        if ($LASTEXITCODE -ne 0) { throw "git tag 创建失败，退出码 $LASTEXITCODE" }
        Write-Host "已创建附注标签：$tagName" -ForegroundColor Green
    }

    if ($doPush) {
        Write-Host "`n正在推送分支 $currentBranch 与标签 $tagName 到 origin..." -ForegroundColor Cyan
        & git push origin $currentBranch
        if ($LASTEXITCODE -ne 0) { throw "推送分支 $currentBranch 失败，退出码 $LASTEXITCODE" }

        & git push origin $tagName
        if ($LASTEXITCODE -ne 0) { throw "推送标签 $tagName 失败，退出码 $LASTEXITCODE" }
        Write-Host "已推送至 origin，GitHub Actions 将自动触发 $tagName 构建与发布！" -ForegroundColor Green
    }

    # 5. Print clear next-step commands for any omitted git steps
    if (-not $doPush) {
        Write-Host "`n后续发布步骤建议：" -ForegroundColor Yellow
        if (-not $doCommit) {
            Write-Host "  git add -- $($versionFiles -join ' ')"
            Write-Host "  git commit -m `"$commitMessage`""
        }
        if (-not $doTag) {
            Write-Host "  git tag -a $tagName -m `"Release $tagName`""
        }
        Write-Host "  git push origin HEAD"
        Write-Host "  git push origin $tagName"
    }
} finally {
    Pop-Location
}
