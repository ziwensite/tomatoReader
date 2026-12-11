//! Exercise codec rejection through the real dispatcher, including the raw
//! response and download fallbacks that extractor-only tests cannot cover.

mod common;

use common::{build_server, pool_json, MockReply, MockUpstream, TempDir};
use fqapi_core::dispatch::{dispatch, Request};
use fqapi_core::endpoints::Server;
use serde_json::{json, Value};

const ALLOWED_URL: &str = "https://example.invalid/h264.mp4";
const REJECTED_URL: &str = "https://example.invalid/bytevc2.mp4";
const SPADE_A: &str = "kbwf80+1N+V9nwHQSp431GWvLeBlqizTYJ0o5FOrHuZhqimysg==";
const KEY_HEX: &str = "4990a92de837e29e18031a370ab744e6";

fn response_shapes(variants: Vec<Value>) -> Vec<(&'static str, Value)> {
    let video_map: serde_json::Map<String, Value> = variants
        .iter()
        .enumerate()
        .map(|(i, v)| (format!("video_{i}"), v.clone()))
        .collect();
    let shortplay = json!({"key_seed": "AAAA", "video_list": video_map});
    let array_model = json!({"video_list": variants});
    vec![
        (
            "shortplay object",
            json!({"data": {"video_model": shortplay}}),
        ),
        (
            "shortplay string",
            json!({"data": {"video_model": shortplay.to_string()}}),
        ),
        (
            "nested shortplay",
            json!({"data": {"episode": {"video_model": shortplay}}}),
        ),
        (
            "array object",
            json!({"data": {"video_model": array_model}}),
        ),
        (
            "nested array string",
            json!({"data": {"episode": {"video_model": array_model.to_string()}}}),
        ),
        (
            "phoenix play info",
            json!({"data": {"video_info_list_map": {"episode": [
                {"play_info_list": variants}
            ]}}}),
        ),
    ]
}

async fn request_video(server: &Server, query: &str) -> (u16, Value) {
    let response = dispatch(
        server,
        &Request {
            method: "GET".to_string(),
            path: "/api/v1/videos/episode".to_string(),
            query: query.to_string(),
            ..Default::default()
        },
    )
    .await;
    let status = response.status;
    let body = response.into_bytes().await.expect("response body");
    (
        status,
        serde_json::from_slice(&body).expect("JSON response"),
    )
}

fn assert_rejected(status: u16, body: &Value, context: &str) {
    assert_eq!(status, 500, "{context}: {body}");
    assert_eq!(body["success"], false, "{context}: {body}");
    assert_eq!(body["error"], "该视频暂不支持播放", "{context}: {body}");
    assert!(!body.to_string().contains("https://"), "{context}: {body}");
}

#[tokio::test]
async fn bytevc2_only_is_terminal_across_response_shapes_and_modes() {
    for codec in [
        json!({"codec_type": "ByTeVc2"}),
        json!({"video_meta": {"codec_type": "BYTEVC2"}}),
        json!({"gear_des_key": "bytevc2_1080p"}),
    ] {
        let mut variant = codec;
        variant["main_url"] = json!(REJECTED_URL);
        for (name, payload) in response_shapes(vec![variant]) {
            let upstream = MockUpstream::start(move |_| MockReply::json(payload.clone())).await;
            let dir = TempDir::new("video-codec-reject");
            let server =
                build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
            for mode in ["mode=stream", ""] {
                let (status, body) = request_video(&server, mode).await;
                assert_rejected(status, &body, &format!("{name}, {mode}"));
            }
            assert!(upstream
                .requests()
                .iter()
                .all(|r| !r.path.ends_with(".mp4")));
        }
    }
}

#[tokio::test]
async fn missing_or_invalid_seed_cannot_hide_codec_rejection() {
    for seed in [Value::Null, json!(""), json!("invalid!")] {
        let payload = json!({"data": {"video_model": {
            "key_seed": seed,
            "video_list": {"video_1": {
                "codec_type": "bytevc2", "main_url": REJECTED_URL
            }}
        }}});
        let upstream = MockUpstream::start(move |_| MockReply::json(payload.clone())).await;
        let dir = TempDir::new("video-codec-seed");
        let server =
            build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
        let (status, body) = request_video(&server, "mode=stream").await;
        assert_rejected(status, &body, "invalid seed");
    }
}

#[tokio::test]
async fn mixed_variants_keep_h264_preference_across_response_shapes() {
    // Put H.264 first: blindly taking the last array entry would pick bytevc2,
    // and filtering without ranking would pick H.265 at the same quality.
    let variants = vec![
        json!({"main_url": ALLOWED_URL, "codec_type": "h264", "vwidth": 720}),
        json!({"main_url": "https://example.invalid/h265.mp4", "codec_type": "h265", "vwidth": 720}),
        json!({"main_url": REJECTED_URL, "codec_type": "bytevc2", "vwidth": 1080}),
    ];
    for (name, payload) in response_shapes(variants) {
        let upstream = MockUpstream::start(move |_| MockReply::json(payload.clone())).await;
        let dir = TempDir::new("video-codec-mixed");
        let server =
            build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
        let (status, body) = request_video(&server, "mode=stream").await;
        assert_eq!(status, 200, "{name}: {body}");
        assert_eq!(body["video_url"], ALLOWED_URL, "{name}: {body}");
        assert!(!body.to_string().contains(REJECTED_URL), "{name}: {body}");
    }
}

#[tokio::test]
async fn unrecognized_payload_keeps_legacy_raw_response_compatibility() {
    let payload = json!({"code": 0, "data": {"legacy": {"main_url": ALLOWED_URL}}});
    let expected = payload.clone();
    let upstream = MockUpstream::start(move |_| MockReply::json(payload.clone())).await;
    let dir = TempDir::new("video-codec-legacy");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    for mode in ["mode=stream", ""] {
        let (status, body) = request_video(&server, mode).await;
        assert_eq!(status, 200);
        assert_eq!(body, expected);
    }
}

#[tokio::test]
async fn fallback_rejection_cannot_return_the_original_model_url() {
    let model = json!({
        "fallback_api": "https://example.invalid/fallback",
        "video_list": [{
            "main_url": "https://example.invalid/original.mp4",
            "encrypt_info": {"encrypt": true}
        }]
    });
    for data in [
        json!({"video_model": model}),
        json!({"episode": {"video_model": model.to_string()}}),
    ] {
        let upstream = MockUpstream::start(move |req| {
            if req.path == "/fallback" {
                return MockReply::json(json!({"video_info": {"data": {
                    "key_seed": "AAAA", "video_list": {"video_1": {
                        "main_url": REJECTED_URL, "codec_type": "bytevc2"
                    }}
                }}}));
            }
            MockReply::json(json!({"data": data}))
        })
        .await;
        let dir = TempDir::new("video-codec-fallback");
        let server =
            build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
        for mode in ["mode=stream", ""] {
            let (status, body) = request_video(&server, mode).await;
            assert_rejected(status, &body, "fallback rejected");
        }
        let requests = upstream.requests();
        assert!(requests.iter().any(|r| r.path == "/fallback"));
        assert!(requests.iter().all(|r| !r.path.ends_with(".mp4")));
    }
}

#[tokio::test]
async fn download_failure_returns_only_the_selected_url_and_its_key() {
    let upstream = MockUpstream::start(|req| {
        if req.path.ends_with(".mp4") {
            return MockReply::status(500);
        }
        MockReply::json(json!({"data": {"video_model": {
            "key_seed": "AAAA", "video_list": {
                "video_1": {"main_url": ALLOWED_URL, "codec_type": "h264", "spade_a": SPADE_A},
                "video_2": {"main_url": REJECTED_URL, "codec_type": "bytevc2"}
            }
        }}}))
    })
    .await;
    let dir = TempDir::new("video-codec-download");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "").await;
    assert_eq!(status, 200);
    assert_eq!(body["video_url"], ALLOWED_URL);
    assert_eq!(body["key_hex"], KEY_HEX);
    assert!(!body.to_string().contains(REJECTED_URL));
    let requests = upstream.requests();
    assert!(requests.iter().any(|r| r.path == "/h264.mp4"));
    assert!(requests.iter().all(|r| r.path != "/bytevc2.mp4"));
}

#[tokio::test]
async fn successful_download_keeps_the_local_source_contract() {
    let upstream = MockUpstream::start(|req| {
        if req.path == "/h264.mp4" {
            return MockReply {
                status: 200,
                headers: vec![],
                body: b"video fixture".to_vec(),
            };
        }
        MockReply::json(json!({"data": {"episode": {"video_model": {
            "video_list": [{"main_url": ALLOWED_URL, "codec_type": "h264"}]
        }}}}))
    })
    .await;
    let dir = TempDir::new("video-codec-local");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "").await;
    assert_eq!(status, 200);
    assert_eq!(body["video_url"], "/src/episode.mp4");
    assert_eq!(
        body["video_info"]["data"]["video_list"]["video_1"]["main_url"],
        "/src/episode.mp4"
    );
    assert_eq!(
        std::fs::read(dir.join("src/episode.mp4")).unwrap(),
        b"video fixture"
    );
}

/// The shortplay list stops at 720P; the model's `fallback_api` list carries
/// the top tier. The stream response must merge both, or the quality panel
/// silently loses a row (measured 2026-10-12 on the live upstream).
#[tokio::test]
async fn stream_variants_merge_the_fallback_list_so_the_top_tier_survives() {
    let upstream = MockUpstream::start(|req| {
        if req.path == "/fallback" {
            return MockReply::json(json!({"video_info": {"data": {
                "key_seed": "AAAA",
                "video_list": {
                    "video_1": {"main_url": "https://example.invalid/360.mp4",
                        "vwidth": 360, "vheight": 640, "codec_type": "bytevc1", "spade_a": SPADE_A},
                    "video_2": {"main_url": "https://example.invalid/720.mp4",
                        "vwidth": 720, "vheight": 1280, "codec_type": "bytevc1", "spade_a": SPADE_A},
                    "video_3": {"main_url": "https://example.invalid/1080.mp4",
                        "vwidth": 1080, "vheight": 1920, "codec_type": "bytevc1", "spade_a": SPADE_A}
                }
            }}}));
        }
        MockReply::json(json!({"data": {"video_model": {
            "key_seed": "AAAA",
            "fallback_api": "https://example.invalid/fallback",
            "video_list": {
                "video_1": {"main_url": "https://example.invalid/360.mp4",
                    "vwidth": 360, "vheight": 640, "codec_type": "bytevc1", "spade_a": SPADE_A},
                "video_2": {"main_url": "https://example.invalid/720.mp4",
                    "vwidth": 720, "vheight": 1280, "codec_type": "bytevc1", "spade_a": SPADE_A}
            }
        }}}))
    })
    .await;
    let dir = TempDir::new("video-variant-merge");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream").await;
    assert_eq!(status, 200, "{body}");
    let names: Vec<&str> = body["variants"]
        .as_array()
        .expect("variants array")
        .iter()
        .map(|v| v["name"].as_str().expect("variant name"))
        .collect();
    assert_eq!(names, ["1080P", "720P", "360P"], "{body}");
    assert_eq!(
        body["variants"][0]["url"],
        "https://example.invalid/1080.mp4"
    );
    assert_eq!(
        hex::decode(body["variants"][0]["key_hex"].as_str().expect("key"))
            .expect("key_hex must be valid hex")
            .len(),
        16,
        "{body}"
    );
    assert!(upstream.requests().iter().any(|r| r.path == "/fallback"));
}

/// The fallback list's low tiers are often bytevc2. Merging must not smuggle
/// them past the codec gate.
#[tokio::test]
async fn stream_variants_do_not_merge_bytevc2_tiers() {
    let upstream = MockUpstream::start(|req| {
        if req.path == "/fallback" {
            return MockReply::json(json!({"video_info": {"data": {
                "key_seed": "AAAA",
                "video_list": {
                    "video_1": {"main_url": "https://example.invalid/1080.mp4",
                        "vwidth": 1080, "vheight": 1920, "codec_type": "bytevc1", "spade_a": SPADE_A},
                    "video_2": {"main_url": REJECTED_URL,
                        "vwidth": 720, "vheight": 1280, "codec_type": "bytevc2", "spade_a": SPADE_A}
                }
            }}}));
        }
        MockReply::json(json!({"data": {"video_model": {
            "key_seed": "AAAA",
            "fallback_api": "https://example.invalid/fallback",
            "video_list": {
                "video_1": {"main_url": ALLOWED_URL,
                    "vwidth": 360, "vheight": 640, "codec_type": "bytevc1", "spade_a": SPADE_A}
            }
        }}}))
    })
    .await;
    let dir = TempDir::new("video-variant-gate");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream").await;
    assert_eq!(status, 200, "{body}");
    let names: Vec<&str> = body["variants"]
        .as_array()
        .expect("variants array")
        .iter()
        .map(|v| v["name"].as_str().expect("variant name"))
        .collect();
    assert_eq!(names, ["1080P", "360P"], "{body}");
    assert!(!body.to_string().contains(REJECTED_URL), "{body}");
}

#[tokio::test]
async fn v5_gate_can_supply_the_stream_when_legacy_gates_are_empty() {
    let upstream = MockUpstream::start(|req| {
        if req.path.contains("video_tab") {
            return MockReply::json(json!({"data": {"video_model": {
                "key_seed": "AAAA",
                "video_list": {"video_1": {
                    "main_url": ALLOWED_URL, "codec_type": "h264", "spade_a": SPADE_A
                }}
            }}}));
        }
        MockReply::json(json!({}))
    })
    .await;
    let dir = TempDir::new("video-v5-gate");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["video_url"], ALLOWED_URL, "{body}");

    let requests = upstream.requests();
    let v5 = requests
        .iter()
        .find(|r| r.path.contains("video_tab"))
        .expect("signed V5 video_tab request");
    assert_eq!(v5.method, "GET");
    assert!(v5.header("x-medusa").is_some(), "{v5:?}");
    assert!(v5.header("x-helios").is_some(), "{v5:?}");
    assert!(v5.header("x-khronos").is_some(), "{v5:?}");
    assert!(v5.header("x-argus").is_none(), "{v5:?}");
    assert!(v5.header("x-ladon").is_none(), "{v5:?}");
}

/// The signed V5 `video_tab` gate answers with the model one level deeper than
/// the legacy shortplay gate: `data.video_model_data.<video_id>.video_model`
/// holds the model as a JSON string. Measured on the live upstream
/// (2026-12-10, video_id=7691941013878754329): the gate returns a valid
/// payload, but the extractor used to look only at `data.video_model` and
/// `data.<entry>.video_model`, so every episode reported "no stream".
#[tokio::test]
async fn v5_nested_video_model_data_is_extracted() {
    let model = json!({
        "key_seed": "AAAA",
        "video_list": {"video_1": {
            "main_url": ALLOWED_URL, "codec_type": "h264", "spade_a": SPADE_A
        }}
    });
    let upstream = MockUpstream::start(move |req| {
        if req.path.contains("video_tab") {
            let payload = json!({
                "data": {
                    "video_model_data": {
                        "7691941013878754329": {
                            "authorization": "",
                            "expire_time": 1796916533,
                            "video_height": 720,
                            "video_model": model.to_string(),
                            "video_width": 1280,
                        }
                    }
                }
            });
            return MockReply::json(payload);
        }
        MockReply::json(json!({}))
    })
    .await;
    let dir = TempDir::new("video-v5-nested");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["video_url"], ALLOWED_URL, "{body}");
}

/// Some episodes are answered with an upstream error envelope
/// (`{"code":101114,"data":null,"message":"PACK_SERVICE_ERROR"}`). It is valid
/// JSON, so a plain "is it JSON?" check used to treat it as a successful gate
/// and hand the error object to the client instead of a video payload. The
/// error must also name the upstream reason instead of "no stream".
#[tokio::test]
async fn upstream_error_envelope_is_not_reported_as_a_video_payload() {
    let upstream = MockUpstream::start(|_| {
        MockReply::json(json!({
            "code": 101114,
            "data": null,
            "message": "PACK_SERVICE_ERROR"
        }))
    })
    .await;
    let dir = TempDir::new("video-v5-error");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream").await;
    assert_eq!(status, 500, "{body}");
    let error = body["error"].as_str().expect("error message");
    assert!(error.contains("未获取到视频信息"), "{body}");
    assert!(error.contains("PACK_SERVICE_ERROR"), "{body}");
    assert!(
        !body.to_string().contains("\"video_url\""),
        "an error envelope must not pass as a payload: {body}"
    );
}

/// A model offering three tiers. The panel lists them high→low, and the
/// client may ask for one of them by name.
fn three_tier_model() -> Value {
    json!({
        "key_seed": "AAAA",
        "video_list": {
            "video_1": {
                "main_url": "https://example.invalid/t1080.mp4",
                "codec_type": "h264",
                "spade_a": SPADE_A,
                "vwidth": 1080,
                "vheight": 1920
            },
            "video_2": {
                "main_url": "https://example.invalid/t720.mp4",
                "codec_type": "h264",
                "spade_a": SPADE_A,
                "vwidth": 720,
                "vheight": 1280
            },
            "video_3": {
                "main_url": "https://example.invalid/t360.mp4",
                "codec_type": "h264",
                "spade_a": SPADE_A,
                "vwidth": 360,
                "vheight": 640
            }
        }
    })
}

/// The quality list reaches the client with every tier the upstream offers,
/// best first, so the panel can render the row.
#[tokio::test]
async fn the_quality_list_lists_every_tier_best_first() {
    let upstream = MockUpstream::start(|req| {
        if req.path.contains("video_tab") {
            return MockReply::json(json!({"data": {"video_model": three_tier_model()}}));
        }
        MockReply::json(json!({}))
    })
    .await;
    let dir = TempDir::new("video-quality-list");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream").await;
    assert_eq!(status, 200, "{body}");
    let variants = body["variants"].as_array().expect("variants array");
    let names: Vec<&str> = variants
        .iter()
        .map(|v| v["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(names, vec!["1080P", "720P", "360P"], "{body}");
    for variant in variants {
        assert!(
            variant["url"]
                .as_str()
                .unwrap_or_default()
                .starts_with("https://"),
            "{variant}"
        );
        assert!(variant["key_hex"].as_str().is_some(), "{variant}");
    }
}

/// Asking for a specific tier returns that tier's stream instead of the
/// default best one.
#[tokio::test]
async fn a_requested_tier_replaces_the_default_pick() {
    let upstream = MockUpstream::start(|req| {
        if req.path.contains("video_tab") {
            return MockReply::json(json!({"data": {"video_model": three_tier_model()}}));
        }
        MockReply::json(json!({}))
    })
    .await;
    let dir = TempDir::new("video-quality-pick");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream&quality=720P").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["video_url"], "https://example.invalid/t720.mp4",
        "{body}"
    );
}

/// An unknown tier falls back to the default pick instead of failing the
/// request: the client may still be holding a stale label.
#[tokio::test]
async fn an_unknown_tier_falls_back_to_the_default_pick() {
    let upstream = MockUpstream::start(|req| {
        if req.path.contains("video_tab") {
            return MockReply::json(json!({"data": {"video_model": three_tier_model()}}));
        }
        MockReply::json(json!({}))
    })
    .await;
    let dir = TempDir::new("video-quality-unknown");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream&quality=4320P").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["video_url"], "https://example.invalid/t1080.mp4",
        "{body}"
    );
}

/// The tier names are matched case-insensitively, so a client may send "1080p".
#[tokio::test]
async fn a_tier_name_is_matched_case_insensitively() {
    let upstream = MockUpstream::start(|req| {
        if req.path.contains("video_tab") {
            return MockReply::json(json!({"data": {"video_model": three_tier_model()}}));
        }
        MockReply::json(json!({}))
    })
    .await;
    let dir = TempDir::new("video-quality-case");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream&quality=360p").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["video_url"], "https://example.invalid/t360.mp4",
        "{body}"
    );
}

/// The bytevc2 gate is unchanged by the quality parameter: a rejected codec
/// never becomes a tier, so asking for its label cannot smuggle it through.
/// The rejected tier is simply absent from the list, and the request falls
/// back to the one tier that may be played.
#[tokio::test]
async fn a_requested_tier_cannot_smuggle_a_rejected_codec() {
    let upstream = MockUpstream::start(|req| {
        if req.path.contains("video_tab") {
            return MockReply::json(json!({"data": {"video_model": json!({
                "key_seed": "AAAA",
                "video_list": {
                    "video_1": {
                        "main_url": ALLOWED_URL,
                        "codec_type": "h264",
                        "spade_a": SPADE_A,
                        "vwidth": 1080,
                        "vheight": 1920
                    },
                    "video_2": {
                        "main_url": REJECTED_URL,
                        "codec_type": "bytevc2",
                        "spade_a": SPADE_A,
                        "vwidth": 720,
                        "vheight": 1280
                    }
                }
            })}}));
        }
        MockReply::json(json!({}))
    })
    .await;
    let dir = TempDir::new("video-quality-gate");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "mode=stream&quality=720P").await;
    assert_eq!(status, 200, "{body}");
    // The rejected codec is not offered as a tier at all.
    let variants = body["variants"].as_array().expect("variants array");
    assert_eq!(variants.len(), 1, "{body}");
    assert_eq!(variants[0]["name"], "1080P", "{body}");
    assert!(
        !body.to_string().contains("bytevc2"),
        "a rejected codec must not reach the client: {body}"
    );
    assert_eq!(body["video_url"], ALLOWED_URL, "{body}");
}

/// The response reports the tier it actually served, so the client can
/// highlight the matching row instead of guessing. The CDN URLs are signed
/// with a timestamp, so the default pick cannot be matched against the
/// variant list by URL - the content key is the stable identity of a tier.
#[tokio::test]
async fn the_default_pick_reports_the_tier_it_served() {
    let upstream = MockUpstream::start(|req| {
        if req.path.contains("video_tab") {
            return MockReply::json(json!({"data": {"video_model": three_tier_model()}}));
        }
        if req.path.ends_with(".mp4") {
            return MockReply {
                status: 200,
                headers: vec![],
                body: b"video fixture".to_vec(),
            };
        }
        MockReply::json(json!({}))
    })
    .await;
    let dir = TempDir::new("video-quality-default");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["quality"], "1080P", "{body}");
    // The served file is cached per tier, so switching does not reuse the
    // previous tier's bytes.
    assert_eq!(body["video_url"], "/src/episode_1080P.mp4", "{body}");
}

/// A requested tier is served and reported under that tier's name.
#[tokio::test]
async fn a_requested_tier_reports_its_own_name() {
    let upstream = MockUpstream::start(|req| {
        if req.path.contains("video_tab") {
            return MockReply::json(json!({"data": {"video_model": three_tier_model()}}));
        }
        if req.path.ends_with(".mp4") {
            return MockReply {
                status: 200,
                headers: vec![],
                body: b"video fixture".to_vec(),
            };
        }
        MockReply::json(json!({}))
    })
    .await;
    let dir = TempDir::new("video-quality-served");
    let server = build_server(&dir, Some(upstream.origin.clone()), &[], &[], &pool_json(5)).await;
    let (status, body) = request_video(&server, "quality=720P").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["quality"], "720P", "{body}");
    assert_eq!(body["video_url"], "/src/episode_720P.mp4", "{body}");
}
