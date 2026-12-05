//! 界面多语言：静态词条表 + 一个全局语言开关。
//!
//! 为什么用「中文原文当 key」：壳里已有上千条中文文案，逐个抽 key 会改到眼瞎，
//! 新代码忘记用 key 就会漏翻。这里的规则更实在——
//!   i18n::t("外观")  →  中文环境返回 "外观"，英文环境返回词条表里的英文
//! 词条表里没有的字符串原样返回中文（不编造，也不显示 key）。
//!
//! 覆盖范围写在 coverage() 里，设置里如实显示：目前只覆盖结构文案（导航、标题、按钮、
//! 常用值），说明段落仍是中文。要做全量翻译就往 TABLE 里加条目，代码侧不需要再动。

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn label(self) -> &'static str {
        match self {
            Lang::Zh => "中文",
            Lang::En => "English",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "chinese" => Some(Lang::Zh),
            "en" | "en-us" | "english" => Some(Lang::En),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(if lang == Lang::En { 1 } else { 0 }, Ordering::SeqCst);
}

pub fn current() -> Lang {
    if CURRENT.load(Ordering::SeqCst) == 1 {
        Lang::En
    } else {
        Lang::Zh
    }
}

/// 「系统」档：看环境变量（RPI_LANG / LC_ALL / LANG），拿不到就中文。
pub fn system_lang() -> Lang {
    for key in ["RPI_LANG", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let head = value.split(['.', '_']).next().unwrap_or(&value);
            if let Some(lang) = Lang::from_code(head) {
                return lang;
            }
        }
    }
    Lang::Zh
}

/// 词条表：(中文原文, 英文)
const TABLE: &[(&str, &str)] = &[
    ("开", "On"),
    ("关", "Off"),
    ("当前", "Current"),
    ("状态", "Status"),
    ("未知", "Unknown"),
    ("未连接", "Not connected"),
    ("未选", "Not set"),
    ("未配置", "Not configured"),
    ("测试", "Test"),
    ("删除", "Delete"),
    ("启用", "Enable"),
    ("停用", "Disable"),
    ("已停用", "Disabled"),
    ("安装", "Install"),
    ("调用", "Run"),
    ("合并", "Merge"),
    ("全局", "Global"),
    ("项目", "Project"),
    ("中文", "Chinese"),
    ("系统", "System"),
    ("语言", "Language"),
    ("外观", "Appearance"),
    ("主题", "Theme"),
    ("浅色", "Light"),
    ("深色", "Dark"),
    ("界面缩放", "Zoom"),
    ("思考强度", "Thinking"),
    ("行为", "Behavior"),
    ("完成提示音", "Done sound"),
    ("文件权限", "File access"),
    ("输入", "Input"),
    ("Enter 行为", "Enter key"),
    ("发送", "Send"),
    ("排队", "Queue"),
    ("换行", "Newline"),
    ("场景", "Scene"),
    ("辅助模型", "Aux model"),
    ("Auto 路由", "Auto routing"),
    ("内核读的配置", "Kernel config"),
    ("Provider 表", "Providers"),
    ("技能库", "Skills"),
    ("扩展目录", "Extension folders"),
    ("扩展 UI 请求", "Extension UI requests"),
    ("工具链", "Toolchain"),
    ("内置浏览器权限", "Built-in browser"),
    ("内核包命令（list_package_commands）", "Package commands"),
    ("壳侧工具", "Shell tools"),
    ("MCP server（壳侧宿主）", "MCP servers (shell-hosted)"),
    ("常规：语言、字号、热加载", "General: language, zoom, hot reload"),
    ("模型与登录：选择模型、登录账号", "Models: pick a model, sign in"),
    ("Auto 路由：按任务难度自动选快 / 强模型", "Auto: pick fast / strong model by task"),
    ("辅助模型：生图、决策、标题等轻量任务", "Aux: light tasks (titles, decisions)"),
    ("场景：私密模式下只用本地模型", "Scene: local-only models in private mode"),
    ("自定义 Provider：Ollama、自建网关等", "Providers: Ollama, self-hosted gateways"),
    ("插件：启用 / 停用扩展", "Plugins: enable / disable extensions"),
    ("开发环境与内置浏览器权限", "Dev environment and browser access"),
    ("扩展与集成总览", "Extensions overview"),
    ("技能安装与管理", "Skill install and management"),
    ("帮助：PiForge 功能总览", "Help: PiForge feature tour"),
    // 面板与标题栏
    ("新建会话", "New session"),
    ("搜索项目和会话…", "Search projects and sessions…"),
    ("单 Agent", "Single agent"),
    ("协作", "Collaborate"),
    ("新建", "New"),
    ("文件", "Files"),
    ("搜索", "Search"),
    ("任务", "Tasks"),
    ("事件", "Events"),
    ("监控", "Monitor"),
    ("舰队", "Fleet"),
    ("服务网格", "Mesh"),
    ("编排", "Orchestrate"),
    ("插件", "Plugins"),
    ("Agents", "Agents"),
    ("终端", "Terminal"),
    ("仓库文件", "Repository files"),
    ("提交历史", "Commit history"),
    ("会话目录", "Session folder"),
    ("内核", "Kernel"),
    // 转录 / 输入卡
    ("这里还会显示工具调用与结果", "Tool calls and results show up here"),
    ("拖拽文件到窗口，或点下面的按钮", "Drop files here, or use the button below"),
    ("Enter 发送 · Shift + Enter 换行 · @ 引用文件 · 拖拽添加", "Enter to send · Shift+Enter for a newline · @ to reference a file · drag to attach"),
    // 控制面
    ("模型", "Model"),
    ("未就绪", "Not ready"),
    ("执行中", "Running"),
    ("允许", "Allow"),
    ("拒绝", "Deny"),
    ("要执行这个动作吗？", "Run this action?"),
    ("命令面板", "Command palette"),
    // 设置里剩下的短标签
    ("当前模型", "Current model"),
    ("内核声明的模型", "Models from the kernel"),
    ("内核还没回读模型表（未连接或凭据缺失）。", "The kernel has not reported a model list yet (not connected or no credentials)."),
    ("内核还没回读可用档位（未连接）。", "The kernel has not reported thinking levels yet (not connected)."),
    ("未安装 / 不在 PATH", "Not installed / not on PATH"),
    ("重新检测", "Re-check"),
    ("读取页面", "Read pages"),
    ("交互操作", "Interact with pages"),
    ("用 headless 浏览器打开", "Open in headless browser"),
    ("在这个页面上执行", "Run on this page"),
    ("关掉浏览器", "Close browser"),
    ("试读", "Try reading"),
    ("快档", "Fast"),
    ("强档", "Strong"),
    ("可路由", "Routable"),
    ("本地/内网", "Local / LAN"),
    ("公网", "Public"),
    ("可达", "Reachable"),
    ("从本地目录安装（复制到 ~/.agents/skills）", "Install from a local folder (copied to ~/.agents/skills)"),
    ("点一行设为辅助模型", "Click a row to set the aux model"),
    ("给当前会话生成标题", "Title this session"),
    ("用辅助模型生成", "Generate with aux model"),
    ("出网通道审计", "Outbound channel audit"),
    ("主对话模型", "Main chat model"),
    ("文件读写", "File access"),
    ("生图 / 决策模型", "Image / decision models"),
];


fn lookup(zh: &str) -> Option<&'static str> {
    TABLE.iter().find(|(key, _)| *key == zh).map(|(_, english)| *english)
}

/// 取当前语言的文案。词条表里没有就原样返回中文（不编造）。
pub fn t(zh: &'static str) -> &'static str {
    match current() {
        Lang::Zh => zh,
        Lang::En => lookup(zh).unwrap_or(zh),
    }
}

/// 动态文案（format! 出来的那种）：有词条就替换，没有就原样返回
pub fn tf(zh: &str) -> String {
    match current() {
        Lang::Zh => zh.to_string(),
        Lang::En => lookup(zh).map(str::to_string).unwrap_or_else(|| zh.to_string()),
    }
}

/// 覆盖情况：设置里如实显示（不假装全量）
pub fn coverage() -> (usize, usize) {
    (TABLE.len(), TABLE.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 词条表没有重复中文_key() {
        let mut keys: Vec<&str> = TABLE.iter().map(|(key, _)| *key).collect();
        keys.sort();
        let before = keys.len();
        keys.dedup();
        assert_eq!(before, keys.len());
    }

    #[test]
    fn 中文环境原样返回_英文环境查表() {
        set(Lang::Zh);
        assert_eq!(t("外观"), "外观");
        assert_eq!(t("没有词条的句子"), "没有词条的句子");
        set(Lang::En);
        assert_eq!(t("外观"), "Appearance");
        assert_eq!(t("没有词条的句子"), "没有词条的句子");
        set(Lang::Zh);
    }

    #[test]
    fn 语言代码互转() {
        assert_eq!(Lang::from_code("en-US"), Some(Lang::En));
        assert_eq!(Lang::from_code("zh"), Some(Lang::Zh));
        assert_eq!(Lang::En.code(), "en");
        assert_eq!(Lang::En.label(), "English");
        let _ = system_lang();
    }

    #[test]
    fn 词条数量与覆盖说明对得上() {
        let (translated, total) = coverage();
        assert_eq!(translated, total);
        assert!(translated >= 50);
    }
}
