/// Curated Chinese -> English keyword mapping for popular Minecraft mods, shaders & resource packs.
/// Enables Chinese players to search Modrinth & CurseForge seamlessly using familiar Chinese names.
const CN_MOD_ENTRIES: &[(&str, &str)] = &[
    // Optimization & Graphics
    ("钠", "sodium"),
    ("锂", "lithium"),
    ("磷", "phosphor"),
    ("星光", "starlight"),
    ("铱", "iris"),
    ("鸢尾", "iris"),
    ("光影", "iris shaders"),
    ("铁氧体", "ferritecore"),
    ("内存优化", "ferritecore"),
    ("实体渲染机制优化", "entityculling"),
    ("实体剔除", "entityculling"),
    ("现代修复", "modernfix"),
    ("铷", "rubidium"),
    ("镁", "magnesium"),
    ("嵌入式钠", "embeddium"),
    ("眼眸", "oculus"),
    ("遥远的地平线", "distant horizons"),
    ("远景", "distant horizons"),
    ("动态光源", "lambdynamiclights"),
    ("第一人称", "first person model"),
    ("更好的树叶", "better leaves"),
    ("物理", "physics mod"),
    ("声音物理", "sound physics remastered"),
    // Popular Shaders
    ("互补光影", "complementary"),
    ("互补", "complementary"),
    ("光影互补", "complementary unbound"),
    ("bsl光影", "bsl shaders"),
    ("光子光影", "photon shader"),
    (" Bliss光影", "bliss shaders"),
    ("迭代光影", "iteration"),
    ("水反", "make up ultra fast"),
    // Utility & UI
    ("物品管理器", "jei"),
    ("合成表", "jei"),
    ("粗糙物品", "roughly enough items"),
    ("玉", "jade"),
    ("高亮显示", "jade"),
    ("苹果皮", "appleskin"),
    ("旅行地图", "journeymap"),
    ("小地图", "xaero minimap"),
    ("世界地图", "xaero world map"),
    ("xaero小地图", "xaero minimap"),
    ("精妙背包", "sophisticated backpacks"),
    ("精妙存储", "sophisticated storage"),
    ("旅行者背包", "traveler's backpack"),
    ("传送石碑", "waystones"),
    ("指路石", "waystones"),
    ("一键整理", "inventory profiles next"),
    ("鼠标手势", "mouse tweaks"),
    ("连锁挖矿", "ftb ultimine"),
    ("连锁采集", "vein mining"),
    ("砍树", "fallingtree"),
    ("一键砍树", "fallingtree"),
    ("墓碑", "corail tombstone"),
    ("尸骨无存", "gravestone"),
    ("自由视角", "freecam"),
    ("投影", "litematica"),
    ("原理图", "litematica"),
    ("微调", "tweakeroo"),
    ("迷你hud", "minihud"),
    ("模组菜单", "modmenu"),
    ("聊天头像", "chat heads"),
    ("皮肤层", "3d skin layers"),
    ("自动汉化", "i18nupdatemod"),
    ("中文输入", "imblocker"),
    // Tech & Industrial
    ("机械动力", "create"),
    ("应用能源", "applied energistics 2"),
    ("应用能源2", "applied energistics 2"),
    ("精致存储", "refined storage"),
    ("通用机械", "mekanism"),
    ("沉浸工程", "immersive engineering"),
    ("热力膨胀", "thermal expansion"),
    ("热力系列", "thermal"),
    ("工业时代", "industrial craft"),
    ("工业先锋", "industrial foregoing"),
    ("末影接口", "ender io"),
    ("龙之研究", "draconic evolution"),
    ("等价交换", "projecte"),
    ("神秘能源", "powah"),
    ("通量网络", "flux networks"),
    ("抽屉", "storage drawers"),
    ("功能性存储", "functional storage"),
    ("精妙", "sophisticated"),
    ("电脑", "cc tweaked"),
    ("瓦尔基里天空", "valkyrien skies"),
    // Magic & Adventure
    ("暮色森林", "twilight forest"),
    ("天境", "aether"),
    ("以太", "aether"),
    ("深暗之园", "undergarden"),
    ("蔚蓝浩空", "blue skies"),
    ("灾变", "cataclysm"),
    ("冰与火之歌", "ice and fire"),
    ("冰火传说", "ice and fire"),
    ("拔刀剑", "slashblade"),
    ("植物魔法", "botania"),
    ("新生魔艺", "ars nouveau"),
    ("铁魔法", "iron's spells"),
    ("血魔法", "blood magic"),
    ("神秘时代", "thaumcraft"),
    ("星辉魔法", "astral sorcery"),
    ("诡厄巫法", "goety"),
    ("史诗战斗", "epic fight"),
    ("更好的战斗", "better combat"),
    ("突变生物", "mutant monsters"),
    ("Alex的生物", "alex's mobs"),
    ("Alex的洞穴", "alex's caves"),
    ("地牢", "when dungeons arise"),
    ("更多生物群系", "biomes o' plenty"),
    ("超多生物群系", "biomes o' plenty"),
    ("Terralith", "terralith"),
    ("匠魂", "tinkers construct"),
    ("tetra", "tetra"),
    ("饰品栏", "curios"),
    // Farming, Food & Building
    ("农夫乐事", "farmer's delight"),
    ("潘马斯农场", "pam's harvestcraft"),
    ("夸克", "quark"),
    ("补充", "supplementaries"),
    ("家具", "mrcrayfish furniture"),
    ("雕凿工艺", "chisel"),
    ("建筑手杖", "building gadgets"),
    ("车万女仆", "touhou little maid"),
    ("女仆", "touhou little maid"),
    ("帕秋莉手册", "patchouli"),
    ("多人语音", "simple voice chat"),
    ("简单语音", "simple voice chat"),
    ("局域网联机", "e4mc"),
    ("星露谷", "stardew"),
    ("像素精灵宝可梦", "cobblemon"),
    ("宝可梦", "cobblemon"),
    ("方舟", "cobblemon"),
    // Core Libraries
    ("前置", "fabric api"),
    ("布艺配置", "cloth config"),
    ("壁虎库", "geckolib"),
    ("架构库", "architectury"),
];

pub fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

/// Returns an expanded English search query when the user types a known Chinese Minecraft mod/shader name.
pub fn expand_cn_query(query: &str) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() || !contains_cjk(trimmed) {
        return None;
    }
    let lower = trimmed.to_lowercase();

    // 1. Exact match first
    for &(cn, en) in CN_MOD_ENTRIES {
        if lower == cn.trim().to_lowercase() {
            return Some(en.to_string());
        }
    }

    // Preserve qualifiers, including Latin shader names such as BSL.
    let (cn, en) = CN_MOD_ENTRIES
        .iter()
        .map(|(cn, en)| (cn.trim(), *en))
        .filter(|(cn, _)| cn.chars().count() > 1 && trimmed.contains(cn))
        .max_by_key(|(cn, _)| cn.chars().count())?;
    if cn == "光影" {
        return Some(format!("{} shaders", trimmed.replace(cn, "").trim()));
    }
    Some(trimmed.replacen(cn, en, 1))
}
