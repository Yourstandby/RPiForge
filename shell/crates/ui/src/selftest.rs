//! 交互自检：不开窗口、不连内核，用合成指针事件把界面点一遍，打印每处的结局。
//!
//! 为什么需要它：「点了没反馈」这种反馈最难查——窗口里点一下，可能是命中区没覆盖、
//! 可能是 id 冲突、可能是命令发出去了但状态没回填。这里把点按拆成 press/release 两帧，
//! 直接看 shell::draw 返回的 outcome 有没有变，一眼定位是「没点到」还是「点了没生效」。
//!
//! 用法：rpiforge-ui --selftest

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use eframe::egui::{self, pos2, vec2, Rect};

use crate::state;
use crate::theme::Theme;

pub fn run() -> Result<(), String> {
    // 无窗口模式**不装字体、不加载 logo**：这两样都会产生 GPU 纹理增量，
    // 没有渲染后端接的话 epaint 会在 drop 时 panic。命中测试只依赖几何，不需要它们。
    let ctx = egui::Context::default();
    let assets = crate::assets::Assets { logo: None };
    let theme = Theme::new(rpiforge_theme::Mode::Light);

    let shared = state::UiState::shared(PathBuf::from(".pi/native-session"));
    {
        if let Ok(mut guard) = shared.lock() {
            guard.engine = state::Engine::Ready { model: "selftest-model".into() };
            guard.messages = Arc::new(vec![state::Message {
                role: state::Role::Assistant,
                text: "SELFTEXT\n```rust\nfn main() { println!(\"hi\"); }\n```".to_string(),
                calls: vec![
                    state::ToolCall::new("call_1", "read", "{\"path\":\"a.txt\"}")
                ],
            }]);
            guard.revision += 1;
        }
    }
    let snap = shared.lock().map(|g| g.snapshot()).map_err(|_| "状态锁坏了".to_string())?;

    let sessions = vec![crate::sessions::SessionRow {
        // 不要用 selftest 前缀：那会被当测试会话折叠掉，点了自然没反应
        id: "real-session".to_string(),
        file: PathBuf::from("selftest.jsonl"),
        title: "自检会话".to_string(),
        // 3 轮 → 归到项目组，不被折叠
        turns: 3,
        calls: 2,
        tokens: 1200,
        cost: 0.03,
        modified: SystemTime::now(),
    }];
    let mut filter = String::new();
    let mut view = crate::transcript::View::default();

    let targets: Vec<(&str, egui::Pos2)> = vec![
        ("侧栏：新建会话", pos2(100.0, 64.0)),
        // 分组头占 24px，会话行从 y≈190 开始
        ("侧栏：会话行", pos2(100.0, 200.0)),
        ("状态行：模型文本", pos2(400.0, 462.0)),
        ("工具条：权限档", pos2(300.0, 592.0)),
        ("工具条：计划模式", pos2(347.0, 592.0)),
        ("工具条：思考强度", pos2(380.0, 592.0)),
        ("工具条：压缩上下文", pos2(425.0, 592.0)),
        ("工具条：提示音", pos2(485.0, 592.0)),
        ("发送键（空草稿）", pos2(785.0, 543.0)),
        ("右栏：第 2 项（搜索）", pos2(865.0, 131.0)),
        ("右栏：第 3 项（任务）", pos2(865.0, 169.0)),
        ("右栏：第 4 项（Git）", pos2(865.0, 207.0)),
        ("右栏：第 5 项（事件）", pos2(865.0, 245.0)),
        ("右栏：第 8 项（进程）", pos2(865.0, 359.0)),
        ("标签栏：协作", pos2(786.0, 55.0)),
        ("标题栏：主题切换", pos2(1206.0, 18.0)),
        ("标题栏：关闭", pos2(1270.0, 18.0)),
        // 侧栏底部四颗（DOM: 按钮 32×32 @y840，x=28.59/85.2/141.8/198.39）
        ("侧栏底：插件", pos2(44.6, 856.0)),
        ("侧栏底：Agents", pos2(101.2, 856.0)),
        ("侧栏底：设置", pos2(157.8, 856.0)),
        ("侧栏底：帮助", pos2(214.4, 856.0)),
        // 设置：菜单（bottom=836，11 项 × 30 + 12）第 2 项 Models 在 y≈544；
        // 弹窗（card 280,120；nav 从 290,172 起，每行 30）第 4 项 Aux 在 y≈276
        ("设置菜单：Models", pos2(130.0, 544.0)),
        ("设置弹窗：导航 Aux", pos2(350.0, 276.0)),
    ];

    let mut missed: Vec<&str> = Vec::new();
    for (name, pos) in targets {
        let mut last: Option<crate::shell::ShellOutcome> = None;
        let mut closed = false;
        // 连点两轮：第一次可能只是「拿到焦点/建立 hover」，第二轮才是真正的点击
        for phase in 0..3u8 {
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1320.0, 880.0)));
            raw.events = match phase {
                0 => vec![egui::Event::PointerMoved(pos)],
                1 => vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                }],
                _ => vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }],
            };
            let mut outcome = None;
            let mut local_draft = String::new();
            let mut local_filter = String::new();

            // run_ui 给的是一个铺满视口的 Ui，直接往里画（不需要 CentralPanel）
            let mut output = ctx.run_ui(raw, |ui| {
                outcome = Some(crate::shell::draw(
                    ui,
                    &theme,
                    &assets,
                    &snap,
                    &mut local_draft,
                    &mut view,
                    crate::transcript::ScrollInput::default(),
                    crate::transcript::RenderOptions::default(),
                    &sessions,
                    None,
                    &mut local_filter,
                    1,
                ));
                crate::controls::apply(ui, &theme, &snap, Some(&shared), None, Some(&mut local_draft));
                // 设置弹窗也要一起跑：菜单点开后它才是接住点击的那一层
                crate::settings::draw(
                    ui,
                    &ui.painter().clone(),
                    &theme,
                    &snap,
                    None,
                    Some(&shared),
                    std::path::Path::new(".pi/native-session"),
                );
            });
            // 无窗口模式：纹理增量没有上传目标，显式清掉（否则 epaint 会在 drop 时 panic）
            output.textures_delta.clear();
            if let Some(o) = outcome {
                // press 帧的结果记为上一轮，release 帧覆盖
                if phase == 2 {
                    last = Some(o);
                }
            }

            if ctx.input(|i| i.viewport().close_requested()) {
                closed = true;
            }
        }
        let Some(o) = last else {
            println!("??  {name}: 没有拿到 outcome");
            continue;
        };
        // 工具条那几颗按钮的效果是「弹菜单 / 改状态」，不是 ShellOutcome，也要算反应
        let menu = ctx
            .data(|d| d.get_temp::<crate::controls::Open>(egui::Id::new("rpiforge-controls-open")))
            .unwrap_or(crate::controls::Open::None);
        let collab = shared.lock().map(|g| g.control.collab).unwrap_or(false);
        let sound = shared.lock().map(|g| g.control.sound).unwrap_or(false);
        let pending = shared.lock().map(|g| g.control.pending.is_some()).unwrap_or(false);
        let settings_open = crate::settings::is_open(&ctx);
        let touched = settings_open
            || !matches!(menu, crate::controls::Open::None)
            || collab
            || sound
            || pending
            || o.new_session
            || o.switch.is_some()
            || o.send.is_some()
            || o.rail.is_some()
            || o.open_panel.is_some()
            || o.open_palette
            || o.toggle_help
            || o.delete.is_some()
            || o.rename.is_some()
            || o.abort
            || closed;
        if !touched {
            missed.push(name);
        }
        println!(
            "{}  {name}: new_session={} switch={:?} send={:?} rail={:?} abort={} close={} collab={} menu={:?} panel={:?} palette={} help={}",
            if touched { "命中" } else { "无反应" },
            o.new_session,
            o.switch,
            o.send,
            o.rail,
            o.abort,
            closed,
            collab,
            menu,
            o.open_panel,
            o.open_palette,
            o.toggle_help
        );
    }

    println!();
    if missed.is_empty() {
        println!("自检通过：所有点击都有反应");
        Ok(())
    } else {
        println!("没反应的点击 {} 处：{}", missed.len(), missed.join("、"));
        Err(format!("{} 处点击没有反应", missed.len()))
    }
}
