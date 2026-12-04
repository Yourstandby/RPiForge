//! 会话存储的性能基线：把「事件写入」与「转录重建」的耗时打成表。
//!
//! 为什么不用 criterion：这里要的不是统计显著性，而是**可回放的量级**——
//! 改完代码跑一次，数字在同一台机器上能对比就够了。零依赖、秒级跑完。
//!
//! 用法：cargo run -q -p rpiforge-session-store --example bench

use std::time::Instant;

use rpiforge_session_store::{fold, SessionStore, Source};
use serde_json::json;

const STREAM_EVENTS: usize = 20_000;
const DURABLE_EVENTS: usize = 2_000;
const SESSIONS: usize = 200;
const EVENTS_PER_SESSION: usize = 200;

fn temp_root(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rpiforge-bench-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn main() {
    let root = temp_root("journal");
    let store = SessionStore::new(&root).expect("建 store");
    let mut journal = store.open_journal("bench").expect("开日志");

    // 1) 流式增量帧（不立刻 flush）：主循环上真正会每秒几十上百次的路径。
    let started = Instant::now();
    for index in 0..STREAM_EVENTS {
        journal
            .append_with(
                Source::Kernel,
                json!({ "type": "message_update", "eventType": "text_delta", "delta": "x", "i": index }),
                false,
            )
            .expect("append");
    }
    let stream = started.elapsed();

    // 2) 提交点（立刻 flush）：一轮对话只有个位数。
    let started = Instant::now();
    for index in 0..DURABLE_EVENTS {
        journal
            .append(
                Source::Kernel,
                json!({ "type": "message_end", "message": { "role": "assistant", "content": [{ "type": "text", "text": "x" }] }, "i": index }),
            )
            .expect("append");
    }
    let durable = started.elapsed();
    drop(journal);

    // 3) 读回 + 折叠：冷启动/历史页每次都走这条。
    let started = Instant::now();
    let entries = store.entries("bench").expect("读日志");
    let read = started.elapsed();
    let started = Instant::now();
    let transcript = fold(&entries);
    let folded = started.elapsed();

    // 4) 会话列表：N 个会话各 M 条事件，模拟 /api/sessions 的扫描。
    let list_root = temp_root("list");
    let list_store = SessionStore::new(&list_root).expect("建 store");
    for session in 0..SESSIONS {
        let id = format!("s{session}");
        let mut journal = list_store.open_journal(&id).expect("开日志");
        for _ in 0..EVENTS_PER_SESSION {
            journal
                .append(Source::Kernel, json!({ "type": "message_end", "message": { "role": "assistant", "content": [] } }))
                .expect("append");
        }
        list_store
            .write_meta(&rpiforge_session_store::SessionMeta {
                session_id: id,
                cwd: "D:/work".to_string(),
                session_dir: "D:/sessions".to_string(),
                kernel_session_file: None,
                pi_baseline: "1.2.0".to_string(),
                created_at: session as i64,
                last_seq: EVENTS_PER_SESSION as u64,
                message_count: EVENTS_PER_SESSION as u64,
                first_message: String::new(),
            })
            .expect("写 meta");
    }
    let started = Instant::now();
    let metas = list_store.list().expect("列表");
    let listed = started.elapsed();
    let started = Instant::now();
    let mut scanned = 0usize;
    for meta in &metas {
        for entry in list_store.entries(&meta.session_id).unwrap_or_default() {
            if entry.payload.get("type").and_then(|value| value.as_str()) == Some("message_end") {
                scanned += 1;
            }
        }
    }
    let scan = started.elapsed();

    println!("事件写入（增量，不 flush） {STREAM_EVENTS:>7} 条 {stream:>10.1?}  {:>7.0} ns/条  {:>9.0} 条/秒",
        stream.as_nanos() as f64 / STREAM_EVENTS as f64,
        STREAM_EVENTS as f64 / stream.as_secs_f64());
    println!("事件写入（提交点，flush） {DURABLE_EVENTS:>7} 条 {durable:>10.1?}  {:>7.0} ns/条  {:>9.0} 条/秒",
        durable.as_nanos() as f64 / DURABLE_EVENTS as f64,
        DURABLE_EVENTS as f64 / durable.as_secs_f64());
    println!("读回日志                 {} 条 {read:>10.1?}", entries.len());
    println!("折叠转录                 {} 轮 {folded:>10.1?}", transcript.turns.len());
    println!("会话列表                 {SESSIONS:>7} 个 {listed:>10.1?}");
    println!("列表扫描（{EVENTS_PER_SESSION} 条/会话）  {} 条 {scan:>10.1?}  {:>7.0} ns/条",
        SESSIONS * EVENTS_PER_SESSION,
        scan.as_nanos() as f64 / (SESSIONS * EVENTS_PER_SESSION) as f64);

    // 5) 原始 JSON 追加（转发路径的快路）：与上面的 Value 追加对比同一件事。
    let raw_root = temp_root("raw");
    let mut raw_journal = SessionStore::new(&raw_root)
        .expect("建 store")
        .open_journal("raw")
        .expect("开日志");
    let payload_json = r#"{"type":"message_update","eventType":"text_delta","delta":"x"}"#;
    let started = Instant::now();
    for index in 0..STREAM_EVENTS {
        raw_journal
            .append_raw(
                Source::Kernel,
                payload_json,
                rpiforge_session_store::AppendMeta {
                    durable: false,
                    is_turn: false,
                    prompt_text: None,
                },
            )
            .unwrap_or(index as u64);
    }
    let raw = started.elapsed();
    drop(raw_journal);
    println!(
        "事件写入（原始 JSON 快路）  {STREAM_EVENTS:>7} 条 {raw:>10.1?}  {:>7.0} ns/条  {:>9.0} 条/秒",
        raw.as_nanos() as f64 / STREAM_EVENTS as f64,
        STREAM_EVENTS as f64 / raw.as_secs_f64()
    );
    let _ = std::fs::remove_dir_all(&raw_root);

    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&list_root);
    let _ = scanned;
}
