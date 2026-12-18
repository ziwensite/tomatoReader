//! Host-side contract tests against a scripted mock upstream.
//!
//! Covers the review's V1.1 (business errors, auth failures, gzip, exact ids,
//! device/session binding) and the Go-derived DH content fixture from V1.3.

mod common;

use common::{build_server, pool_json, query_map, MockReply, MockUpstream, TempDir};
use fqapi_core::dispatch::{dispatch, Request};
use fqapi_core::endpoints::dhcontent::set_dh_content_in_place;
use fqapi_core::endpoints::{router, session, Params, INTERNAL_DEVICE_PIN_KEY};
use fqapi_core::sign::Manager;
use fqapi_core::upstream::{UpstreamClient, UpstreamRequest};
use serde_json::{json, Value};
use std::sync::Arc;
use zeroize::Zeroizing;

async fn server_with(dir: &TempDir, origin: &str) -> Arc<fqapi_core::endpoints::Server> {
    build_server(dir, Some(origin.to_string()), &[], &[], &pool_json(5)).await
}

fn api_get(path: &str, query: &str) -> Request {
    Request {
        method: "GET".to_string(),
        path: path.to_string(),
        query: query.to_string(),
        body: Vec::new(),
        headers: Vec::new(),
    }
}

async fn json_body(resp: fqapi_core::dispatch::Response) -> (u16, Value) {
    let status = resp.status;
    let bytes = resp.into_bytes().await.expect("body");
    let value = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!(
            "response is not JSON ({e}): {}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, value)
}

// --- V1.1: HTTP 200 carrying a business error must survive the Web bridge ----

#[tokio::test]
async fn web_bridge_preserves_an_upstream_business_error() {
    for code in [json!(101104), json!(0.5), json!(200.5)] {
        let expected = code.clone();
        let upstream = MockUpstream::start(move |_| {
            MockReply::json(json!({
                "code": code,
                "message": "BOOK_NOT_EXIST_ERROR",
                "data": null,
            }))
        })
        .await;
        let dir = TempDir::new("biz-error");
        let server = server_with(&dir, &upstream.origin).await;

        let (status, body) = json_body(
            dispatch(
                &server,
                &api_get("/api/search", "source=%E7%95%AA%E8%8C%84&query=x&page=1"),
            )
            .await,
        )
        .await;

        assert_eq!(status, 200, "business errors travel as HTTP 200");
        assert_eq!(
            body["code"], expected,
            "the upstream business code must not be rewritten"
        );
        assert_eq!(body["message"], "BOOK_NOT_EXIST_ERROR");
        assert!(
            body.get("data").is_some(),
            "the failure envelope must survive intact"
        );
        assert!(body.get("success").is_none());
        upstream.shutdown();
    }
}

#[tokio::test]
async fn web_bridge_still_wraps_a_successful_payload() {
    let upstream = MockUpstream::start(|_| {
        MockReply::json(json!({"code": 0, "data": {"item_data_list": []}}))
    })
    .await;
    let dir = TempDir::new("biz-ok");
    let server = server_with(&dir, &upstream.origin).await;

    let (status, body) = json_body(
        dispatch(
            &server,
            &api_get("/api/search", "source=%E7%95%AA%E8%8C%84&query=x"),
        )
        .await,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["code"], 200);
    assert_eq!(body["message"], "success");
    assert_eq!(body["data"], json!({"item_data_list": []}));
    upstream.shutdown();
}

#[tokio::test]
async fn web_bridge_reports_a_transport_failure_as_500() {
    let upstream = MockUpstream::start(|_| MockReply::status(500)).await;
    let dir = TempDir::new("biz-500");
    let server = server_with(&dir, &upstream.origin).await;

    let (status, body) = json_body(
        dispatch(
            &server,
            &api_get("/api/directory", "source=%E7%95%AA%E8%8C%84&book_id=1"),
        )
        .await,
    )
    .await;
    assert_eq!(status, 500);
    assert_eq!(body["code"], 500);
    upstream.shutdown();
}

// --- V1.1: auth statuses are classified as device failures ------------------

#[tokio::test]
async fn auth_statuses_are_device_failures_and_500_is_not() {
    for status in [401u16, 403, 500, 503] {
        let upstream = MockUpstream::start(move |_| MockReply::status(status)).await;
        let dir = TempDir::new("auth");
        let origin = upstream.origin.clone();
        let pool = fqapi_core::device::DevicePool::new(dir.join("pool.json"))
            .await
            .expect("pool");
        let client =
            UpstreamClient::with_mock_origin(pool, Manager::new(), origin.clone()).expect("client");

        let err = client
            .do_request(&UpstreamRequest {
                method: Some("GET".to_string()),
                url: format!("{origin}/probe"),
                ..Default::default()
            })
            .await
            .expect_err("non-200 must fail");

        let expected_device_failure = matches!(status, 401 | 403);
        assert_eq!(
            err.is_device_failed(),
            expected_device_failure,
            "HTTP {status} classification"
        );
        upstream.shutdown();
    }
}

// --- V1.1: gzip responses are inflated by the transport ---------------------

#[tokio::test]
async fn gzip_responses_are_inflated_with_and_without_the_header() {
    let payload = br#"{"code":0,"data":{"ok":true}}"#.to_vec();
    for with_header in [true, false] {
        let body_for_reply = payload.clone();
        let upstream = MockUpstream::start(move |_| {
            let gz = fqapi_core::crypto::gzip(&body_for_reply);
            let mut reply = MockReply {
                status: 200,
                headers: Vec::new(),
                body: gz,
            };
            if with_header {
                reply
                    .headers
                    .push(("content-encoding".to_string(), "gzip".to_string()));
            }
            reply
        })
        .await;
        let dir = TempDir::new("gzip");
        let origin = upstream.origin.clone();
        let pool = fqapi_core::device::DevicePool::new(dir.join("pool.json"))
            .await
            .expect("pool");
        let client =
            UpstreamClient::with_mock_origin(pool, Manager::new(), origin.clone()).expect("client");

        let (bytes, _) = client
            .do_request(&UpstreamRequest {
                method: Some("GET".to_string()),
                url: format!("{origin}/gzip"),
                ..Default::default()
            })
            .await
            .expect("inflated body");
        assert_eq!(
            bytes, payload,
            "gzip (header={with_header}) must be inflated"
        );
        upstream.shutdown();
    }
}

// --- V1.1: exact ids and parameters reach the upstream unchanged ------------

#[tokio::test]
async fn exact_media_ids_and_params_reach_the_upstream() {
    let upstream = MockUpstream::start(|_| MockReply::json(json!({"code": 0, "data": {}}))).await;
    let dir = TempDir::new("exact-id");
    let server = server_with(&dir, &upstream.origin).await;

    let ids = "7507512821328904729,7507960973773242905";
    let (status, _) =
        json_body(dispatch(&server, &api_get(&format!("/api/v1/items/{ids}"), "")).await).await;
    assert_eq!(status, 200);

    let recorded = upstream.last_request().expect("one upstream call");
    assert_eq!(recorded.path, "/api/novel/book/directory/detail/v/");
    let query = query_map(&recorded.query);
    assert_eq!(query.get("aid").map(String::as_str), Some("1319"));
    assert_eq!(
        query.get("item_ids").map(String::as_str),
        Some(ids),
        "19-digit ids must not be truncated or re-encoded"
    );
    assert!(
        !query.contains_key("device_id"),
        "item_info is not device-bound"
    );
    upstream.shutdown();
}

#[tokio::test]
async fn related_series_uses_only_the_official_same_series_scene() {
    let fixture: Value = serde_json::from_str(include_str!("../testdata/series_related.json"))
        .expect("series related fixture");
    let expected = fixture["response"].clone();
    let reply = expected.clone();
    let upstream = MockUpstream::start(move |_| MockReply::json(reply.clone())).await;
    let dir = TempDir::new("related-series");
    let server = server_with(&dir, &upstream.origin).await;
    let id = fixture["series_id"].as_str().unwrap();
    let (status, body) = json_body(
        dispatch(
            &server,
            &api_get(
                &format!("/api/v1/series/{id}/related"),
                "scene=1&from=other&book_id=wrong&filter_ids=wrong",
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body, expected);
    let request = upstream.last_request().expect("request");
    assert_eq!(
        request.method,
        fixture["request"]["method"].as_str().unwrap()
    );
    assert_eq!(request.path, fixture["request"]["path"].as_str().unwrap());
    let query = query_map(&request.query);
    for (key, value) in fixture["request"]["query"].as_object().unwrap() {
        assert_eq!(query.get(key).map(String::as_str), value.as_str(), "{key}");
    }
    assert!(request.body.is_empty());
    assert!(request.header("x-argus").is_some());
    upstream.shutdown();
}

// --- V1.1: a session is pinned to the device that opened it -----------------

#[tokio::test]
async fn a_recorded_session_pins_its_device_across_pages() {
    let upstream = MockUpstream::start(|_| {
        MockReply::json(json!({"code": 0, "data": {"session_id": "opened-by-upstream"}}))
    })
    .await;
    let dir = TempDir::new("pin");
    let server = server_with(&dir, &upstream.origin).await;

    let pinned = server
        .ctx
        .pool
        .get_by_id("0000000000000000")
        .await
        .expect("device 0");
    session::record_device_session("session-A", &pinned.device_id);

    // The router resolves the echoed session to the pinned device.
    let mut params = Params::from_pairs(vec![("session_id".to_string(), "session-A".to_string())]);
    let resolved = router::pin_from_session(&mut params, &server.ctx.pool).await;
    assert_eq!(resolved.as_deref(), Some("0000000000000000"));
    assert_eq!(
        params.get(INTERNAL_DEVICE_PIN_KEY),
        Some("0000000000000000")
    );

    // And the endpoint really sends that device to the upstream.
    let (status, _) = json_body(
        dispatch(
            &server,
            &api_get(
                "/api/v1/recommend/homepage",
                "tab_type=2&session_id=session-A",
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, 200);

    let recorded = upstream.last_request().expect("one upstream call");
    let query = query_map(&recorded.query);
    assert_eq!(
        query.get("device_id").map(String::as_str),
        Some("0000000000000000"),
        "page N+1 must reuse the device that opened the session"
    );
    assert_eq!(
        query.get("iid").map(String::as_str),
        Some("9000000000000000000"),
        "the pinned device's install id is substituted too"
    );
    assert_eq!(
        query.get("session_id").map(String::as_str),
        Some("session-A")
    );
    upstream.shutdown();
}

// --- V1.3: Go-derived DH content fixture ------------------------------------

const DH_FIXTURE: &str = include_str!("../testdata/dh_content_fixture.json");

#[test]
fn dh_content_decrypts_a_go_generated_fixture() {
    let fixture: Value =
        serde_json::from_str(DH_FIXTURE).expect("dh_content_fixture.json is valid JSON");
    let f = &fixture["dh_content"];
    let plain = f["plain_html"].as_str().expect("plain_html");
    let key = f["key_b64"].as_str().expect("key_b64");
    let cipher = f["cipher_b64"].as_str().expect("cipher_b64");

    let state = fqapi_core::upstream::dh::DHState {
        a: Zeroizing::new(vec![1]),
    };

    let raw = serde_json::to_vec(&json!({
        "code": 0,
        "data": { "content": cipher, "item_id": "chapter" },
    }))
    .unwrap();
    let headers = vec![
        ("Y".to_string(), key.to_string()),
        // The current upstream signals "ciphertext is in the body" with c=1.
        ("C".to_string(), "1".to_string()),
    ];

    let result = set_dh_content_in_place(&raw, &headers, &state).expect("decrypt");
    let data = &result["data"];
    assert_eq!(data["content"], json!(plain));
    assert_eq!(data["content_decrypted"], json!(true));
    assert_eq!(
        data["item_id"], "chapter",
        "every other upstream field must survive the in-place rewrite"
    );
}

#[test]
fn dh_content_failure_modes_fail_closed() {
    let fixture: Value = serde_json::from_str(DH_FIXTURE).expect("fixture");
    let f = &fixture["dh_content"];
    let key = f["key_b64"].as_str().unwrap();
    let state = fqapi_core::upstream::dh::DHState {
        a: Zeroizing::new(vec![1]),
    };

    // Encrypted response without a usable key or ciphertext.
    for headers in [
        vec![
            ("Y".to_string(), key.to_string()),
            ("C".to_string(), "1".to_string()),
        ],
        vec![("C".to_string(), "1".to_string())],
    ] {
        let raw = br#"{"code":0,"data":{"content":"not base64!"}}"#.to_vec();
        assert!(
            set_dh_content_in_place(&raw, &headers, &state).is_err(),
            "ciphertext without a valid key must not be published"
        );
    }

    // Decrypted bytes that are not valid UTF-8 must not become a chapter.
    let raw = serde_json::to_vec(&json!({
        "data": { "content": f["invalid_utf8_cipher"].as_str().unwrap() },
    }))
    .unwrap();
    let headers = vec![
        (
            "Y".to_string(),
            f["invalid_utf8_key"].as_str().unwrap().to_string(),
        ),
        ("C".to_string(), "1".to_string()),
    ];
    assert!(
        set_dh_content_in_place(&raw, &headers, &state).is_err(),
        "invalid UTF-8 must not be reported as a readable chapter"
    );
}

// --- Empty single-chapter body falls back to the export-side full chain -----

#[tokio::test]
async fn empty_single_chapter_body_falls_back_to_export_full_chain() {
    let upstream = MockUpstream::start(|req| match req.path.as_str() {
        "/reading/reader/full/v/" => MockReply {
            status: 200,
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: Vec::new(),
        },
        "/novelfm/playerapi/full/mget/v1/" => MockReply::json(json!({
            "code": 200,
            "message": "success",
            "data": {
                "item_infos": {
                    "ITEM-1": {
                        "title": "第一章",
                        "content": "从导出链路取回的正文"
                    }
                }
            }
        })),
        _ => MockReply::status(404),
    })
    .await;
    let dir = TempDir::new("content-full-fallback");
    let server = server_with(&dir, &upstream.origin).await;

    let (status, body) = json_body(
        dispatch(
            &server,
            &api_get(
                "/api/content",
                "source=%E7%95%AA%E8%8C%84&book_id=BOOK-1&item_id=ITEM-1",
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        body["code"], 200,
        "the reader must receive a usable chapter"
    );
    let text = body["data"]["content"]
        .as_str()
        .expect("data.content must be a string");
    assert!(
        text.contains("从导出链路取回的正文"),
        "unexpected fallback content: {text}"
    );

    let requests = upstream.requests();
    assert!(
        requests.iter().any(|r| r.path == "/reading/reader/full/v/"),
        "the legacy single-chapter request should still be attempted first"
    );
    let full = requests
        .iter()
        .find(|r| r.path == "/novelfm/playerapi/full/mget/v1/")
        .expect("full fallback must be called");
    let request_body: Value = serde_json::from_slice(&full.body).expect("full request body");
    assert_eq!(request_body["book_id"], "BOOK-1");
    assert_eq!(request_body["item_ids"][0], "ITEM-1");
    upstream.shutdown();
}

// --- Human narration: local playback rewriting -----------------------------

const AUDIO_SPADE_A: &str = "l7wZ+1azG8pUsS7NVIcYzWKCGvlWhCrVV5sa1lWsK+NnqC+2tg==";

fn audio_play_payload(model: Value) -> Value {
    json!({
        "code": 0,
        "message": "success",
        "data": {
            "video_model_datas": [{
                "item_id": "ITEM-1",
                "item_status": 0,
                "video_model": model.to_string()
            }]
        }
    })
}

#[tokio::test]
async fn audio_play_local_rewrites_encrypted_stream_to_cached_source() {
    let model = json!({
        "media_type": "audio",
        "video_duration": 12,
        "video_list": [{
            "main_url": "https://cdn.invalid/voice.m4a",
            "encrypt_info": {
                "encrypt": true,
                "encryption_method": "cenc-aes-ctr",
                "spade_a": AUDIO_SPADE_A
            }
        }]
    });
    let payload = audio_play_payload(model);
    let upstream = MockUpstream::start(move |req| {
        if req.path.ends_with("/voice.m4a") {
            return MockReply {
                status: 200,
                headers: Vec::new(),
                body: b"audio fixture".to_vec(),
            };
        }
        MockReply::json(payload.clone())
    })
    .await;
    let dir = TempDir::new("audio-local");
    let server = server_with(&dir, &upstream.origin).await;

    let (status, body) = json_body(
        dispatch(
            &server,
            &api_get(
                "/api/v1/audio/play",
                "book_id=BOOK-1&item_ids=ITEM-1&tone_id=1&local=1",
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, 200);
    let row = &body["video_info"]["data"]["video_model_datas"][0];
    let url = row["playable_url"]
        .as_str()
        .expect("encrypted stream must get a local URL");
    assert_eq!(url, "/src/audio2_BOOK_1_ITEM_1_1.m4a");
    assert_eq!(row["playable_source"], "local");
    assert_eq!(
        std::fs::read(dir.join("src/audio2_BOOK_1_ITEM_1_1.m4a")).unwrap(),
        b"audio fixture"
    );
    assert!(
        upstream
            .requests()
            .iter()
            .any(|r| r.path.ends_with("/voice.m4a")),
        "the encrypted media URL must be downloaded once"
    );
    upstream.shutdown();
}

#[tokio::test]
async fn audio_play_local_passes_plain_stream_through_without_download() {
    let model = json!({
        "media_type": "audio",
        "video_list": [{"main_url": "https://cdn.invalid/plain.m4a"}]
    });
    let payload = audio_play_payload(model);
    let upstream = MockUpstream::start(move |_| MockReply::json(payload.clone())).await;
    let dir = TempDir::new("audio-plain");
    let server = server_with(&dir, &upstream.origin).await;

    let (status, body) = json_body(
        dispatch(
            &server,
            &api_get(
                "/api/v1/audio/play",
                "book_id=BOOK-1&item_ids=ITEM-1&tone_id=1&local=1",
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, 200);
    let row = &body["video_info"]["data"]["video_model_datas"][0];
    assert_eq!(row["playable_url"], "https://cdn.invalid/plain.m4a");
    assert_eq!(row["playable_source"], "upstream");
    assert!(
        upstream
            .requests()
            .iter()
            .all(|r| !r.path.ends_with("/plain.m4a")),
        "plain streams need no local cache pass"
    );
    assert!(body["video_info"]["local_playback_error"].is_null());
    upstream.shutdown();
}

#[tokio::test]
async fn audio_chapter_info_local_rewrites_encrypted_stream_to_cached_source() {
    // Human-audio books answer on the playinfo endpoint with the chapter rows
    // directly in data[]; video_model/mget returns 4004 for them.
    let model = json!({
        "media_type": "audio",
        "video_duration": 12,
        "video_list": [{
            "main_url": "https://cdn.invalid/human.m4a",
            "encrypt_info": {
                "encrypt": true,
                "encryption_method": "cenc-aes-ctr",
                "spade_a": AUDIO_SPADE_A
            }
        }]
    });
    let payload = json!({
        "code": 0,
        "message": "SUCCESS",
        "data": [{
            "item_id": "ITEM-1",
            "video_model": model.to_string()
        }]
    });
    let upstream = MockUpstream::start(move |req| {
        if req.path.ends_with("/human.m4a") {
            return MockReply {
                status: 200,
                headers: Vec::new(),
                body: b"human audio".to_vec(),
            };
        }
        MockReply::json(payload.clone())
    })
    .await;
    let dir = TempDir::new("audio-playinfo-local");
    let server = server_with(&dir, &upstream.origin).await;

    let (status, body) = json_body(
        dispatch(
            &server,
            &api_get(
                "/api/v1/audio/books/BOOK-1/chapters/ITEM-1",
                "tone_id=5&local=1",
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, 200);
    let row = &body["data"][0];
    let url = row["playable_url"]
        .as_str()
        .expect("encrypted playinfo stream must get a local URL");
    assert_eq!(url, "/src/audio2_BOOK_1_ITEM_1_5.m4a");
    assert_eq!(row["playable_source"], "local");
    assert_eq!(
        std::fs::read(dir.join("src/audio2_BOOK_1_ITEM_1_5.m4a")).unwrap(),
        b"human audio"
    );
    assert!(body["local_playback_error"].is_null());
    upstream.shutdown();
}

#[tokio::test]
async fn audio_chapter_info_local_falls_back_to_backup_url_when_main_fails() {
    // The audio CDN occasionally aborts transfers mid-body; the local rewrite
    // must walk the stream's backup URLs before reporting failure.
    let model = json!({
        "media_type": "audio",
        "video_list": [{
            "main_url": "https://cdn.invalid/broken.m4a",
            "backup_url": "https://cdn.invalid/mirror.m4a",
            "encrypt_info": {
                "encrypt": true,
                "encryption_method": "cenc-aes-ctr",
                "spade_a": AUDIO_SPADE_A
            }
        }]
    });
    let payload = json!({
        "code": 0,
        "message": "SUCCESS",
        "data": [{
            "item_id": "ITEM-1",
            "video_model": model.to_string()
        }]
    });
    let upstream = MockUpstream::start(move |req| {
        if req.path.ends_with("/broken.m4a") {
            return MockReply {
                status: 200,
                headers: Vec::new(),
                body: Vec::new(),
            };
        }
        if req.path.ends_with("/mirror.m4a") {
            return MockReply {
                status: 200,
                headers: Vec::new(),
                body: b"mirror audio".to_vec(),
            };
        }
        MockReply::json(payload.clone())
    })
    .await;
    let dir = TempDir::new("audio-backup-fallback");
    let server = server_with(&dir, &upstream.origin).await;

    let (status, body) = json_body(
        dispatch(
            &server,
            &api_get(
                "/api/v1/audio/books/BOOK-1/chapters/ITEM-1",
                "tone_id=5&local=1",
            ),
        )
        .await,
    )
    .await;
    assert_eq!(status, 200);
    let row = &body["data"][0];
    assert_eq!(row["playable_url"], "/src/audio2_BOOK_1_ITEM_1_5.m4a");
    assert_eq!(row["playable_source"], "local");
    assert_eq!(
        std::fs::read(dir.join("src/audio2_BOOK_1_ITEM_1_5.m4a")).unwrap(),
        b"mirror audio"
    );
    assert!(body["local_playback_error"].is_null());
    upstream.shutdown();
}
