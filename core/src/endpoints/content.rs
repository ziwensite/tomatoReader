//! `content` endpoint.

use futures::future::BoxFuture;
use serde_json::{json, Map, Value};

use crate::endpoints::base::{dragon_read_headers, Upstream, UpstreamMode, UpstreamRequestSpec};
use crate::endpoints::dhcontent::fetch_novel_reader_content;
use crate::endpoints::full::get_chapters;
use crate::endpoints::{Ctx, Params, Server};
use crate::error::{ApiError, ApiResult};

use crate::endpoints::util::build_content_url;

async fn handle_single(
    ctx: &Ctx,
    item_id: &str,
    api_type: &str,
    book_id_hint: &str,
) -> ApiResult<Value> {
    let up = Upstream::new(ctx.up.clone());
    let (raw, dev) = up
        .raw_with_device(&UpstreamRequestSpec {
            mode: UpstreamMode::DeviceSigned,
            raw_url: Some(build_content_url(item_id, api_type)),
            headers: dragon_read_headers(),
            ..Default::default()
        })
        .await?;

    let payload: Value = match serde_json::from_slice(&raw) {
        Ok(payload) => payload,
        Err(err) => {
            // An empty upstream body is not a decryption problem. The export
            // path uses the CM-backed `full` endpoint, which often still has
            // the chapter when the legacy single-chapter endpoint returns
            // nothing. Reuse it before surfacing a JSON parse error.
            return full_fallback_response(ctx, item_id, book_id_hint)
                .await
                .map_err(|_| ApiError::Internal(format!("parse upstream json: {err}")));
        }
    };
    let content = payload
        .get("data")
        .and_then(|d| d.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();
    if content.is_empty() {
        return crate::endpoints::util::raw_json(&raw);
    }

    match crate::crypto::decrypt_upstream(&content, &dev.secret_key) {
        Ok(plain) => {
            let text = String::from_utf8_lossy(&plain).into_owned();
            crate::endpoints::util::set_content_in_place(&raw, &text)
        }
        Err(err) => {
            let mut book_id = book_id_hint.to_string();
            if book_id.is_empty() {
                book_id = payload
                    .get("data")
                    .and_then(|d| d.get("novel_data"))
                    .and_then(|n| n.get("book_id"))
                    .and_then(|b| b.as_str())
                    .unwrap_or("")
                    .to_string();
            }
            match fallback_single_from_full(ctx, &raw, item_id, &book_id).await {
                Ok(v) => Ok(v),
                Err(_) => Err(ApiError::Internal(format!("decrypt content: {err}"))),
            }
        }
    }
}

async fn full_fallback_content(
    ctx: &Ctx,
    item_id: &str,
    book_id: &str,
) -> ApiResult<(String, String)> {
    if book_id.is_empty() {
        return Err(ApiError::Internal(
            "missing book_id for full fallback".to_string(),
        ));
    }
    let full_resp = get_chapters(ctx, book_id, &[item_id.to_string()]).await?;
    let (content, title, ok) = full_item_content(&full_resp, item_id);
    if !ok {
        return Err(ApiError::Internal(
            "full fallback content missing".to_string(),
        ));
    }
    let content = if !title.is_empty() && !content.contains(&title) {
        format!("{title}\n{content}")
    } else {
        content
    };
    Ok((content, title))
}

/// Builds the same `data.content` envelope the reader expects when the legacy
/// single-chapter endpoint delivered no parseable body at all.
async fn full_fallback_response(ctx: &Ctx, item_id: &str, book_id: &str) -> ApiResult<Value> {
    let (content, title) = full_fallback_content(ctx, item_id, book_id).await?;
    Ok(json!({
        "code": 200,
        "message": "success",
        "data": {
            "content": content,
            "title": title,
            "item_id": item_id,
            "book_id": book_id,
            "via": "full-fallback",
        }
    }))
}

async fn fallback_single_from_full(
    ctx: &Ctx,
    raw: &[u8],
    item_id: &str,
    book_id: &str,
) -> ApiResult<Value> {
    let (content, _) = full_fallback_content(ctx, item_id, book_id).await?;
    crate::endpoints::util::set_content_in_place(raw, &content)
}

/// `fullItemContent`. Accepts both the object map and the array shape the
/// export path handles, so a fallback never fails on a container mismatch.
pub fn full_item_content(v: &Value, item_id: &str) -> (String, String, bool) {
    let infos = match v.get("data").and_then(|d| d.get("item_infos")) {
        Some(i) => i,
        None => return (String::new(), String::new(), false),
    };
    let item = match infos {
        Value::Object(map) => map.get(item_id),
        Value::Array(list) => list.iter().find(|item| {
            item.get("item_id").and_then(Value::as_str) == Some(item_id)
                || item.get("itemId").and_then(Value::as_str) == Some(item_id)
                || item.get("id").and_then(Value::as_str) == Some(item_id)
        }),
        _ => None,
    };
    let item = match item {
        Some(i) => i,
        None => return (String::new(), String::new(), false),
    };
    let content = item
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .to_string();
    let title = item
        .get("title")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    let ok = !content.trim().is_empty();
    (content, title, ok)
}

async fn handle_batch(ctx: &Ctx, item_ids: &str) -> ApiResult<Value> {
    let up = Upstream::new(ctx.up.clone());
    let (raw, dev) = up
        .raw_with_device(&UpstreamRequestSpec {
            mode: UpstreamMode::DeviceSigned,
            raw_url: Some(build_content_url(item_ids, "batch")),
            headers: dragon_read_headers(),
            ..Default::default()
        })
        .await?;

    let mut root: Value = serde_json::from_slice(&raw)
        .map_err(|e| ApiError::Internal(format!("parse upstream json: {e}")))?;
    let data_map = match root.get("data").and_then(|d| d.as_object()) {
        Some(d) if !d.is_empty() => d.clone(),
        _ => return crate::endpoints::util::raw_json(&raw),
    };

    let mut out: Map<String, Value> = Map::new();
    let mut failed_ids: Vec<String> = Vec::new();
    for (id, item) in data_map {
        match item {
            Value::Object(mut m) => {
                let enc = m
                    .get("content")
                    .and_then(|c| c.as_str())
                    .unwrap_or("")
                    .to_string();
                if !enc.is_empty() {
                    match crate::crypto::decrypt_upstream(&enc, &dev.secret_key) {
                        Ok(plain) => {
                            m.insert(
                                "content".to_string(),
                                Value::from(String::from_utf8_lossy(&plain).into_owned()),
                            );
                        }
                        Err(_) => failed_ids.push(id.clone()),
                    }
                }
                out.insert(id, Value::Object(m));
            }
            other => {
                out.insert(id, other);
            }
        }
    }
    if let Some(root_obj) = root.as_object_mut() {
        root_obj.insert("data".to_string(), Value::Object(out));
        if !failed_ids.is_empty() {
            root_obj.insert(
                "decrypt_failed_ids".to_string(),
                Value::Array(failed_ids.into_iter().map(Value::String).collect()),
            );
        }
    }
    Ok(root)
}

fn handle<'a>(ctx: &'a Ctx, params: &'a Params) -> BoxFuture<'a, ApiResult<Value>> {
    Box::pin(async move {
        let item_ids = params.get_str("item_ids");
        if item_ids.is_empty() {
            return Err(ApiError::BadRequest(
                "missing item_ids parameter".to_string(),
            ));
        }
        let api_type = crate::endpoints::util::default_val(&params.get_str("api_type"), "full");

        // Dispatch by api_type first. A comma-separated list is only a batch
        // request when the caller did not explicitly ask for `novel` or `full`;
        // otherwise DH decryption is bypassed and the response shape changes.
        if api_type == "novel" {
            return fetch_novel_reader_content(ctx, &item_ids).await;
        }
        if api_type == "batch" {
            return handle_batch(ctx, &item_ids).await;
        }
        handle_single(ctx, &item_ids, &api_type, &params.get_str("book_id")).await
    })
}

pub fn register(s: &mut Server) {
    s.add_route("content", handle);
}
