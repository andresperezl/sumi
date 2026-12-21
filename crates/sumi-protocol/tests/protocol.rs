use serde_json::json;
use sumi_protocol::bridge::{BridgeRequest, BridgeResponse};
use sumi_protocol::framing::{MAX_FRAME_BYTES, read_frame, write_frame};
use sumi_protocol::{ErrorCode, Frame, PROTOCOL_VERSION, Request, Response, SumiError};

#[test]
fn request_roundtrip_and_defaults() {
    let r = Request::new("gimp.layer.new", json!({"name": "a"}));
    assert_eq!(r.protocol, PROTOCOL_VERSION);
    let v = serde_json::to_value(&r).unwrap();
    assert_eq!(serde_json::from_value::<Request>(v).unwrap(), r);
    let minimal: Request =
        serde_json::from_value(json!({"cmd": "session.ping", "protocol": 1})).unwrap();
    assert_eq!(minimal.params, json!({}));
}

#[test]
fn framing_roundtrip_and_eof() {
    let mut buf = Vec::new();
    write_frame(&mut buf, &Request::new("a", json!({}))).unwrap();
    write_frame(&mut buf, &Frame::keepalive_value()).unwrap();
    let mut cur = std::io::Cursor::new(buf);
    assert_eq!(read_frame(&mut cur).unwrap().unwrap()["cmd"], "a");
    assert_eq!(
        Frame::classify(read_frame(&mut cur).unwrap().unwrap()).unwrap(),
        Frame::Keepalive
    );
    assert!(read_frame(&mut cur).unwrap().is_none());
}

#[test]
fn framing_rejects_oversize_and_truncation() {
    let mut cur = std::io::Cursor::new(((MAX_FRAME_BYTES + 1) as u32).to_be_bytes().to_vec());
    assert!(read_frame(&mut cur).is_err());
    let mut cur = std::io::Cursor::new(vec![0u8, 0]);
    assert!(read_frame(&mut cur).is_err());
}

#[test]
fn frames_classify() {
    let resp = Response::failure(Some("1".into()), SumiError::not_found("layer 'x'"), 1.5);
    let v = serde_json::to_value(&resp).unwrap();
    assert_eq!(v["error"]["code"], "NOT_FOUND");
    assert!(matches!(Frame::classify(v).unwrap(), Frame::Response(r) if !r.ok));
    assert!(matches!(
        Frame::classify(Frame::progress_value(json!({"pct": 5}))).unwrap(),
        Frame::Progress(_)
    ));
    assert!(Frame::classify(json!({"what": 1})).is_err());
}

#[test]
fn error_codes_are_consistent() {
    for c in ErrorCode::ALL {
        let s = serde_json::to_value(c).unwrap();
        assert_eq!(s, json!(c.as_str()));
        assert_eq!(ErrorCode::parse(c.as_str()), Some(c));
        assert!(!c.meaning().is_empty() && !c.default_fix_hint().is_empty());
        assert!(c.exit_code() > 0);
    }
    let e = SumiError::script("boom").with_detail("rolled_back", json!(true));
    assert_eq!(e.details["rolled_back"], true);
}

#[test]
fn bridge_messages_roundtrip() {
    let req: BridgeRequest = serde_json::from_str(r#"{"id":3,"op":"_ping"}"#).unwrap();
    assert_eq!(req.params, serde_json::Value::Null);
    let resp: BridgeResponse =
        serde_json::from_str(r#"{"id":3,"ok":false,"error":{"code":"HOST_ERROR","message":"x"}}"#)
            .unwrap();
    assert_eq!(resp.error.unwrap().code, ErrorCode::HostError);
}
