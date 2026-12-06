//! RPiForge 壳侧的内核契约层。
//!
//! 只做三件事：描述帧、拼启动参数、管子进程。它不实现 agent 逻辑 —— 那是内核的事，
//! 且内核零改动（`docs/decisions/0001-zero-patch-core.md`）。
//!
//! 依赖面刻意压到最小（serde/serde_json/tokio/thiserror），这样它能在没有 GUI、
//! 没有内核二进制的情况下单测跑通。

pub mod args;
pub mod client;
pub mod protocol;

pub use args::{build_args, check_resume, LaunchOptions};
pub use client::{RpcError, RpcSession};
pub use protocol::{
    describe_error, parse_frame, read_text_delta, read_thinking_delta, Frame, Ready, Response, MAX_FRAME_BYTES,
    PI_BASELINE,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_frame_reports_capabilities() {
        let line = r#"{"type":"ready","piCompatibilityTarget":"1.2.0","supportedCommands":["prompt","get_state"],"supportedEvents":["message_update"]}"#;
        let Frame::Ready(ready) = parse_frame(line).expect("ready 帧") else {
            panic!("should be ready");
        };
        assert_eq!(ready.pi_baseline, "1.2.0");
        assert!(ready.supports_command("prompt"));
        assert!(!ready.supports_command("set_model"));
        assert!(ready.supports_event("message_update"));
    }

    #[test]
    fn ready_without_target_falls_back_to_baseline() {
        let Frame::Ready(ready) = parse_frame(r#"{"type":"ready"}"#).unwrap() else {
            panic!()
        };
        assert_eq!(ready.pi_baseline, PI_BASELINE);
        assert!(ready.supported_commands.is_empty());
    }

    #[test]
    fn response_prefers_result_over_data() {
        let line = r#"{"type":"response","id":7,"status":"ok","command":"get_state","result":{"model":"x"},"data":{"model":"y"}}"#;
        let Frame::Response(response) = parse_frame(line).unwrap() else {
            panic!()
        };
        assert_eq!(response.id, Some(serde_json::json!(7)));
        assert!(response.ok);
        assert_eq!(response.result["model"], "x");
    }

    #[test]
    fn response_falls_back_to_data() {
        let line = r#"{"type":"response","id":"a","status":"ok","data":{"n":1}}"#;
        let Frame::Response(response) = parse_frame(line).unwrap() else {
            panic!()
        };
        assert_eq!(response.result["n"], 1);
    }

    #[test]
    fn status_error_wins_over_success_true() {
        let line = r#"{"type":"response","id":1,"status":"error","success":true,"error":{"message":"boom"}}"#;
        let Frame::Response(response) = parse_frame(line).unwrap() else {
            panic!()
        };
        assert!(!response.ok);
        assert_eq!(describe_error(&response.error), "boom");
    }

    #[test]
    fn unknown_type_is_passed_through_as_event() {
        let Frame::Event(event) = parse_frame(r#"{"type":"message_update","delta":"hi"}"#).unwrap() else {
            panic!()
        };
        assert_eq!(event["type"], "message_update");
    }

    #[test]
    fn noise_lines_are_dropped() {
        assert!(parse_frame("").is_none());
        assert!(parse_frame("   ").is_none());
        assert!(parse_frame("not json").is_none());
        assert!(parse_frame("[1,2]").is_none());
        assert!(parse_frame(r#"{"no_type":1}"#).is_none());
        let huge = format!(r#"{{"type":"message_update","pad":"{}"}}"#, "x".repeat(MAX_FRAME_BYTES));
        assert!(parse_frame(&huge).is_none());
    }

    #[test]
    fn text_delta_reads_both_places() {
        let nested = serde_json::json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"a"}});
        assert_eq!(read_text_delta(&nested), Some("a"));
        let flat = serde_json::json!({"type":"message_update","eventType":"text_delta","delta":"b"});
        assert_eq!(read_text_delta(&flat), Some("b"));
        let thinking = serde_json::json!({"type":"message_update","eventType":"thinking_delta","delta":"c"});
        assert_eq!(read_text_delta(&thinking), None);
        // 思考增量走自己那条通道：以前它在 read_text_delta 里被丢掉，界面就永远没有思考过程
        assert_eq!(crate::read_thinking_delta(&thinking), Some("c"));
        let nested = serde_json::json!({"type":"message_update","assistantMessageEvent":{"type":"thinking_delta","delta":"d"}});
        assert_eq!(crate::read_thinking_delta(&nested), Some("d"));
        assert_eq!(crate::read_thinking_delta(&flat), None, "文本增量不算思考");
    }
}
