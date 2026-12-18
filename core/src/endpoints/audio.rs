//! Audio endpoints: book detail, chapter playinfo, audio play, and the
//! speech-text timeline.

use futures::future::BoxFuture;
use serde_json::{json, Map, Value};

use crate::endpoints::base::{
    dragon_read_headers, Upstream, UpstreamMode, UpstreamRequestSpec, HOST_FQNOVEL,
};
use crate::endpoints::util::{default_val, int_default, raw_json, reading_724_params, set_param};
use crate::endpoints::{Ctx, Params, Server};
use crate::error::{ApiError, ApiResult};

/// Audio book detail: GET /api/v1/audio/books/{id}.
const AUDIO_BOOK_DETAIL_PATH: &str = "/reading/bookapi/audio/detail/";

fn handle_book_detail<'a>(ctx: &'a Ctx, params: &'a Params) -> BoxFuture<'a, ApiResult<Value>> {
    Box::pin(async move {
        let book_id = params.get_str("book_id");
        if book_id.is_empty() {
            return Err(ApiError::BadRequest("缺少book_id参数".to_string()));
        }

        let mut p = reading_724_params();
        set_param(&mut p, "version", "v3");
        set_param(&mut p, "book_id", book_id);

        Upstream::new(ctx.up.clone())
            .json(&UpstreamRequestSpec {
                mode: UpstreamMode::DeviceSigned,
                host: HOST_FQNOVEL.to_string(),
                path: AUDIO_BOOK_DETAIL_PATH.to_string(),
                params: p,
                headers: dragon_read_headers(),
                ..Default::default()
            })
            .await
    })
}

/// Audio chapter playinfo: GET /api/v1/audio/books/{id}/chapters/{cid}.
const AUDIO_CHAPTER_INFO_PATH: &str = "/reading/reader/audio/playinfo/";

fn handle_chapter_info<'a>(ctx: &'a Ctx, params: &'a Params) -> BoxFuture<'a, ApiResult<Value>> {
    Box::pin(async move {
        let book_id = params.get_str("book_id");
        let chapter_id = params.get_str("chapter_id");
        if book_id.is_empty() || chapter_id.is_empty() {
            return Err(ApiError::BadRequest(
                "缺少参数: book_id / chapter_id 均为必填".to_string(),
            ));
        }
        let tone_id = default_val(&params.get_str("tone_id"), "0");

        let mut p = reading_724_params();
        set_param(&mut p, "book_id", &book_id);
        set_param(&mut p, "item_ids", &chapter_id);
        set_param(&mut p, "tone_id", &tone_id);
        set_param(&mut p, "req_type", "0");
        set_param(&mut p, "is_local_book", "false");

        let spec = UpstreamRequestSpec {
            mode: UpstreamMode::DeviceSigned,
            host: HOST_FQNOVEL.to_string(),
            path: AUDIO_CHAPTER_INFO_PATH.to_string(),
            params: p,
            headers: dragon_read_headers(),
            ..Default::default()
        };
        // The playinfo upstream occasionally answers a perfectly valid signed
        // request with an empty body ("EOF while parsing"), which looks exactly
        // like a tone the book does not have. Retry before surfacing it.
        let mut payload = None;
        let mut last_err = None;
        for attempt in 0..3 {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(400 * attempt as u64)).await;
            }
            match Upstream::new(ctx.up.clone()).json(&spec.clone()).await {
                Ok(v) => {
                    payload = Some(v);
                    break;
                }
                Err(err) => {
                    let text = err.to_string();
                    let transient = text.contains("EOF while parsing");
                    log::warn!("[audio] playinfo 第 {} 次请求失败: {text}", attempt + 1);
                    last_err = Some(err);
                    if !transient {
                        break;
                    }
                }
            }
        }
        let mut payload = match payload {
            Some(v) => v,
            None => {
                return Err(last_err
                    .unwrap_or_else(|| ApiError::Internal("playinfo request failed".to_string())))
            }
        };
        patch_playinfo_keys(&mut payload);
        // `local=1` mirrors audio_play: turn the chapter's encrypted CENC
        // stream into a same-origin `/src/...` URL. This playinfo endpoint is
        // the one that actually serves human-audio books; video_model/mget
        // rejects them with 4004.
        if params.get_str("local") == "1" {
            if let Err(err) = attach_local_playback_urls_playinfo(
                ctx,
                &mut payload,
                &book_id,
                &tone_id,
                &chapter_id,
            )
            .await
            {
                payload["local_playback_error"] = json!(err);
            }
        }
        Ok(payload)
    })
}

/// Derives key_hex for every encrypted stream inside an embedded
/// video_model JSON string; returns whether anything changed.
fn patch_model_stream_keys(model: &mut Map<String, Value>) -> bool {
    let Some(list) = model.get_mut("video_list").and_then(|v| v.as_array_mut()) else {
        return false;
    };
    let mut changed = false;
    for item in list.iter_mut() {
        let Some(stream) = item.as_object_mut() else {
            continue;
        };
        let Some(encryption) = stream
            .get_mut("encrypt_info")
            .and_then(|v| v.as_object_mut())
        else {
            continue;
        };
        if !encryption
            .get("encrypt")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let spade_a = encryption
            .get("spade_a")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let key = crate::endpoints::video::derive_spade_content_key(&spade_a);
        if key.len() != 16 {
            continue;
        }
        encryption.insert("key_hex".to_string(), Value::String(hex::encode(&key)));
        changed = true;
    }
    changed
}

/// patchPlayinfoKeys: the playinfo answer nests the streams in
/// data[].video_model (a JSON string).
fn patch_playinfo_keys(v: &mut Value) {
    let Some(root) = v.as_object_mut() else {
        return;
    };
    let Some(rows) = root.get_mut("data").and_then(|d| d.as_array_mut()) else {
        return;
    };
    for row in rows.iter_mut() {
        let Some(entry) = row.as_object_mut() else {
            continue;
        };
        let raw_model = match entry.get("video_model").and_then(|v| v.as_str()) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => continue,
        };
        let Some(mut model) = crate::endpoints::video::decode_video_model_str(&raw_model) else {
            continue;
        };
        if !patch_model_stream_keys(&mut model) {
            continue;
        }
        if let Ok(patched) = serde_json::to_string(&model) {
            entry.insert("video_model".to_string(), Value::String(patched));
        }
    }
}

/// patchEncryptedAudioKeys: the audio player host nests the streams in
/// data.video_model_datas[].video_model (a JSON string).
fn patch_encrypted_audio_keys(v: &mut Value) {
    let Some(root) = v.as_object_mut() else {
        return;
    };
    let Some(data) = root.get_mut("data").and_then(|d| d.as_object_mut()) else {
        return;
    };
    let Some(rows) = data
        .get_mut("video_model_datas")
        .and_then(|r| r.as_array_mut())
    else {
        return;
    };
    for row in rows.iter_mut() {
        let Some(row_map) = row.as_object_mut() else {
            continue;
        };
        let raw_model = match row_map.get("video_model").and_then(|v| v.as_str()) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => continue,
        };
        let Some(mut model) = crate::endpoints::video::decode_video_model_str(&raw_model) else {
            continue;
        };
        if !patch_model_stream_keys(&mut model) {
            continue;
        }
        if let Ok(patched) = serde_json::to_string(&model) {
            row_map.insert("video_model".to_string(), Value::String(patched));
        }
    }
}

/// A playable audio stream selected from an upstream `video_model`.
#[derive(Debug)]
struct AudioStream {
    /// Candidate download URLs in preference order (main first, backups
    /// after): the CDN hosts occasionally abort a transfer mid-body, so the
    /// caller retries down the list before giving up on the chapter.
    urls: Vec<String>,
    key: Vec<u8>,
    encrypted: bool,
}

/// Resolves every candidate URL of one stream row (main + backups) to
/// `http(s)` strings. Encrypted rows carry obfuscated or plain URLs; both
/// shapes appear in the wild.
fn stream_candidate_urls(info: &Map<String, Value>) -> Vec<String> {
    let mut urls = Vec::new();
    for key in ["main_url", "backup_url", "backup_url_1"] {
        let Some(raw) = info.get(key).and_then(|v| v.as_str()) else {
            continue;
        };
        let mut candidate = raw.to_string();
        if !candidate.starts_with("http") {
            let Ok(decoded) = crate::endpoints::video::audio_b64_decode(raw) else {
                continue;
            };
            candidate = String::from_utf8_lossy(&decoded)
                .trim_end_matches('\0')
                .to_string();
        }
        if candidate.starts_with("http") && !urls.contains(&candidate) {
            urls.push(candidate);
        }
    }
    urls
}

fn stream_content_key(info: &Map<String, Value>) -> Vec<u8> {
    let encryption = info.get("encrypt_info").and_then(|v| v.as_object());
    if let Some(hex_key) = encryption
        .and_then(|e| e.get("key_hex"))
        .and_then(|v| v.as_str())
    {
        if let Ok(key) = hex::decode(hex_key) {
            if matches!(key.len(), 16 | 24 | 32) {
                return key;
            }
        }
    }
    let spade_a = encryption
        .and_then(|e| e.get("spade_a"))
        .or_else(|| info.get("spade_a"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    crate::endpoints::video::derive_spade_content_key(spade_a)
}

/// Pick the first stream the local player can use. Encrypted rows are kept
/// only when the upstream key patch produced a usable CENC key; the actual
/// download/decrypt is deferred to the caller.
fn select_audio_stream(model: &Map<String, Value>) -> Option<AudioStream> {
    if model
        .get("media_type")
        .and_then(|v| v.as_str())
        .is_some_and(|t| t != "audio")
    {
        return None;
    }
    let streams = model.get("video_list")?.as_array()?;
    let key_seed = model
        .get("key_seed")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .and_then(|s| crate::endpoints::video::audio_b64_decode(s).ok());

    for value in streams {
        let Some(info) = value.as_object() else {
            continue;
        };
        let encryption = info.get("encrypt_info").and_then(|v| v.as_object());
        let encrypted = encryption
            .and_then(|e| e.get("encrypt"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || encryption
                .and_then(|e| e.get("encryption_method"))
                .and_then(|v| v.as_str())
                .is_some_and(|m| m.to_ascii_lowercase().contains("cenc"));

        let resolved = crate::endpoints::video::decrypt_variant_entry(info, key_seed.as_deref());
        let mut urls: Vec<String> = match &resolved {
            Some((url, _)) if url.starts_with("http") => vec![url.clone()],
            _ => Vec::new(),
        };
        if urls.is_empty() {
            urls = stream_candidate_urls(info);
        }
        if urls.is_empty() {
            continue;
        }

        let key = if encrypted {
            let key = stream_content_key(info);
            if !key.is_empty() {
                key
            } else if let Some((_, derived)) = resolved {
                derived
            } else {
                continue;
            }
        } else {
            Vec::new()
        };
        return Some(AudioStream {
            urls,
            key,
            encrypted,
        });
    }
    None
}

/// With `local=1`, rewrite the requested chapter's stream into a browser-
/// playable URL. Encrypted streams are cached in `src/` and decrypted there;
/// plain URLs are passed through unchanged. A failure here must not hide the
/// upstream payload, so the caller records it as a diagnostics field and the
/// UI can still fall back to TTS.
async fn attach_local_playback_urls(
    ctx: &Ctx,
    payload: &mut Value,
    book_id: &str,
    tone_id: &str,
    preferred_item_id: &str,
) -> Result<(), String> {
    let Some(rows) = payload
        .get_mut("data")
        .and_then(|d| d.get_mut("video_model_datas"))
        .and_then(|r| r.as_array_mut())
    else {
        return Ok(());
    };
    attach_local_playback_to_rows(ctx, rows, book_id, tone_id, preferred_item_id).await
}

/// Same rewrite for the playinfo shape, where the chapter rows live directly
/// in `data[]` instead of `data.video_model_datas[]`.
async fn attach_local_playback_urls_playinfo(
    ctx: &Ctx,
    payload: &mut Value,
    book_id: &str,
    tone_id: &str,
    preferred_item_id: &str,
) -> Result<(), String> {
    let Some(rows) = payload.get_mut("data").and_then(|r| r.as_array_mut()) else {
        return Ok(());
    };
    attach_local_playback_to_rows(ctx, rows, book_id, tone_id, preferred_item_id).await
}

async fn attach_local_playback_to_rows(
    ctx: &Ctx,
    rows: &mut [Value],
    book_id: &str,
    tone_id: &str,
    preferred_item_id: &str,
) -> Result<(), String> {
    let mut last_error = None;
    for row in rows.iter_mut() {
        let Some(map) = row.as_object_mut() else {
            continue;
        };
        let item_id = map
            .get("item_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !preferred_item_id.is_empty() && item_id != preferred_item_id {
            continue;
        }
        let Some(raw_model) = map.get("video_model").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(model) = crate::endpoints::video::decode_video_model_str(raw_model) else {
            continue;
        };
        let Some(stream) = select_audio_stream(&model) else {
            continue;
        };
        if !stream.encrypted {
            map.insert(
                "playable_url".to_string(),
                json!(stream.urls.first().cloned().unwrap_or_default()),
            );
            map.insert("playable_source".to_string(), json!("upstream"));
            continue;
        }
        if stream.key.is_empty() {
            continue;
        }

        // Prefix v2: older caches were decrypted with a wrong `mp4a` sample
        // entry on Opus tones (undecodable in the browser); the bump forces
        // them to be regenerated with the codec-aware rewrite.
        let cache_id = format!(
            "audio2_{}_{}_{}",
            sanitize_cache_part(book_id),
            sanitize_cache_part(&item_id),
            sanitize_cache_part(tone_id)
        );
        // The audio CDN hosts occasionally abort a transfer mid-body; try
        // every candidate URL (main first, backups after) before giving up.
        let mut cached = None;
        let mut last_download_err = String::new();
        for candidate in &stream.urls {
            match crate::endpoints::video::download_and_save_media(
                ctx,
                &cache_id,
                candidate,
                &stream.key,
                "",
                ".m4a",
            )
            .await
            {
                Ok(url) => {
                    cached = Some(url);
                    break;
                }
                Err(err) => {
                    log::warn!("[audio] 真人音频候选地址下载失败 {item_id}: {err}");
                    last_download_err = err;
                }
            }
        }
        match cached {
            Some(url) => {
                map.insert("playable_url".to_string(), json!(url));
                map.insert("playable_source".to_string(), json!("local"));
            }
            None => {
                log::warn!("[audio] 真人音频缓存失败 {item_id}: {last_download_err}");
                last_error = Some(last_download_err);
            }
        }
    }
    match last_error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn sanitize_cache_part(value: &str) -> String {
    let safe: String = value
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if safe.is_empty() {
        "x".to_string()
    } else {
        safe
    }
}

/// Audio playback: POST /api/v1/audio/play.
const AUDIO_PLAY_HOST: &str = "https://api5-sinfonlineb.novelfm.com";
const AUDIO_PLAY_PATH: &str = "/novelfm/playerapi/video_model/mget/v1";

fn handle_play<'a>(ctx: &'a Ctx, params: &'a Params) -> BoxFuture<'a, ApiResult<Value>> {
    Box::pin(async move {
        let item_ids = params.get_str("item_ids");
        let book_id = params.get_str("book_id");
        if item_ids.is_empty() || book_id.is_empty() {
            return Err(ApiError::BadRequest(
                "缺少参数: item_ids / book_id 均为必填".to_string(),
            ));
        }

        let play_url = format!(
            "{AUDIO_PLAY_HOST}{AUDIO_PLAY_PATH}?{}",
            crate::endpoints::wkcontent::WKCONTENT_FIXED_QUERY_SUFFIX
        );

        let ids: Vec<String> = item_ids.split(',').map(|s| s.trim().to_string()).collect();
        let body = serde_json::to_vec(&json!({
            "audio_type": 0,
            "bgm_used": 0,
            "book_id": book_id,
            "device_score": 0,
            "item_ids": ids,
            "multi_shift": false,
            "source": "default",
            "tone_id": int_default(&params.get_str("tone_id"), 0),
            "user_select_start_para": 0,
            "user_select_start_para_off": 0,
        }))
        .map_err(|e| ApiError::Internal(format!("marshal audio play body: {e}")))?;

        let spec = UpstreamRequestSpec {
            // DeviceSigned makes the upstream client rotate the pooled device
            // on a device-class rejection. Signed mode would resend the exact
            // same request repeatedly, which never recovers from a rejected
            // device and only wastes latency.
            mode: UpstreamMode::DeviceSigned,
            raw_url: Some(play_url),
            body: Some(body),
            headers: {
                let mut headers = crate::endpoints::wkcontent::wkcontent_headers();
                headers.push((
                    "Content-Type".to_string(),
                    "application/json; charset=utf-8".to_string(),
                ));
                headers
            },
            ..Default::default()
        };

        let raw = Upstream::new(ctx.up.clone()).raw(&spec).await?;
        let mut v = raw_json(&raw)?;
        patch_encrypted_audio_keys(&mut v);
        // The desktop player asks for `local=1` so encrypted CENC audio is
        // turned into a same-origin `/src/...` URL the browser can play.
        // Other callers keep receiving the unmodified upstream shape.
        if params.get_str("local") == "1" {
            let requested = ids.first().cloned().unwrap_or_default();
            let tone_id = params.get_str("tone_id");
            if let Err(err) =
                attach_local_playback_urls(ctx, &mut v, &book_id, &tone_id, &requested).await
            {
                v["local_playback_error"] = json!(err);
            }
        }
        // Pass the upstream code/message through instead of hard-coding success.
        // The UI relies on a non-zero code to fall back to local TTS; masking
        // upstream failures as success hides the real cause from diagnostics.
        let code = v.get("code").cloned().unwrap_or_else(|| json!(0));
        let message = v
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("success")
            .to_string();
        Ok(json!({
            "code": code,
            "message": message,
            "video_info": v,
        }))
    })
}

/// Audio timeline: the speech-text request from audio_timeline.go.
pub const AUDIO_SPEECH_TEXT_HOST: &str = "https://api-sinfonlinea.fanqiesdk.com";
pub const AUDIO_SPEECH_TEXT_PATH: &str = "/api/novel/audio/speech/text/v1/";

fn handle_timeline<'a>(ctx: &'a Ctx, params: &'a Params) -> BoxFuture<'a, ApiResult<Value>> {
    Box::pin(async move {
        let item_id = default_val(&params.get_str("item_id"), &params.get_str("item_ids"));
        if item_id.is_empty() {
            return Err(ApiError::BadRequest("缺少item_id参数".to_string()));
        }
        let genre = default_val(&params.get_str("genre"), "4");
        let tone_id = default_val(&params.get_str("tone_id"), "99");

        let mut p: Vec<(String, String)> = Vec::new();
        set_param(&mut p, "item_id", item_id);
        set_param(&mut p, "genre", genre);
        set_param(&mut p, "tone_id", tone_id);
        for (k, v) in [
            ("device_platform", "android"),
            ("os", "android"),
            ("ssmix", "a"),
            ("aid", "6589"),
            ("app_name", "gold_browser"),
            ("version_code", "150800"),
            ("version_name", "15.8.0"),
            ("manifest_version_code", "15800"),
            // Aligned with the wkcontent reference implementation: 158004 was
            // a stray extra digit that produced a different upstream request.
            ("update_version_code", "15800"),
            ("ab_group", "94569,102754"),
            ("ab_feature", "94563,102749"),
            ("resolution", "1080*1920"),
            ("dpi", "480"),
            ("device_type", "FRD-AL10"),
            ("device_brand", "honor"),
            ("language", "zh"),
            ("os_api", "28"),
            ("os_version", "9"),
            ("ac", "wifi"),
            ("current_launch_mode", "enter_launch"),
            ("pass_through", "update64"),
            ("recommend_switch", "true"),
            ("current_launch_mode_hot", "enter_launch"),
            ("is_db", "0"),
            ("today_first_launch_mode", "enter_launch"),
            ("dq_param", "1"),
            ("isTTWebViewHeifSupport", "0"),
            ("plugin", "0"),
            ("openlive_plugin_status", "0"),
            ("client_vid", "13599182,15697199,13812938"),
            ("rom_version", "28"),
            ("iid", "{install_id}"),
            ("device_id", "{device_id}"),
        ] {
            set_param(&mut p, k, v);
        }

        Upstream::new(ctx.up.clone())
            .json(&UpstreamRequestSpec {
                mode: UpstreamMode::DeviceSigned,
                host: AUDIO_SPEECH_TEXT_HOST.to_string(),
                path: AUDIO_SPEECH_TEXT_PATH.to_string(),
                params: p,
                headers: dragon_read_headers(),
                ..Default::default()
            })
            .await
    })
}

pub fn register(s: &mut Server) {
    s.add_route("audio_book_detail", handle_book_detail);
    s.add_route("audio_chapter_info", handle_chapter_info);
    s.add_route("audio_play", handle_play);
    s.add_route("audio_timeline", handle_timeline);
}

#[cfg(test)]
mod key_vectors {
    //! key_hex golden vectors from the reference test suite.

    use super::*;
    use serde_json::json;

    fn audio_model(spade_a: &str, kid: &str) -> String {
        format!(
            r#"{{"status":10,"media_type":"audio","video_duration":229.96,"video_list":[{{"main_url":"https://cdn/x","backup_url":"https://cdn/y","encrypt_info":{{"encrypt":true,"kid":"{kid}","spade_a":"{spade_a}","encryption_method":"cenc-aes-ctr"}}}}]}}"#
        )
    }

    #[test]
    fn patches_cenc_audio_keys_in_the_audio_play_shape() {
        let model = audio_model(
            "l7wZ+1azG8pUsS7NVIcYzWKCGvlWhCrVV5sa1lWsK+NnqC+2tg==",
            "692e7c06f8818b927094fff40092363a",
        );
        let mut value = json!({
            "data": { "video_model_datas": [ { "item_id": "7579131531361258521", "video_model": model } ] }
        });
        patch_encrypted_audio_keys(&mut value);

        let raw = value["data"]["video_model_datas"][0]["video_model"]
            .as_str()
            .unwrap();
        let parsed: Value = serde_json::from_str(raw).unwrap();
        let enc = &parsed["video_list"][0]["encrypt_info"];
        assert_eq!(enc["key_hex"], "61826b7eceb342a9ad4fd9d7556be625");
        assert_eq!(enc["encryption_method"], "cenc-aes-ctr");
    }

    #[test]
    fn leaves_plain_audio_streams_untouched() {
        let model =
            r#"{"status":10,"media_type":"audio","video_list":[{"main_url":"https://cdn/x"}]}"#;
        let mut value = json!({
            "data": { "video_model_datas": [ { "video_model": model } ] }
        });
        patch_encrypted_audio_keys(&mut value);
        assert_eq!(
            value["data"]["video_model_datas"][0]["video_model"],
            json!(model)
        );
    }

    #[test]
    fn patches_playinfo_keys_in_the_chapter_shape() {
        let model = audio_model(
            "nbwTwF23F/5phBHDb4Qjz3KBC/lBtzrJcLI4y2qGEc9dhRWhoQ==",
            "677752d8f8818bb4b2223c0e00f7a81a",
        );
        let mut value = json!({
            "code": 0,
            "data": [ { "item_id": "7181453438667096588", "video_model": model } ]
        });
        patch_playinfo_keys(&mut value);

        let raw = value["data"][0]["video_model"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(
            parsed["video_list"][0]["encrypt_info"]["key_hex"],
            "0f7a32fda0f04388ba27cf1d0a95b024"
        );
    }

    #[test]
    fn selects_plain_upstream_stream_without_a_content_key() {
        let model = json!({
            "media_type": "audio",
            "video_list": [{"main_url": "https://cdn/x/voice.m4a"}]
        });
        let stream = select_audio_stream(model.as_object().unwrap()).expect("plain stream");
        assert_eq!(stream.urls, ["https://cdn/x/voice.m4a"]);
        assert!(stream.key.is_empty());
        assert!(!stream.encrypted);
    }

    #[test]
    fn selects_encrypted_stream_with_patched_key() {
        let model = json!({
            "media_type": "audio",
            "video_list": [{
                "main_url": "https://cdn/x/voice.m4a",
                "encrypt_info": {
                    "encrypt": true,
                    "encryption_method": "cenc-aes-ctr",
                    "key_hex": "61826b7eceb342a9ad4fd9d7556be625"
                }
            }]
        });
        let stream = select_audio_stream(model.as_object().unwrap()).expect("encrypted stream");
        assert_eq!(stream.urls, ["https://cdn/x/voice.m4a"]);
        assert_eq!(stream.key.len(), 16);
        assert!(stream.encrypted);
    }

    #[test]
    fn skips_encrypted_stream_when_no_key_is_available() {
        let model = json!({
            "media_type": "audio",
            "video_list": [{
                "main_url": "https://cdn/x/voice.m4a",
                "encrypt_info": {"encrypt": true, "encryption_method": "cenc-aes-ctr"}
            }]
        });
        assert!(select_audio_stream(model.as_object().unwrap()).is_none());
    }
}
