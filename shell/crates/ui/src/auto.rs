//! Auto 路由：按任务复杂度在「快档 / 强档」之间自动选模型。
//!
//! 这是**壳侧**路由，不是内核能力：Web 侧由服务端按难度分配模型，内核 v0.36.0 的 52 条
//! 命令里没有路由命令。所以规则写死、也写透明：一条 prompt 命中哪条规则，就在发送前
//! set_model 再 prompt（两条命令同一个通道，顺序有保证），状态行说明「为什么选这一档」。
//!
//! 不做黑盒：规则只有三条（长度 / 复杂词表 / 兜底快档），全部可单测，界面上原样列出来。

use serde_json::{json, Value};

/// 一条模型引用（provider 可选：内核允许只给 modelId，但路由要写清楚落点）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelRef {
    pub provider: String,
    pub model_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoRoute {
    pub on: bool,
    pub fast: Option<ModelRef>,
    pub strong: Option<ModelRef>,
}

/// 长 prompt 走强档的阈值（字符数）。经验值：超过三五段的基本都是要动脑的活。
pub const LONG_PROMPT: usize = 240;

/// 命中就算复杂任务的词表（大小写不敏感）
pub const COMPLEX_WORDS: [&str; 10] = [
    "重构", "架构", "设计", "迁移", "评审", "review", "调试", "排查", "优化", "计划",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// 兜底：都不命中，用快档
    Short,
    /// 太长
    Long(usize),
    /// 命中复杂词
    Word(String),
}

impl Reason {
    pub fn label(&self) -> String {
        match self {
            Reason::Short => "短提示 → 快档".to_string(),
            Reason::Long(chars) => crate::itext!("{chars} 字长提示 → 强档", chars = chars),
            Reason::Word(word) => format!("命中「{word}」→ 强档"),
        }
    }
}

/// 决定这一条 prompt 用哪个模型。on 关着、或两档没配齐时返回 None（不干预）。
pub fn decide<'a>(route: &'a AutoRoute, text: &str) -> Option<(&'a ModelRef, Reason)> {
    if !route.on {
        return None;
    }
    let strong = route.strong.as_ref()?;
    let fast = route.fast.as_ref()?;
    let trimmed = text.trim();
    let chars = trimmed.chars().count();
    if chars >= LONG_PROMPT {
        return Some((strong, Reason::Long(chars)));
    }
    let lower = trimmed.to_lowercase();
    if let Some(word) = COMPLEX_WORDS.iter().find(|word| lower.contains(&word.to_lowercase())) {
        return Some((strong, Reason::Word(word.to_string())));
    }
    Some((fast, Reason::Short))
}

impl ModelRef {
    fn to_json(&self) -> Value {
        json!({ "provider": self.provider, "modelId": self.model_id })
    }

    fn from_json(value: &Value) -> Option<Self> {
        let provider = value.get("provider").and_then(|v| v.as_str()).unwrap_or_default();
        let model_id = value.get("modelId").and_then(|v| v.as_str())?;
        if model_id.is_empty() {
            return None;
        }
        Some(Self { provider: provider.to_string(), model_id: model_id.to_string() })
    }
}

impl AutoRoute {
    pub fn to_json(&self) -> Value {
        json!({
            "on": self.on,
            "fast": self.fast.as_ref().map(ModelRef::to_json),
            "strong": self.strong.as_ref().map(ModelRef::to_json),
        })
    }

    pub fn from_json(value: &Value) -> Self {
        Self {
            on: value.get("on").and_then(|v| v.as_bool()).unwrap_or(false),
            fast: value.get("fast").and_then(ModelRef::from_json),
            strong: value.get("strong").and_then(ModelRef::from_json),
        }
    }

    /// 两档都配齐才算「可路由」（界面照这个字判断，不猜）
    pub fn ready(&self) -> bool {
        self.fast.is_some() && self.strong.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(on: bool) -> AutoRoute {
        AutoRoute {
            on,
            fast: Some(ModelRef { provider: "local".into(), model_id: "small".into() }),
            strong: Some(ModelRef { provider: "local".into(), model_id: "big".into() }),
        }
    }

    #[test]
    fn 关着就不干预() {
        assert!(decide(&route(false), "重构整个模块").is_none());
    }

    #[test]
    fn 短提示走快档_复杂词与长提示走强档() {
        let r = route(true);
        let (model, reason) = decide(&r, "看下这个文件").unwrap();
        assert_eq!(model.model_id, "small");
        assert_eq!(reason, Reason::Short);

        let (model, reason) = decide(&r, "帮我重构一下这个模块").unwrap();
        assert_eq!(model.model_id, "big");
        assert!(matches!(reason, Reason::Word(_)));

        let (model, reason) = decide(&r, &"很长的需求。".repeat(60)).unwrap();
        assert_eq!(model.model_id, "big");
        assert!(matches!(reason, Reason::Long(_)));
    }

    #[test]
    fn 没配齐两档就不路由() {
        let mut r = route(true);
        r.strong = None;
        assert!(decide(&r, "重构").is_none());
        assert!(!r.ready());
    }

    #[test]
    fn 存的_json_能读回来() {
        let r = route(true);
        assert_eq!(AutoRoute::from_json(&r.to_json()), r);
        // 坏数据不 panic，读成「没配」
        let broken = AutoRoute::from_json(&json!({ "on": "yes", "fast": 1 }));
        assert_eq!(broken, AutoRoute::default());
    }
}
