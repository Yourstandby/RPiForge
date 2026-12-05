//! 轻量 markdown 与代码高亮：把一条消息解析成「块 + 行内 run」，供 transcript.rs 排版。
//!
//! 为什么自己写而不引 crate：壳只需要 Web 转录区用到的那一小撮语法（标题/列表/引用/
//! 粗体/行内代码/围栏代码块），而 pulldown-cmark 会把整棵事件树交出来、还要自己处理
//! 换行宽度与 galley 缓存。这里的解析结果直接是「能排版的 run」，省掉一层映射。
//!
//! 高亮同样只做「关键字 / 字符串 / 注释 / 数字」四类：够让代码块看起来像代码，
//! 又不至于为了配色写一个词法器。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Bold,
    Code,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub style: Style,
    pub text: String,
}

impl Run {
    pub fn new(style: Style, text: impl Into<String>) -> Self {
        Self { style, text: text.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading { level: u8, runs: Vec<Run> },
    Paragraph(Vec<Run>),
    Bullet(Vec<Run>),
    Ordered { prefix: String, runs: Vec<Run> },
    Quote(Vec<Run>),
    /// 表格：header 行 + 数据行（模型经常用表格列清单）
    Table { header: Vec<String>, rows: Vec<Vec<String>> },
    /// 任务列表：- [ ] / - [x]
    Task { done: bool, runs: Vec<Run> },
}

/// 任务列表行：返回 (是否勾选, 正文)。不是任务行返回 None。
pub fn task_item(line: &str) -> Option<(bool, &str)> {
    let trimmed = line.trim_start();
    let rest = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))?;
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("[ ] ") {
        Some((false, &rest[4..]))
    } else if lower.starts_with("[x] ") {
        Some((true, &rest[4..]))
    } else {
        None
    }
}

/// 一行是不是表格分隔行（| --- | :---: |）
fn is_table_divider(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('-') {
        return false;
    }
    trimmed.trim_matches('|').split('|').all(|cell| {
        let cell = cell.trim();
        !cell.is_empty() && cell.chars().all(|ch| ch == '-' || ch == ':')
    })
}

/// 按 | 切单元格（去掉首尾空段，保留内容里的空格）
pub fn table_cells(line: &str) -> Vec<String> {
    let trimmed = line.trim().trim_matches('|');
    trimmed.split('|').map(|cell| cell.trim().to_string()).collect()
}

const TICK: char = '\u{60}';

/// 一行的行内解析：认识 **粗体** 与 TICK 包起来的行内代码，其余按原样。
/// 未闭合的标记按字面保留（宁可显示星号，也不要吞掉用户的内容）。
pub fn inline(line: &str) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut plain = String::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '*' && chars.get(i + 1) == Some(&'*') {
            if let Some(end) = find_pair(&chars, i + 2, '*', '*') {
                push_plain(&mut out, &mut plain);
                let text: String = chars[i + 2..end].iter().collect();
                out.push(Run::new(Style::Bold, text));
                i = end + 2;
                continue;
            }
        }
        if chars[i] == TICK {
            if let Some(end) = chars[i + 1..].iter().position(|c| *c == TICK).map(|p| p + i + 1) {
                push_plain(&mut out, &mut plain);
                let text: String = chars[i + 1..end].iter().collect();
                out.push(Run::new(Style::Code, text));
                i = end + 1;
                continue;
            }
        }
        plain.push(chars[i]);
        i += 1;
    }
    push_plain(&mut out, &mut plain);
    out
}

fn push_plain(out: &mut Vec<Run>, plain: &mut String) {
    if !plain.is_empty() {
        out.push(Run::new(Style::Plain, std::mem::take(plain)));
    }
}

fn find_pair(chars: &[char], from: usize, a: char, b: char) -> Option<usize> {
    let mut i = from;
    while i + 1 < chars.len() {
        if chars[i] == a && chars[i + 1] == b {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// 把一整段文本切成块。空行结束一个段落；围栏代码块由调用方先切走（见 transcript）。
pub fn parse(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut paragraph: Vec<String> = Vec::new();

    fn flush(out: &mut Vec<Block>, paragraph: &mut Vec<String>) {
        if paragraph.is_empty() {
            return;
        }
        let joined = paragraph.join(" ");
        out.push(Block::Paragraph(inline(&joined)));
        paragraph.clear();
    }

    let mut lines = text.split('\n').peekable();
    while let Some(raw) = lines.next() {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        // 表格：本行含 | 且下一行是分隔行
        if trimmed.contains('|') && lines.peek().map(|next| is_table_divider(next)).unwrap_or(false) {
            flush(&mut out, &mut paragraph);
            let header = table_cells(trimmed);
            let _ = lines.next();
            let mut rows: Vec<Vec<String>> = Vec::new();
            while let Some(next) = lines.peek() {
                if !next.contains('|') || next.trim().is_empty() {
                    break;
                }
                let row = lines.next().unwrap_or_default();
                rows.push(table_cells(row));
            }
            out.push(Block::Table { header, rows });
            continue;
        }
        if trimmed.is_empty() {
            flush(&mut out, &mut paragraph);
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes) == Some(' ') {
            flush(&mut out, &mut paragraph);
            let body = trimmed[hashes + 1..].trim();
            out.push(Block::Heading { level: hashes as u8, runs: inline(body) });
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("> ") {
            flush(&mut out, &mut paragraph);
            out.push(Block::Quote(inline(rest.trim())));
            continue;
        }
        if let Some((done, body)) = task_item(trimmed) {
            flush(&mut out, &mut paragraph);
            out.push(Block::Task { done, runs: inline(body.trim()) });
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            flush(&mut out, &mut paragraph);
            out.push(Block::Bullet(inline(rest.trim())));
            continue;
        }
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        if (1..=3).contains(&digits) {
            let rest = &trimmed[digits..];
            if let Some(body) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
                flush(&mut out, &mut paragraph);
                out.push(Block::Ordered {
                    prefix: format!("{}.", &trimmed[..digits]),
                    runs: inline(body.trim()),
                });
                continue;
            }
        }
        paragraph.push(trimmed.to_string());
    }
    flush(&mut out, &mut paragraph);
    out
}

// ---------------------------------------------------------------- 代码高亮

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Keyword,
    Str,
    Comment,
    Number,
    /// 类型 / 常量名（大写开头）
    Type,
    /// 函数调用（标识符后面紧跟左括号）
    Function,
    /// 属性 / 宏 / 装饰器（Rust 的 #[..]、宏名，Python 的 @decorator）
    Attribute,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub text: String,
}

fn keywords(lang: &str) -> &'static [&'static str] {
    match lang {
        "rust" | "rs" => &[
            "fn", "let", "mut", "pub", "use", "impl", "struct", "enum", "match", "if", "else", "for",
            "while", "return", "self", "Self", "trait", "mod", "crate", "where", "as", "in", "move",
            "async", "await", "dyn", "ref", "const", "static",
        ],
        "ts" | "tsx" | "js" | "jsx" | "typescript" | "javascript" => &[
            "const", "let", "var", "function", "return", "if", "else", "for", "while", "class",
            "interface", "type", "import", "export", "from", "async", "await", "new", "try", "catch",
            "throw", "typeof", "extends", "implements", "public", "private", "readonly", "null",
            "undefined", "true", "false",
        ],
        "python" | "py" => &[
            "def", "class", "import", "from", "return", "if", "elif", "else", "for", "while", "with",
            "as", "try", "except", "raise", "None", "True", "False", "self", "lambda", "yield",
            "async", "await",
        ],
        "go" | "golang" => &[
            "package", "import", "func", "var", "const", "type", "struct", "interface", "map",
            "chan", "go", "defer", "select", "case", "default", "return", "if", "else", "for",
            "range", "switch", "break", "continue", "nil", "true", "false",
        ],
        "java" | "kotlin" | "kt" => &[
            "class", "interface", "enum", "public", "private", "protected", "static", "final",
            "void", "int", "long", "double", "float", "boolean", "char", "String", "new", "return",
            "if", "else", "for", "while", "switch", "case", "break", "continue", "try", "catch",
            "finally", "throw", "throws", "extends", "implements", "import", "package", "null",
            "true", "false", "fun", "val", "var", "when", "object", "data", "suspend",
        ],
        "c" | "cpp" | "c++" | "h" | "hpp" | "cc" => &[
            "include", "define", "ifdef", "ifndef", "endif", "struct", "class", "enum", "union",
            "typedef", "static", "const", "extern", "void", "int", "long", "double", "float",
            "char", "unsigned", "signed", "return", "if", "else", "for", "while", "switch",
            "case", "break", "continue", "sizeof", "namespace", "template", "public", "private",
            "protected", "virtual", "override", "nullptr", "true", "false", "auto",
        ],
        "sql" => &[
            "select", "from", "where", "insert", "into", "values", "update", "set", "delete",
            "create", "table", "index", "drop", "alter", "join", "left", "right", "inner", "outer",
            "on", "group", "by", "order", "having", "limit", "offset", "as", "and", "or", "not",
            "null", "is", "in", "exists", "union", "all", "distinct", "count", "sum", "avg",
        ],
        "sh" | "bash" | "shell" | "zsh" => &[
            "if", "then", "else", "fi", "for", "do", "done", "case", "esac", "function", "export",
            "local", "return", "set", "cd", "echo",
        ],
        _ => &[],
    }
}

/// 跨行状态：Python 的三引号字符串会跨行，得记住还没闭合
#[derive(Default)]
struct LexState {
    triple: Option<char>,
    /// C 风格块注释的嵌套深度（Rust 支持嵌套，这里一并支持）
    block_depth: u32,
}

/// diff 行的类别（转录区按类别上色：+ 绿、- 红、@@ 灰、其余正文）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Add,
    Remove,
    Hunk,
    Plain,
}

pub fn diff_line_kind(line: &str) -> DiffKind {
    match line.chars().next() {
        Some('+') => DiffKind::Add,
        Some('-') => DiffKind::Remove,
        Some('@') => DiffKind::Hunk,
        _ => DiffKind::Plain,
    }
}

/// 按行切 token：注释、字符串（含跨行三引号 / Rust 原始字符串）、数字、
/// 关键字、类型、函数调用、属性与宏。语汇表按语言给，规则本身是通用的。
pub fn highlight(body: &str, lang: &str) -> Vec<Vec<Token>> {
    let words = keywords(lang);
    let hash_comment = matches!(
        lang,
        "python" | "py" | "sh" | "bash" | "shell" | "zsh" | "toml" | "yaml" | "yml"
    );
    let rust_like = matches!(lang, "rust" | "rs");
    let python_like = matches!(lang, "python" | "py");
    let mut state = LexState::default();
    body.lines()
        .map(|line| tokenize_line(line, words, hash_comment, rust_like, python_like, &mut state))
        .collect()
}

/// 续上上一行没闭合的块注释：吃掉到 */ 为止，剩下的接着按正常规则分词
fn close_block_comment(
    chars: Vec<char>,
    words: &[&str],
    hash_comment: bool,
    rust_like: bool,
    python_like: bool,
    state: &mut LexState,
) -> Vec<Token> {
    let mut i = 0;
    let mut depth = state.block_depth;
    while i < chars.len() {
        if chars[i] == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            depth += 1;
            i += 2;
            continue;
        }
        if chars[i] == '*' && i + 1 < chars.len() && chars[i + 1] == '/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                state.block_depth = 0;
                let mut out = vec![Token { kind: TokenKind::Comment, text: chars[..i].iter().collect() }];
                return finish(out, &chars[i..], words, hash_comment, rust_like, python_like, state);
            }
            continue;
        }
        i += 1;
    }
    state.block_depth = depth;
    vec![Token { kind: TokenKind::Comment, text: chars.iter().collect() }]
}

fn tokenize_line(
    line: &str,
    words: &[&str],
    hash_comment: bool,
    rust_like: bool,
    python_like: bool,
    state: &mut LexState,
) -> Vec<Token> {
    let chars: Vec<char> = line.chars().collect();
    // 上一行的块注释还没闭合：吃掉直到 */（嵌套也算）
    if state.block_depth > 0 {
        return close_block_comment(chars, words, hash_comment, rust_like, python_like, state);
    }
    // 上一行的三引号还没闭合：这一整行都是字符串，直到闭合处
    if let Some(quote) = state.triple {
        let closing = [quote, quote, quote];
        match chars.windows(3).position(|window| window == closing) {
            Some(index) => {
                let end = index + 3;
                let mut out = vec![Token { kind: TokenKind::Str, text: chars[..end].iter().collect() }];
                state.triple = None;
                return finish(out, &chars[end..], words, hash_comment, rust_like, python_like, state);
            }
            None => {
                return vec![Token { kind: TokenKind::Str, text: line.to_string() }];
            }
        }
    }
    finish(Vec::new(), &chars, words, hash_comment, rust_like, python_like, state)
}

fn finish(
    mut out: Vec<Token>,
    chars: &[char],
    words: &[&str],
    hash_comment: bool,
    rust_like: bool,
    python_like: bool,
    state: &mut LexState,
) -> Vec<Token> {
    let mut plain = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // Python 三引号：可以在本行结束，也可以跨行（记进 state）
        if i + 2 < chars.len() && chars[i + 1] == c && chars[i + 2] == c && (c == '"' || c == '\'') {
            if !plain.is_empty() {
                out.push(Token { kind: TokenKind::Plain, text: std::mem::take(&mut plain) });
            }
            let closing = [c, c, c];
            match chars[i + 3..].windows(3).position(|window| window == closing) {
                Some(index) => {
                    let end = i + 3 + index + 3;
                    out.push(Token { kind: TokenKind::Str, text: chars[i..end].iter().collect() });
                    i = end;
                }
                None => {
                    out.push(Token { kind: TokenKind::Str, text: chars[i..].iter().collect() });
                    state.triple = Some(c);
                    return out;
                }
            }
            continue;
        }
        // C 风格块注释 /* … */（Rust 支持嵌套，json/ts/go 也用它）
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            if !plain.is_empty() {
                out.push(Token { kind: TokenKind::Plain, text: std::mem::take(&mut plain) });
            }
            let mut depth = 0u32;
            let mut j = i;
            while j < chars.len() {
                if chars[j] == '/' && j + 1 < chars.len() && chars[j + 1] == '*' {
                    depth += 1;
                    j += 2;
                    continue;
                }
                if chars[j] == '*' && j + 1 < chars.len() && chars[j + 1] == '/' {
                    depth -= 1;
                    j += 2;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                j += 1;
            }
            out.push(Token { kind: TokenKind::Comment, text: chars[i..j.min(chars.len())].iter().collect() });
            if depth > 0 {
                state.block_depth = depth;
                return out;
            }
            i = j;
            continue;
        }
        // Rust 原始字符串 r"..."
        if rust_like && c == 'r' && chars.get(i + 1) == Some(&'"') {
            if let Some(offset) = chars[i + 2..].iter().position(|ch| *ch == '"') {
                let end = i + 2 + offset + 1;
                if !plain.is_empty() {
                    out.push(Token { kind: TokenKind::Plain, text: std::mem::take(&mut plain) });
                }
                out.push(Token { kind: TokenKind::Str, text: chars[i..end].iter().collect() });
                i = end;
                continue;
            }
        }
        // 属性 / 宏 / 装饰器
        if (rust_like && c == '#' && matches!(chars.get(i + 1), Some('[') | Some('!')))
            || (python_like && c == '@' && chars.get(i + 1).map(|ch| ch.is_alphabetic()).unwrap_or(false))
        {
            let mut j = i + 1;
            while j < chars.len() {
                let ch = chars[j];
                if ch == ']' {
                    j += 1;
                    break;
                }
                if !(ch.is_alphanumeric() || "_![]:().,".contains(ch)) {
                    break;
                }
                j += 1;
            }
            if !plain.is_empty() {
                out.push(Token { kind: TokenKind::Plain, text: std::mem::take(&mut plain) });
            }
            out.push(Token { kind: TokenKind::Attribute, text: chars[i..j].iter().collect() });
            i = j;
            continue;
        }
        if (c == '/' && chars.get(i + 1) == Some(&'/')) || (hash_comment && c == '#') {
            if !plain.is_empty() {
                out.push(Token { kind: TokenKind::Plain, text: std::mem::take(&mut plain) });
            }
            out.push(Token { kind: TokenKind::Comment, text: chars[i..].iter().collect() });
            return out;
        }
        if c == '"' || c == '\'' || c == TICK {
            let quote = c;
            let mut j = i + 1;
            while j < chars.len() {
                if chars[j] == '\\' {
                    j += 2;
                    continue;
                }
                if chars[j] == quote {
                    j += 1;
                    break;
                }
                j += 1;
            }
            if !plain.is_empty() {
                out.push(Token { kind: TokenKind::Plain, text: std::mem::take(&mut plain) });
            }
            out.push(Token { kind: TokenKind::Str, text: chars[i..j.min(chars.len())].iter().collect() });
            i = j;
            continue;
        }
        if c.is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '.' || chars[j] == '_') {
                j += 1;
            }
            if !plain.is_empty() {
                out.push(Token { kind: TokenKind::Plain, text: std::mem::take(&mut plain) });
            }
            out.push(Token { kind: TokenKind::Number, text: chars[i..j].iter().collect() });
            i = j;
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let mut j = i;
            while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            let after = chars.get(j).copied();
            let kind = if words.contains(&word.as_str()) {
                Some(TokenKind::Keyword)
            } else if after == Some('(') {
                Some(TokenKind::Function)
            } else if rust_like && after == Some('!') {
                Some(TokenKind::Attribute)
            } else if word.chars().next().map(|ch| ch.is_uppercase()).unwrap_or(false) {
                Some(TokenKind::Type)
            } else {
                None
            };
            match kind {
                Some(kind) => {
                    if !plain.is_empty() {
                        out.push(Token { kind: TokenKind::Plain, text: std::mem::take(&mut plain) });
                    }
                    out.push(Token { kind, text: word });
                }
                None => plain.push_str(&word),
            }
            i = j;
            continue;
        }
        plain.push(c);
        i += 1;
    }
    if !plain.is_empty() {
        out.push(Token { kind: TokenKind::Plain, text: plain });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 块注释跨行且支持嵌套() {
        let code = "let a = 1; /* start\n/* nested */\nstill comment */ let b = 2;";
        let lines = highlight(code, "rust");
        let flat: Vec<(TokenKind, String)> = lines
            .into_iter()
            .flatten()
            .map(|token| (token.kind, token.text))
            .collect();
        let comments: String = flat
            .iter()
            .filter(|(kind, _)| *kind == TokenKind::Comment)
            .map(|(_, text)| text.clone())
            .collect();
        assert!(comments.contains("nested"), "{comments}");
        // 注释结束后代码要变回普通 token：出现 keyword let 与数字 2
        assert!(flat.iter().any(|(kind, text)| *kind == TokenKind::Keyword && text == "let"));
        assert!(flat.iter().any(|(kind, text)| *kind == TokenKind::Number && text == "2"));
    }

    #[test]
    fn 标题列表引用都认() {
        let blocks = parse("# 标题\n正文一行\n- 要点\n1. 第一步\n> 引用");
        assert!(matches!(&blocks[0], Block::Heading { level: 1, .. }));
        assert!(matches!(&blocks[1], Block::Paragraph(_)));
        assert!(matches!(&blocks[2], Block::Bullet(_)));
        assert!(matches!(&blocks[3], Block::Ordered { prefix, .. } if prefix == "1."));
        assert!(matches!(&blocks[4], Block::Quote(_)));
    }

    #[test]
    fn 连续行合段空行分段() {
        let blocks = parse("第一行\n第二行\n\n另一段");
        assert_eq!(blocks.len(), 2);
        if let Block::Paragraph(runs) = &blocks[0] {
            assert_eq!(runs[0].text, "第一行 第二行");
        } else {
            panic!("应是段落");
        }
    }

    #[test]
    fn 行内粗体与行内代码() {
        let runs = inline("看这个 **重点** 和 \u{60}fn main()\u{60} 结束");
        // plain / bold / plain / code / plain 五段
        assert_eq!(runs.len(), 5);
        assert!(matches!(runs[1].style, Style::Bold) && runs[1].text == "重点");
        assert!(matches!(runs[3].style, Style::Code) && runs[3].text == "fn main()");
        assert!(runs[4].text.contains("结束"));
    }

    #[test]
    fn 未闭合标记按字面保留() {
        let runs = inline("**没闭合 和 \u{60}也没闭合");
        assert!(runs.iter().all(|run| run.style == Style::Plain));
        assert!(runs[0].text.contains("**没闭合"));
    }

    #[test]
    fn 类型函数与属性都能区分() {
        let lines = highlight("#[derive(Debug)]\npub fn render(x: Window) {}", "rust");
        let kinds: Vec<TokenKind> = lines.iter().flatten().map(|t| t.kind).collect();
        assert!(kinds.contains(&TokenKind::Attribute), "#[derive] 是属性");
        assert!(kinds.contains(&TokenKind::Type), "Window 是大写类型");
        assert!(kinds.contains(&TokenKind::Function), "render( 是函数");
        let python = highlight("@dataclass\nclass Foo:\n    pass", "python");
        assert!(python[0].iter().any(|t| t.kind == TokenKind::Attribute));
    }

    #[test]
    fn 任务列表能认出勾选状态() {
        let blocks = parse("- [ ] 未做\n- [x] 已做\n- [X] 大写也行\n- 普通条目");
        assert!(matches!(&blocks[0], Block::Task { done: false, .. }));
        assert!(matches!(&blocks[1], Block::Task { done: true, .. }));
        assert!(matches!(&blocks[2], Block::Task { done: true, .. }));
        assert!(matches!(&blocks[3], Block::Bullet(_)), "普通列表仍然是 Bullet");
        assert_eq!(task_item("- [ ] x"), Some((false, "x")));
        assert_eq!(task_item("正文"), None);
    }

    #[test]
    fn 表格能解析出表头与数据行() {
        let blocks = parse("| 名称 | 数量 |\n| --- | ---: |\n| a | 1 |\n| b | 2 |\n");
        match &blocks[0] {
            Block::Table { header, rows } => {
                assert_eq!(header, &vec!["名称".to_string(), "数量".to_string()]);
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0], vec!["a".to_string(), "1".to_string()]);
                assert_eq!(rows[1], vec!["b".to_string(), "2".to_string()]);
            }
            other => panic!("应是表格：{other:?}"),
        }
        let plain = parse("a | b\n下一行");
        assert!(matches!(&plain[0], Block::Paragraph(_)));
    }

    #[test]
    fn 分隔行判定() {
        assert!(is_table_divider("| --- | --- |"));
        assert!(is_table_divider("|---|:---:|"));
        assert!(!is_table_divider("| a | b |"));
        assert!(!is_table_divider(""));
    }

    #[test]
    fn diff_行分类() {
        assert_eq!(diff_line_kind("+ let x = 1;"), DiffKind::Add);
        assert_eq!(diff_line_kind("- let y = 2;"), DiffKind::Remove);
        assert_eq!(diff_line_kind("@@ -1,2 +1,3 @@"), DiffKind::Hunk);
        assert_eq!(diff_line_kind(" context"), DiffKind::Plain);
        assert_eq!(diff_line_kind(""), DiffKind::Plain);
        // 文件头（+++ / ---）也算 Add/Remove：它们确实以 + / - 开头
        assert_eq!(diff_line_kind("+++ b/x.rs"), DiffKind::Add);
    }

    #[test]
    fn 跨行三引号整段算字符串() {
        let lines = highlight("s = \"\"\"第一行\n第二行\n\"\"\" + x", "python");
        assert!(lines[0].iter().any(|t| t.kind == TokenKind::Str));
        assert!(lines[1].iter().all(|t| t.kind == TokenKind::Str), "中间行整行都是字符串");
    }

    #[test]
    fn 高亮认关键字字符串注释数字() {
        let lines = highlight("let x = \"hi\"; // 注释", "rust");
        let kinds: Vec<TokenKind> = lines[0].iter().map(|t| t.kind).collect();
        assert!(kinds.contains(&TokenKind::Keyword), "let 是关键字");
        assert!(kinds.contains(&TokenKind::Str));
        assert!(kinds.contains(&TokenKind::Comment));
        let numbers = highlight("x = 42", "python");
        assert!(numbers[0].iter().any(|t| t.kind == TokenKind::Number));
        let py = highlight("y = 1  # 说明", "python");
        assert!(py[0].iter().any(|t| t.kind == TokenKind::Comment));
    }

    #[test]
    fn 未知语言只切字符串与注释() {
        let lines = highlight("a = \"s\"", "brainfuck");
        assert!(lines[0].iter().any(|t| t.kind == TokenKind::Str));
        assert!(!lines[0].iter().any(|t| t.kind == TokenKind::Keyword));
    }
}
