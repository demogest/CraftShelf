use crate::core::download_scheduler::{DownloadPolicy, DownloadScheduler, ProxyMode};
use crate::error::{AppError, AppResult};
use reqwest::Client;

pub(super) const BMCLAPI_BASE: &str = "https://bmclapi2.bangbang93.com";

pub(super) fn catalog_client(scheduler: Option<&DownloadScheduler>) -> AppResult<Client> {
    let policy = scheduler.map(DownloadScheduler::policy).unwrap_or_default();
    Ok(policy.build_client(crate::core::app_config::HTTP_USER_AGENT)?)
}

// Business-specific redirect policies must also respect the scheduler proxy settings.
pub(crate) fn with_download_proxy(
    builder: reqwest::ClientBuilder,
    policy: &DownloadPolicy,
) -> AppResult<reqwest::ClientBuilder> {
    policy.validate()?;
    Ok(match policy.proxy_mode {
        ProxyMode::Direct => builder.no_proxy(),
        ProxyMode::System => crate::core::yggdrasil_auth::apply_system_proxy(builder),
        ProxyMode::Custom => {
            let url = crate::core::download_scheduler::validate_proxy_url(
                policy.custom_proxy_url.as_deref().unwrap_or_default(),
            )?;
            builder.proxy(
                reqwest::Proxy::all(url)
                    .map_err(|_| AppError::ProxyError("代理地址无效".into()))?
                    .no_proxy(reqwest::NoProxy::from_string("localhost,127.0.0.1,[::1]")),
            )
        }
    })
}

pub fn rewrite_url_for_mirror(url: &str, mirror: &str) -> String {
    if mirror != "bmclapi" {
        return url.to_string();
    }
    let replacements = [
        (
            "https://meta.fabricmc.net",
            "https://bmclapi2.bangbang93.com/fabric-meta",
        ),
        (
            "https://meta.quiltmc.org",
            "https://bmclapi2.bangbang93.com/quilt-meta",
        ),
        (
            "https://maven.quiltmc.org/repository/release",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        ("https://piston-meta.mojang.com", BMCLAPI_BASE),
        ("https://launchermeta.mojang.com", BMCLAPI_BASE),
        ("https://piston-data.mojang.com", BMCLAPI_BASE),
        ("https://launcher.mojang.com", BMCLAPI_BASE),
        (
            "https://libraries.minecraft.net",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        (
            "https://resources.download.minecraft.net",
            "https://bmclapi2.bangbang93.com/assets",
        ),
        (
            "https://maven.fabricmc.net",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        (
            "https://maven.neoforged.net/releases",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        (
            "https://maven.minecraftforge.net",
            "https://bmclapi2.bangbang93.com/maven",
        ),
        (
            "https://files.minecraftforge.net/maven",
            "https://bmclapi2.bangbang93.com/maven",
        ),
    ];
    for (from, to) in replacements {
        if let Some(rest) = url
            .strip_prefix(from)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        {
            return format!("{to}{rest}");
        }
    }
    url.to_string()
}

pub(crate) fn ordered_urls(official: String, bmcl: String, mirror: &str) -> Vec<String> {
    let urls = if official == bmcl {
        vec![official]
    } else if mirror == "bmclapi" {
        vec![bmcl, official]
    } else {
        vec![official, bmcl]
    };
    crate::core::mirror_router::rank_urls(urls, mirror)
}

pub(crate) fn urls_for(url: &str, mirror: &str) -> Vec<String> {
    ordered_urls(url.into(), rewrite_url_for_mirror(url, "bmclapi"), mirror)
}

pub(super) fn loader_url(kind: &str, mc: &str) -> String {
    if kind == "fabric" {
        format!("https://meta.fabricmc.net/v2/versions/loader/{mc}")
    } else {
        format!("https://meta.quiltmc.org/v3/versions/loader/{mc}")
    }
}

pub(crate) fn official_installer_url(kind: &str, mc: &str, v: &str) -> String {
    if kind == "neoforge" {
        format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{v}/neoforge-{v}-installer.jar")
    } else {
        format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{mc}-{v}/forge-{mc}-{v}-installer.jar")
    }
}

pub(crate) fn installer_urls(kind: &str, mc: &str, v: &str, mirror: &str) -> Vec<String> {
    let official = official_installer_url(kind, mc, v);
    if kind == "neoforge" {
        ordered_urls(
            official,
            format!("{BMCLAPI_BASE}/neoforge/version/{v}/download/installer.jar"),
            mirror,
        )
    } else {
        ordered_urls(
            official,
            format!("{BMCLAPI_BASE}/forge/download?mcversion={mc}&version={v}&category=installer&format=jar"),
            mirror,
        )
    }
}
