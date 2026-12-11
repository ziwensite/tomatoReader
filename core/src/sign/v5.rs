// SPDX-License-Identifier: GPL-3.0-only
//
// Adapted from N3urda/hongguoTV commit
// 18c37c2afd0567520135abcae312352542f09083 (Signer.kt, AesV3.kt,
// V5Constants.kt) and from seanshigit/hongguoTV-livingroom's
// PlaybackV5Signer.kt. Protocol constants only; no captured credentials.

//! Pure-Rust playback V5 signer for the 7.4.7.32 red-fruit/fanqie player.
//!
//! The implementation deliberately keeps every arithmetic operation in
//! wrapping i32/i64 space to match the Kotlin/JVM reference. Nothing in this
//! module performs network I/O.

use std::sync::Arc;

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use md5::{Digest, Md5};
use once_cell::sync::Lazy;
use rand::RngCore;

use crate::sign::sm3::sm3_hash;

const MAGIC: [u8; 16] = [
    0x2d, 0x4b, 0x4f, 0xca, 0x49, 0x75, 0x0d, 0x43, 0x3f, 0xb5, 0xae, 0x2c, 0x22, 0x6d, 0xcc, 0x56,
];
const LICENSE: &str = "646637794";
const SIGN_KEY_HEX: &str = "b23c2a470a20d105dc3f8c4438f8272ed46d6c89ffdcdedd5108698d26e9489d";

const SBOX_HEX: &str = concat!(
    "53290fe9e51f316f90f74a7e034d367784ab49237cd0135cdc632c322fd3be0e2624a417ecd9151a7ff64f60730a87f9445ec6ada2f865d22b696c4188f24c0d",
    "f37b75510b939f6bc2fe6883e68bc8c722181ba0bdb08c9871b50c9a16b46eea8eed20ba4b8a14e0fcf1468dbbef05a93e5a9d7dcf06898635c1fd99f5de287a",
    "80c594daaab19b6279fbd75070cb52eb2555c456e39e7839853874e2f0013ac0b64742d8ca10e4b79c955de8b843ce4ed464a6a72ed508091c92e7b3eedd1e1d",
    "d12afac321618fa3d65f9167c982f43d66a53c6a1997585b346dbf9672ff37cdbc073b2dae11453304df00815476b2a13fccdb30b957a8acafe1274002485912",
    "38922563e36406d37a24100b7902a028044e218453c2a399199c9d13dc40c55ba67e502273850ebdc1a2e2188b8f2d9e3cb909b8c46a2a9f4a6dd93007eafa65",
    "b7b3a881aa908cc74f0ad76bbbb58617c37012ca05a469fd44e62eecf1e4272ce860c0ae5eadf99b20d8f0234174006f3f110d7657d01645d4eff8f71471cbfe",
    "1cb2f52648727bf3c9de55153e031b4d61757db63dbf7782eeafe9018a8891362fb14759ac32bab03b349aeb5a377c5156be4c8dfbe13a684bda39cf836697c8",
    "94545fe0f2491acea9fc6252f4ff1e0fe72bd2df6e67a7f635e5bcc6d1a5dd951d89960887a18eb40c785cdb1f80ed42299333ab98cdd67f316cd54346585dcc",
    "d759fb722789b08807cc0fda293f7e5e1819bb0353517020b31d3d00374952bea2c421e862040a9ec892a05b266b7a0d0cc316f483b81af39715657ffe32ad8d",
    "e0c13077646035236ee5363e5f900e9a7cf850a81cd9960b6df73317226f99eaa6fff15cec34acb98246639b918ab2851466a7cdfc4ad1b52c2ae95a58d3734e",
    "47ddd5b7560193f644ef9c408b7dee39b4d6aabf4de761e3252d4c7ba3843187745d55e6a5db05d42b45caed43c0c5d0b64bfa9d94a4a9d8f2f0e1a108dcfd28",
    "8fd2bc1fc7bd675412138169cb09249875ba3b68cfb11180afae104fc9789571c6dfce02413886796ae21e3c488cc21b9f423a066c2eabf98e2fdeeb5776e4f5",
    "d09a515ba58cbbab3e37b09fd4f6d9244df80512e84cd7956be301cf64f1429d58577cc241f3a2c655144f81aaf95a4e108da894b38970561ae9002619fbbac9",
    "1fa922ed202bfc62cb08e0de2a7f3631435f8b47c8a3c563b4db4071ce74c46da6fa696a9e282d1e825d663b93bfd56c48dce1884bb10fccea063929f746443f",
    "d830a4232e53da21a1f2d1bdfebc3a02c10a1b8ad31d04fd616590d272ac737e98eb33af60528716bee78ec0ee8699031177277d9cff32542c67caf5f4459168",
    "1335ae0e178f3409a7803db83892dde5b9b7f0c750e24aef077badd678a09b850b84ec1597e4963cb5e675df1c0d6fb618496ecd76c35c798325590c2fb27a5e",
);

const HASH_TABLE: [u32; 64] = [
    0xebb64faf, 0x07aadcc2, 0xcf3187bf, 0xe01138ff, 0x6d0bfcff, 0x5a30a3be, 0xb41ad638, 0x34180eb8,
    0xf233eb6f, 0xb1a584cc, 0xccc30dc7, 0x47d1db51, 0xd55653de, 0x70a84fa1, 0x57473c12, 0xf76f0288,
    0x2c077f0a, 0xda0dcad0, 0xfbb86f6c, 0xfdc4cf00, 0x688a020d, 0xe676c6a6, 0x8cd6338b, 0x1a3c8d0e,
    0xcce8b06b, 0x6ad0ed0b, 0xa0522717, 0xdc71ac83, 0x2285db71, 0xd5b4dda6, 0x736f8650, 0x6560306c,
    0x617ce2a6, 0xe423417e, 0x0a40e143, 0x544e4032, 0x88dffb2a, 0x716c1ae0, 0x4c467a88, 0x05b23bb3,
    0xe1d0b866, 0xbaa3dcb8, 0xae3374d3, 0xc3381a50, 0x1702f75b, 0xfe6da368, 0xf0b4cf48, 0x4e0ffbb8,
    0x72aad10d, 0x26c53a3d, 0xf2bce0f6, 0xb4557581, 0x4a257fdd, 0x8c3182a2, 0xab0b3b86, 0x3d5dfb14,
    0x4f103634, 0xd37b52d7, 0x444eff16, 0xeb0a33d1, 0x6ca86f6e, 0x0284ba7, 0x08387cfa, 0x5fb37586,
];

static SBOX: Lazy<Vec<u8>> = Lazy::new(|| hex::decode(SBOX_HEX).expect("V5 SBOX hex"));
static SIGN_KEY: Lazy<Vec<u8>> = Lazy::new(|| hex::decode(SIGN_KEY_HEX).expect("V5 sign key"));

/// Ordered playback request profile. `query()` preserves insertion order.
#[derive(Debug, Clone)]
pub struct V5Profile {
    pub aid: String,
    pub app_name: String,
    pub version_code: String,
    pub version_name: String,
    pub update_version_code: String,
    pub manifest_version_code: String,
    pub os: String,
    pub ssmix: String,
    pub channel: String,
    pub device_platform: String,
    pub device_type: String,
    pub device_brand: String,
    pub os_version: String,
    pub os_api: String,
    pub ac: String,
    pub language: String,
    pub host_abi: String,
    pub iid: String,
    pub cdid: String,
    pub device_id: String,
}

impl V5Profile {
    pub fn playback_7_4_7_32(iid: &str, cdid: &str, device_id: &str) -> Self {
        Self {
            aid: "8662".into(),
            app_name: "novelread".into(),
            version_code: "74732".into(),
            version_name: "7.4.7.32".into(),
            update_version_code: "74732".into(),
            manifest_version_code: "74732".into(),
            os: "android".into(),
            ssmix: "a".into(),
            channel: "update_64".into(),
            device_platform: "android".into(),
            device_type: "25053RT47C".into(),
            device_brand: "Redmi".into(),
            os_version: "16".into(),
            os_api: "36".into(),
            ac: "wifi".into(),
            language: "zh".into(),
            host_abi: "arm64-v8a".into(),
            iid: iid.into(),
            cdid: cdid.into(),
            device_id: device_id.into(),
        }
    }

    pub fn query(&self) -> Vec<(String, String)> {
        vec![
            ("aid", self.aid.as_str()),
            ("app_name", self.app_name.as_str()),
            ("version_code", self.version_code.as_str()),
            ("version_name", self.version_name.as_str()),
            ("update_version_code", self.update_version_code.as_str()),
            ("manifest_version_code", self.manifest_version_code.as_str()),
            ("os", self.os.as_str()),
            ("ssmix", self.ssmix.as_str()),
            ("channel", self.channel.as_str()),
            ("device_platform", self.device_platform.as_str()),
            ("device_type", self.device_type.as_str()),
            ("device_brand", self.device_brand.as_str()),
            ("os_version", self.os_version.as_str()),
            ("os_api", self.os_api.as_str()),
            ("ac", self.ac.as_str()),
            ("language", self.language.as_str()),
            ("host_abi", self.host_abi.as_str()),
            ("iid", self.iid.as_str()),
            ("cdid", self.cdid.as_str()),
            ("device_id", self.device_id.as_str()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }
}

/// Final signed URL plus the three (or four, for POST) signature headers.
#[derive(Debug, Clone)]
pub struct V5Signed {
    pub url: String,
    pub headers: Vec<(String, String)>,
}

/// Deterministic-seam playback V5 signer.
pub struct V5Signer {
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    random: Arc<dyn Fn() -> f64 + Send + Sync>,
    process_nonce: String,
    process_started_ms: i64,
}

impl Default for V5Signer {
    fn default() -> Self {
        Self::new()
    }
}

impl V5Signer {
    pub fn new() -> Self {
        let clock: Arc<dyn Fn() -> i64 + Send + Sync> = Arc::new(crate::timeutil::now_millis);
        let process_started_ms = clock();
        let mut entropy = [0u8; 18];
        rand::thread_rng().fill_bytes(&mut entropy);
        let process_nonce = URL_SAFE_NO_PAD.encode(entropy);
        Self {
            clock,
            random: Arc::new(|| rand::random::<f64>()),
            process_nonce,
            process_started_ms,
        }
    }

    pub fn with_fixed(
        clock_ms: impl Fn() -> i64 + Send + Sync + 'static,
        random: impl Fn() -> f64 + Send + Sync + 'static,
        process_nonce_b64url: &str,
        process_started_ms: i64,
    ) -> Self {
        Self {
            clock: Arc::new(clock_ms),
            random: Arc::new(random),
            process_nonce: process_nonce_b64url.to_string(),
            process_started_ms,
        }
    }

    pub fn sign_get(
        &self,
        base: &str,
        values: &[(String, String)],
        now_ms: i64,
    ) -> Result<V5Signed, String> {
        self.sign(base, values, None, now_ms)
    }

    pub fn sign_post(
        &self,
        base: &str,
        values: &[(String, String)],
        body: &[u8],
        now_ms: i64,
    ) -> Result<V5Signed, String> {
        self.sign(base, values, Some(body), now_ms)
    }

    fn rand(&self) -> i32 {
        let scaled = (self.random)() * 4_294_967_296.0;
        (scaled as i64) as i32
    }

    fn sign(
        &self,
        base: &str,
        values: &[(String, String)],
        body: Option<&[u8]>,
        now_ms: i64,
    ) -> Result<V5Signed, String> {
        validate_base(base)?;
        if now_ms < 0 || now_ms / 1000 > i32::MAX as i64 {
            return Err("Invalid playback timestamp".into());
        }
        if values.len() > 128 {
            return Err("Invalid playback parameters".into());
        }
        for (key, value) in values {
            if key.is_empty()
                || key.len() > 128
                || value.len() > 8192
                || key
                    .chars()
                    .chain(value.chars())
                    .any(|c| (c as u32) < 32 || ((c as u32) >= 127 && (c as u32) <= 159))
            {
                return Err("Invalid playback parameters".into());
            }
        }

        let ts = (now_ms / 1000) as i32;
        let body_hash = md5_bytes(body.unwrap_or(&[]));
        let mut who = values.to_vec();
        if let Some((_, value)) = who.iter_mut().find(|(key, _)| key == "ts") {
            *value = ts.to_string();
        }

        for offset in 0..1024i64 {
            let mut query_values = who.clone();
            query_values.push(("_rticket".to_string(), (now_ms + offset).to_string()));
            let query = encode_values(&query_values);
            let query_sm3 = sm3_hash(query.as_bytes());
            if (iv(&query_sm3, &body_hash, ts) & 15) != 12 {
                continue;
            }

            let url = format!("{base}?{query}");
            let mut headers = vec![
                ("x-khronos".to_string(), ts.to_string()),
                ("x-helios".to_string(), self.helios(ts)),
                (
                    "x-medusa".to_string(),
                    self.medusa(query.as_bytes(), &body_hash, ts, &who)?,
                ),
            ];
            if body.is_some() {
                headers.push((
                    "x-ss-stub".to_string(),
                    hex::encode(body_hash).to_uppercase(),
                ));
            }
            return Ok(V5Signed { url, headers });
        }
        Err("无法生成播放签名".into())
    }

    fn medusa(
        &self,
        query: &[u8],
        body_hash: &[u8; 16],
        ts: i32,
        who: &[(String, String)],
    ) -> Result<String, String> {
        let query_sm3 = sm3_hash(query);
        let f13 = hash_f13(&query_sm3, body_hash, ts)?;

        let version = who_get(who, "version_name").ok_or("Missing version_name")?;
        let current_envelope = version == "7.4.7.32";
        let flags: [u8; 8] = if current_envelope {
            [0u8; 8]
        } else {
            [0x44, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]
        };
        let envelope_marker = if current_envelope { 369i64 } else { 312i64 };
        let device_type = who_get(who, "device_type").ok_or("Missing device_type")?;
        let device_id = who_get(who, "device_id").ok_or("Missing device_id")?;
        let channel = who_get(who, "channel").ok_or("Missing channel")?;
        let os_version = who_get(who, "os_version").ok_or("Missing os_version")?;

        // The full device envelope is required by the model endpoint for both
        // the current and legacy versions (N3urda/hongguoTV PR 122). Only the
        // carrier flags and the envelope marker differ between versions.
        let device_token = format!("A{}", self.process_nonce);
        let brand = match who_get(who, "device_brand") {
            Some(b) if !b.is_empty() => b.to_string(),
            _ => "HONOR".to_string(),
        };
        let launch = ((self.random)() * 21.0) as i32 + 100;
        let pid = ((self.random)() * 2000.0) as i32 + 10001;

        let device_info = proto(vec![
            field_sint(1, 1),
            field_sint(2, 2),
            field_str(3, "8662"),
            field_str(4, device_id),
            field_str(5, &device_token),
            field_str(6, "!noperm!"),
            field_sint(7, -888888),
            field_sint(8, -888888),
            field_sint(9, 3),
            field_sint(10, -888888),
            field_str(11, "!notset!"),
            field_str(12, "Asia/Shanghai,8"),
            field_str(13, "zh_CN"),
            field_sint(14, 4),
            field_float(16, 0.0),
            field_float(17, 0.0),
            field_float(18, 0.0),
            field_float(19, 0.0),
            field_float(20, 0.0),
            field_float(21, 0.0),
            field_str(22, os_version),
            field_sint(23, 41),
            field_sint(24, 36),
            field_sint(25, self.process_started_ms),
            field_sint(26, self.process_started_ms),
            field_sint(27, self.process_started_ms),
            field_sint(28, (self.clock)()),
            field_sint(29, -1),
            field_str(30, device_type),
            field_str(31, &brand),
            field_str(32, device_type),
            field_str(33, device_type),
            field_str(34, &brand),
            field_str(35, &brand),
            field_str(36, &brand),
            field_sint(38, 31),
        ]);
        let inner_env = proto(vec![
            field_sint(1, ts as i64),
            field_sint(2, -2),
            field_sint(4, 200),
        ]);
        let env = proto(vec![
            field_sint(1, launch as i64),
            field_sint(2, 247235599),
            field_sint(3, 247235596),
            field_sint(5, 7),
            field_str(6, "v04.10.03.04-bugfix"),
            field_sint(7, pid as i64),
            field_str(8, channel),
            field_bytes(12, &device_info),
            field_bytes(13, &inner_env),
            field_str(14, version),
        ]);
        let message = proto(vec![
            field_bytes(1, &MAGIC),
            field_sint(2, 5),
            field_sint(3, unsigned(self.rand())),
            field_str(4, "8662"),
            field_str(5, device_id),
            field_str(6, LICENSE),
            field_str(7, version),
            field_str(8, "v04.10.03-ml-android"),
            field_sint(9, 0x040a0300),
            field_bytes(10, &flags),
            field_sint(12, ts as i64),
            field_bytes(13, &f13),
            field_bytes(14, &query_sm3[..6]),
            field_bytes(
                15,
                &proto(vec![
                    field_sint(1, 305),
                    field_sint(2, 4),
                    field_sint(3, 694367),
                    field_sint(5, 1621072674),
                ]),
            ),
            field_str(16, &device_token),
            field_sint(17, ts as i64),
            field_str(20, "none"),
            field_sint(21, envelope_marker),
            field_bytes(23, &env),
            field_str(
                24,
                r#"{"cmr":16777216,"cmr2":16777216,"un_h":11,"vpn":0,"kd":0,"dyn":"","do":1,"tk":true}"#,
            ),
        ]);

        let nonce = self.rand();
        let key = &SIGN_KEY;
        let mut hash_input = Vec::with_capacity(68);
        hash_input.extend_from_slice(key);
        hash_input.extend_from_slice(&le32(nonce));
        hash_input.extend_from_slice(key);
        let hash = sm3_hash(&hash_input);

        let high = (ushr32(nonce, 16) & 0xff) as i32;
        let seed_value = !(((high << 11) | ushr32(nonce, 24)) ^ ushr32(high, 5) ^ high);
        let seed = le32(seed_value);

        let xored = xmxor(&message, &hash);
        let mut transformed = Vec::with_capacity(flags.len() + message.len());
        transformed.extend_from_slice(&flags);
        transformed.extend_from_slice(&xored);
        transformed.reverse();
        for i in 0..transformed.len() {
            transformed[i] ^= seed[(!i) & 3];
        }

        let check =
            0x18000001i32 | (((query_sm3[0] & 63) as i32) << 14) | (((f13[0] & 63) as i32) << 8);
        let mut packed = Vec::with_capacity(transformed.len() + 18);
        packed.push(0xca);
        packed.extend_from_slice(&le32(self.rand()));
        packed.extend_from_slice(&le32(check));
        packed.extend_from_slice(&transformed);
        packed.push(ushr32(nonce, 16) as u8);
        packed.push(ushr32(nonce, 24) as u8);

        let carrier_key = md5_bytes(&key[..16]);
        let carrier_iv = md5_bytes(&key[16..32]);
        let encrypted = Carrier::new(carrier_key, ts).encrypt(&packed, &carrier_iv)?;

        let mut prefix = Vec::with_capacity(20);
        prefix.extend_from_slice(&le32(5));
        prefix.extend_from_slice(&MAGIC);
        let ts_bytes = le32(ts);
        for i in 0..prefix.len() {
            prefix[i] ^= ts_bytes[i & 3];
        }

        let mut out = Vec::with_capacity(prefix.len() + 4 + encrypted.len());
        out.extend_from_slice(&prefix);
        out.push(nonce as u8);
        out.push(ushr32(nonce, 8) as u8);
        out.push(0);
        out.push(1);
        out.extend_from_slice(&encrypted);
        Ok(STANDARD.encode(out))
    }

    fn helios(&self, ts: i32) -> String {
        let random = self.rand();
        let mut seed = Vec::with_capacity(8);
        seed.extend_from_slice(&le32(random));
        seed.extend_from_slice(b"8662");
        let ascii = hex::encode(md5_bytes(&seed)).into_bytes();

        let mut words = Vec::with_capacity(4);
        for i in 0..4 {
            words.push(i64::from_le_bytes(
                ascii[i * 8..i * 8 + 8].try_into().unwrap(),
            ));
        }
        let mut table: Vec<i64> = Vec::with_capacity(35);
        table.push(words[0]);
        let mut b0 = words.remove(0);
        let mut b8 = words.remove(0);
        for i in 0..34i64 {
            let mut x8 = (b8.rotate_right(8)).wrapping_add(b0) ^ i;
            words.push(x8);
            x8 ^= b0.rotate_right(61);
            table.push(x8);
            b0 = x8;
            b8 = words.remove(0);
        }

        let text = format!("{ts}-{LICENSE}-8662");
        let mut data = text.into_bytes();
        let padding = 16 - data.len() % 16;
        data.extend(std::iter::repeat(padding as u8).take(padding));

        let mut output = le32(random).to_vec();
        for at in (0..data.len()).step_by(16) {
            let mut a = i64::from_le_bytes(data[at..at + 8].try_into().unwrap());
            let mut b = i64::from_le_bytes(data[at + 8..at + 16].try_into().unwrap());
            for item in table.iter().take(34) {
                b = *item ^ a.wrapping_add(b.rotate_right(8));
                a = b ^ a.rotate_right(61);
            }
            output.extend_from_slice(&a.to_le_bytes());
            output.extend_from_slice(&b.to_le_bytes());
        }
        STANDARD.encode(output)
    }
}

impl std::fmt::Debug for V5Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("V5Signer")
            .field("process_nonce", &self.process_nonce)
            .field("process_started_ms", &self.process_started_ms)
            .finish_non_exhaustive()
    }
}

// ---------------------------------------------------------------------------
// Primitives
// ---------------------------------------------------------------------------

fn validate_base(base: &str) -> Result<(), String> {
    let parsed = url::Url::parse(base).map_err(|e| format!("Invalid playback endpoint: {e}"))?;
    if parsed.scheme() != "https"
        || parsed.host_str().unwrap_or_default().is_empty()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !matches!(parsed.port(), None | Some(443))
    {
        return Err("Invalid playback endpoint".into());
    }
    Ok(())
}

fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b'*' | b'_' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn encode_values(values: &[(String, String)]) -> String {
    values
        .iter()
        .map(|(k, v)| format!("{}={}", encode_component(k), encode_component(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn who_get<'a>(who: &'a [(String, String)], key: &str) -> Option<&'a str> {
    who.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn md5_bytes(data: &[u8]) -> [u8; 16] {
    let mut hasher = Md5::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest);
    out
}

fn ushr32(value: i32, bits: u32) -> i32 {
    ((value as u32) >> bits) as i32
}

fn rol(value: i32, bits: u32) -> i32 {
    value.rotate_left(bits & 31)
}

fn ror(value: i32, bits: u32) -> i32 {
    value.rotate_right(bits & 31)
}

fn unsigned(value: i32) -> i64 {
    value as u32 as i64
}

fn le32(value: i32) -> [u8; 4] {
    value.to_le_bytes()
}

fn be32(value: i32) -> [u8; 4] {
    value.to_be_bytes()
}

/// The reference `ByteArray.i32(at)` helper defaults to big endian; hashF13
/// relies on that default rather than on the little-endian helpers.
fn i32_at(data: &[u8], at: usize) -> i32 {
    i32::from_be_bytes(data[at..at + 4].try_into().unwrap())
}

fn xor_bytes(a: &[u8], b: &[u8]) -> Vec<u8> {
    a.iter().zip(b).map(|(x, y)| x ^ y).collect()
}

fn get_iv(initial: i32, data: &[u8]) -> i32 {
    let mut value = initial;
    for (i, &byte) in data.iter().enumerate() {
        let b = byte as i32;
        value = if i & 1 == 0 {
            ushr32(value, 4) ^ value ^ value.wrapping_shl(6) ^ b
        } else {
            !(ushr32(value, 7) ^ value ^ (b | value.wrapping_shl(12)))
        };
    }
    value
}

fn iv(query: &[u8], body: &[u8], ts: i32) -> i32 {
    get_iv(get_iv(get_iv(0x20230928, query), body), &le32(ts))
}

fn sum_md5(data: &[u8]) -> i32 {
    let mut check = 0x20220420i32;
    for i in 0..12 {
        let shift = if i & 1 == 0 { 3 } else { 5 };
        let temp = ushr32(check, shift) ^ check;
        let b = data[i] as i32;
        check = if i & 1 == 0 {
            b ^ check.wrapping_shl(7)
        } else {
            !(b | check.wrapping_shl(11))
        };
        check ^= temp;
    }
    (check | 4) ^ 0x01000000
}

fn hash_f13(query: &[u8], body: &[u8], ts: i32) -> Result<[u8; 20], String> {
    if query.len() != 32 || body.len() != 16 || (iv(query, body, ts) & 15) != 12 {
        return Err("Unsupported V5 hash input".into());
    }
    let iv_v1 = 0x9d4a97c2u32 as i32;
    let count = iv_v1.wrapping_add(ts);
    let tt: Vec<i32> = HASH_TABLE
        .iter()
        .map(|it| ror(*it as i32, (count.wrapping_add(1) & 255) as u32))
        .collect();
    let shift = (count.wrapping_add(2) & 7) as u32;
    let pad = [0xfai32, 0x45, 0x61, 0xd7].map(|it| ((it | it.wrapping_shl(8)) >> shift) as u8);

    let mut data = Vec::with_capacity(64);
    data.extend_from_slice(query);
    data.extend_from_slice(body);
    data.extend_from_slice(&le32(ts));
    data.extend_from_slice(&pad);
    data.extend_from_slice(&hex::decode("00000000000001a0").unwrap());

    let mut di: Vec<i32> = (0..data.len())
        .step_by(4)
        .map(|at| i32_at(&data, at))
        .collect();
    for i in 0..112 {
        let x = di[i + 1];
        let y = di[i + 14];
        let next = di[i]
            .wrapping_add(di[i + 9])
            .wrapping_add(rol(x, 14) ^ rol(x, 25) ^ ushr32(x, 3))
            .wrapping_add(rol(y, 13) ^ rol(y, 15) ^ ushr32(y, 10));
        di.push(next);
    }

    let initial_u32 = [
        0x7aba4fc8u32,
        0x67166507,
        0x6403fa00,
        0x340f512f,
        984_304_912,
        3_005_047_866,
        2_874_125_293,
        2_152_413_264,
    ];
    let initial: Vec<i32> = initial_u32
        .iter()
        .map(|it| ror(*it as i32, count as u32))
        .collect();
    let chosen = [96usize, 1, 3, 4, 0, 6, 5, 2, 0, 7, 7];
    let mut d = initial.clone();
    for i in 0..chosen[0] {
        let base = iv_v1.wrapping_add(i as i32);
        let n1 = ((d[chosen[3]] ^ d[chosen[4]]) & d[chosen[1]]) ^ d[chosen[3]];
        let n2 = rol(d[chosen[1]], 26) ^ rol(d[chosen[1]], 21) ^ rol(d[chosen[1]], 7);
        let n4 = di[(base & 127) as usize]
            .wrapping_add(n1)
            .wrapping_add(n2)
            .wrapping_add(tt[(base & 63) as usize])
            .wrapping_add(d[chosen[5]]);
        let n5 = rol(d[chosen[2]], 30) ^ rol(d[chosen[2]], 19) ^ rol(d[chosen[2]], 10);
        let n6 = (d[chosen[2]] & d[chosen[6]]) | ((d[chosen[2]] | d[chosen[6]]) & d[chosen[7]]);
        let old = d[chosen[9]];
        let last = d.pop().unwrap();
        d.insert(0, last);
        d[chosen[10]] = n5.wrapping_add(n6).wrapping_add(n4);
        d[chosen[8]] = old.wrapping_add(n4);
    }

    let mut ret = Vec::with_capacity(32);
    for i in 0..8 {
        ret.extend_from_slice(&be32(d[i].wrapping_add(initial[i])));
    }
    let mut folded = [0u8; 20];
    for i in 0..16 {
        folded[i] = ret[i] ^ ret[i + 16];
    }
    let tail = le32(sum_md5(&folded[..16]) | 0x20);
    folded[16..].copy_from_slice(&tail);
    Ok(folded)
}

fn xmxor(data: &[u8], key: &[u8]) -> Vec<u8> {
    let len = data.len();
    let mut encoded = vec![0i32; len];
    for i in 0..len {
        let at = (i * 4) & 28;
        let d0 = key[at] as i32;
        let d1 = key[at + 1] as i32;
        let v = data[i] as i32;
        let mut d2 = (((v << 4) | (v >> 4)) & 255).wrapping_add(d0);
        d2 = !d2 ^ d1;
        d2 = (((d2 & 255) << 3) | ((d2 & 255) >> 5)) & 255;
        d2 = (d2.wrapping_add(d1)) & 255;
        d2 = (d2 ^ d0) & 255;
        encoded[len - i - 1] = !d2 & 255;
    }

    let last = encoded[len - 1] ^ encoded[len - 2];
    let first = encoded[0];
    encoded[0] = ((!last).wrapping_add(first)) & 255;
    encoded[1] = ((encoded[0] ^ encoded[len - 1] ^ 254).wrapping_add(encoded[1])) & 255;
    let rotated = ((encoded[1] << 3) | (encoded[1] >> 5)) & 255;
    encoded[2] = (encoded[2].wrapping_add(last.wrapping_sub(first) ^ rotated ^ 2)) & 255;
    for i in 0..len - 4 {
        let temp = (((encoded[i + 2] << 3) | (encoded[i + 2] >> 5)) & 255)
            ^ encoded[i + 1]
            ^ (i as i32 + 3);
        encoded[i + 3] = ((!temp).wrapping_add(encoded[i + 3])) & 255;
    }
    encoded[len - 1] ^= encoded[len - 2];
    let tail_sum = encoded[1..]
        .iter()
        .copied()
        .fold(0i32, |acc, v| acc.wrapping_add(v));
    encoded[0] = ((encoded[0] ^ encoded[1]).wrapping_add(tail_sum)) & 255;
    encoded.into_iter().map(|v| v as u8).collect()
}

// ---------------------------------------------------------------------------
// Minimal proto writer: varint / sint / float / length-delimited
// ---------------------------------------------------------------------------

enum FieldValue {
    Sint(i64),
    Float(f32),
    Bytes(Vec<u8>),
}

struct Field {
    tag: u32,
    value: FieldValue,
}

fn field_sint(tag: u32, value: i64) -> Field {
    Field {
        tag,
        value: FieldValue::Sint(value),
    }
}

fn field_float(tag: u32, value: f32) -> Field {
    Field {
        tag,
        value: FieldValue::Float(value),
    }
}

fn field_str(tag: u32, value: &str) -> Field {
    Field {
        tag,
        value: FieldValue::Bytes(value.as_bytes().to_vec()),
    }
}

fn field_bytes(tag: u32, value: &[u8]) -> Field {
    Field {
        tag,
        value: FieldValue::Bytes(value.to_vec()),
    }
}

fn varint(mut value: u64, out: &mut Vec<u8>) {
    while value > 127 {
        out.push(((value & 127) | 128) as u8);
        value >>= 7;
    }
    out.push(value as u8);
}

fn proto(fields: Vec<Field>) -> Vec<u8> {
    let mut out = Vec::new();
    for field in fields {
        match field.value {
            FieldValue::Sint(value) => {
                varint((field.tag as u64) << 3, &mut out);
                let zigzag = ((value << 1) ^ (value >> 63)) as u64;
                varint(zigzag, &mut out);
            }
            FieldValue::Float(value) => {
                varint(((field.tag as u64) << 3) | 5, &mut out);
                out.extend_from_slice(&value.to_le_bytes());
            }
            FieldValue::Bytes(bytes) => {
                if !bytes.is_empty() {
                    varint(((field.tag as u64) << 3) | 2, &mut out);
                    varint(bytes.len() as u64, &mut out);
                    out.extend_from_slice(&bytes);
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// V5 carrier (protocol-specific transformation, not standard AES)
// ---------------------------------------------------------------------------

/// V5 payload carrier. Its block function is intentionally not standard AES.
pub struct Carrier {
    keys: Vec<[i32; 4]>,
    boxed: Vec<i32>,
    con: [usize; 4],
    order: [usize; 16],
}

impl Carrier {
    pub fn new(key: [u8; 16], timestamp: i32) -> Self {
        let word = (timestamp & 3) as usize;
        let boxed: Vec<i32> = SBOX[word * 256..(word + 1) * 256]
            .iter()
            .map(|&b| b as i32)
            .collect();
        let con = [[2usize, 0, 3, 1], [1, 3, 2, 0], [3, 2, 1, 0], [2, 3, 1, 0]][word];
        let order = [
            [0usize, 9, 14, 15, 4, 13, 2, 7, 8, 1, 6, 3, 12, 5, 10, 11],
            [0, 9, 14, 11, 4, 13, 2, 3, 8, 1, 6, 15, 12, 5, 10, 7],
            [0, 9, 14, 3, 4, 13, 2, 15, 8, 1, 6, 11, 12, 5, 10, 7],
            [0, 9, 14, 15, 4, 13, 2, 3, 8, 1, 6, 11, 12, 5, 10, 7],
        ][word];
        let initial_u32 = [0xbbb5de72u32, 0xd4638d5b, 0x92a5f73b, 0x89f8a1c9][word];
        let initial = initial_u32 as i32;

        let mut seed = Vec::with_capacity(48);
        let repeated = le32(initial);
        for _ in 0..4 {
            seed.extend_from_slice(&repeated);
        }
        for i in 0..16 {
            seed[i] ^= key[i];
        }
        seed.extend_from_slice(&[0u8; 32]);
        let mut expanded: Vec<i32> = seed.iter().map(|&b| b as i32).collect();

        let mut rounds = 8i32;
        for i in 4..12 {
            let at = 4 * (i - 1) as usize;
            let mut a = expanded[at];
            let mut b = expanded[at + 1];
            let mut c = expanded[at + 2];
            let mut d = expanded[at + 3];
            if i & 3 == 0 {
                let t = ((initial >> (rounds & 24)) ^ boxed[b as usize]) & 255;
                b = boxed[c as usize];
                c = boxed[d as usize];
                d = boxed[a as usize];
                a = t;
            }
            rounds += 2;
            expanded[at + 4] = a ^ expanded[at - 12];
            expanded[at + 5] = b ^ expanded[at - 11];
            expanded[at + 6] = c ^ expanded[at - 10];
            expanded[at + 7] = d ^ expanded[at - 9];
        }

        let keys = (0..12)
            .map(|i| {
                let mut item = [0i32; 4];
                item.copy_from_slice(&expanded[i * 4..i * 4 + 4]);
                item
            })
            .collect();

        Self {
            keys,
            boxed,
            con,
            order,
        }
    }

    fn add_con(&self, rows: &mut [[i32; 4]; 4], offset: usize) {
        for i in 0..4 {
            for j in 0..4 {
                rows[i][j] ^= self.keys[offset + i][self.con[j]];
            }
        }
    }

    fn block(&self, value: &[u8]) -> Vec<u8> {
        let mut rows = [[0i32; 4]; 4];
        for i in 0..4 {
            for j in 0..4 {
                rows[i][j] = value[i * 4 + j] as i32;
            }
        }
        self.add_con(&mut rows, 0);
        for round in 1..=2 {
            for i in 0..4 {
                for j in 0..4 {
                    rows[i][j] = self.boxed[rows[i][j] as usize];
                }
            }
            let before = rows;
            for i in 0..4 {
                rows[i] = before[self.con[i]];
            }
            let flat: Vec<i32> = rows.iter().flatten().copied().collect();
            let mut next = [[0i32; 4]; 4];
            for i in 0..16 {
                next[i / 4][i % 4] = flat[self.order[i]];
            }
            rows = next;
            if round == 1 {
                for i in 0..4 {
                    let old = rows[i];
                    for j in 0..4 {
                        rows[i][j] = old[self.con[j]];
                    }
                }
                for i in 0..4 {
                    let t = rows[0][i] ^ rows[1][i] ^ rows[2][i] ^ rows[3][i];
                    let u = rows[0][i];
                    let xt = |x: i32| ((x << 1) ^ if x & 128 != 0 { 0x1b } else { 0 }) & 255;
                    rows[0][i] ^= t ^ xt(rows[0][i] ^ rows[1][i]);
                    rows[1][i] ^= t ^ xt(rows[1][i] ^ rows[2][i]);
                    rows[2][i] ^= t ^ xt(rows[2][i] ^ rows[3][i]);
                    rows[3][i] ^= t ^ xt(rows[3][i] ^ u);
                }
            }
            self.add_con(&mut rows, (round * 4) as usize);
        }
        for i in 0..4 {
            for j in 0..4 {
                rows[i][j] ^= self.keys[4 + i][j];
            }
        }
        rows.iter().flatten().map(|&v| v as u8).collect()
    }

    pub fn encrypt(&self, source: &[u8], iv: &[u8; 16]) -> Result<Vec<u8>, String> {
        if source.len() < 248 {
            return Err(format!("V5 carrier source too short: {}", source.len()));
        }
        let wire = [6usize, 5, 3, 4, 2, 7, 1, 0];
        let compact = [1usize, 7, 3, 6, 2, 0, 4, 5];
        let mut plaintext = [0u8; 32];
        for i in 0..31 {
            for j in 0..8 {
                plaintext[i] |= ((source[i * 8 + j] >> wire[j]) & 1) << compact[j];
            }
        }
        plaintext[31] = 1;

        let first = self.block(&xor_bytes(&plaintext[..16], iv));
        let second = self.block(&xor_bytes(&plaintext[16..], &first));
        let mut key = Vec::with_capacity(32);
        key.extend_from_slice(&first);
        key.extend_from_slice(&second);

        let mut out = source.to_vec();
        for i in 0..31 {
            for j in 0..8 {
                let at = i * 8 + j;
                out[at] = (out[at] & !(1u8 << wire[j])) | (((key[i] >> compact[j]) & 1) << wire[j]);
            }
        }
        let mut result = Vec::with_capacity(out.len() + 1);
        result.push(*key.last().unwrap());
        result.extend_from_slice(&out);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_f13_matches_reference_vector() {
        let query = hex::decode("97f67a81cea547c71c76702cc529330762c14971d85f3c335467579d1e9c15e3")
            .unwrap();
        let body = hex::decode("0ff85a33ee8c8aa4f59a843d5199909f").unwrap();
        let ts = 1_800_000_000i32;
        assert_eq!(iv(&query, &body, ts) & 15, 12);
        let digest = hash_f13(&query, &body, ts).unwrap();
        assert_eq!(
            hex::encode(&digest[..16]),
            "ca03ec7a0c2444b3dcccf33453d02579"
        );
    }

    #[test]
    fn carrier_matches_reference_vector() {
        let source = hex::decode(
            "13385d82a7ccf1163b6085aacff4193e6388add2f71c41668bb0d5fa1f44698eb3d8fd22476c91b6db00254a6f94b9de03284d7297bce1062b50759abfe4092e53789dc2e70c31567ba0c5ea0f34597ea3c8ed12375c81a6cbf0153a5f84a9cef3183d6287acd1f61b40658aafd4f91e43688db2d7fc21466b90b5daff24496e93b8dd02274c7196bbe0052a4f7499bee3082d52779cc1e60b30557a9fc4e90e33587da2c7ec11365b80a5caef14395e83a8cdf2173c6186abd0f51a3f6489aed3f81d42678cb1d6fb20456a8fb4d9fe23486d92b7dc01264b7095badf04294e7398bde2072c51769bc0e50a2f54799ec3e80d32577ca1c6eb10355a7fa4c9ee13385d82a7ccf1163b6085aacff4193e6388add2f71c41668bb0d5fa1f44698eb3d8fd22476c91b6db00254a",
        )
        .unwrap();
        let key: [u8; 16] = hex::decode("000102030405060708090a0b0c0d0e0f")
            .unwrap()
            .try_into()
            .unwrap();
        let iv: [u8; 16] = hex::decode("101112131415161718191a1b1c1d1e1f")
            .unwrap()
            .try_into()
            .unwrap();
        let expected = hex::decode(
            "0653385d92a3ccf3177b608dbacbf41b3f23a8a5c2f79c4367cb90ddea1b44698fb3f8fd3243ec91b79b002d4a6b14bbdf03084d7293bce1066b70759abb640b2f53589dd2e78c33567ba0c5ea0bb45b7fa3e8e51233dc81a78bf01d2a5f04abceb3383572872cd3f65b406d9aab54f91e436885a2d37c21462b90bddaffa4496ed398dd12234c7196bbe00d3a4bf499bfa3282542779cc1e74b105d7a9bc4eb0e337875b2c36c11365ba0adcaef94395fc3a8cde217bc6387abf0fd1a3b648baf93d81552670cb1d6fb004d6a8fb4dbfe63486d92b7dc03264b5095badf84294e33b8bdf203ac51769bc0ed1a2fd4799fc3c80d2253fca3c6eb10355a7fa4c9ee13385d82a7ccf1163b6085aacff4193e6388add2f71c41668bb0d5fa1f44698eb3d8fd22476c91b6db00254a",
        )
        .unwrap();
        assert_eq!(
            Carrier::new(key, 1_800_000_000)
                .encrypt(&source, &iv)
                .unwrap(),
            expected
        );
    }

    #[test]
    fn playback_post_matches_reference_vector() {
        const BASE: &str = "https://example.test/novel/player/multi_video_model/player/v1";
        const BODY_B64: &str = "H4sIAAAAAAAAA1WPwU7EMAxE/8XnHtqlp/wKQpa7nlYWbhIl2QpY9d8Ru6WI68yzn+ZOk31xliIrhTspmphzlgW8oVRLkULfkWKzK9ixwSkMHalVmRystixcmzQKs3jFX7OZInGBSwNPKb2fRASUxf1AFLNFaw9VK7dfYM0ji9sSz7tbBafK2eUT5V9aUTYU1ljP+Pk7u7Q5lZXC0F/GvaPVPqCH2JRXyT+zh74fKbzScHmht70jLVyviKBAh23/BqX1YH0pAQAA";
        const ORDER: [(&str, &str); 12] = [
            ("aid", "8662"),
            ("app_name", "novelread"),
            ("version_code", "74332"),
            ("version_name", "7.4.3.32"),
            ("channel", "vivo_8662_64"),
            ("device_platform", "android"),
            ("device_type", "PGT-AN10"),
            ("os_version", "12"),
            ("update_version_code", "74332"),
            ("iid", "9007199254741993"),
            ("cdid", "00000000-0000-4000-8000-000000000001"),
            ("device_id", "9007199254740993"),
        ];
        const EXPECTED_URL: &str = "https://example.test/novel/player/multi_video_model/player/v1?aid=8662&app_name=novelread&version_code=74332&version_name=7.4.3.32&channel=vivo_8662_64&device_platform=android&device_type=PGT-AN10&os_version=12&update_version_code=74332&iid=9007199254741993&cdid=00000000-0000-4000-8000-000000000001&device_id=9007199254740993&_rticket=1800000000050";
        const EXPECTED_HELIOS: &str = "AAAAgOldh6XkgPCcSOD+1hk6geYVwA9oX+NbtYeS3DNddvJe";
        const EXPECTED_STUB: &str = "A0BF34CDF5D97ECE875BC46C2CC4EB2C";
        const EXPECTED_MEDUSA: &str = "BdJJay2ZBqFJp0QoP2fnRyK/hT0AAAABFMoAABCAgZwJWD/SO+I3nqIKAelwT+KSBizQ8PACgBcI24b5/N3b9WTXtpE0O8iHZs/P42hNcWqrD4R5OfmXMyOaleQhkBvuy9dNrEZg1qWbLMWHmngB2COfyzVP7ouohPJi77afolA9U//NFBXlfjG73uO0sRGNDE0oKZqPq+SM1vUBY77UZcUfReQ0FHPsV38u1rrVKv0iALyKvq63jBCRk6PIVVjvloU6N+RtbpaIRjO9wrfmkpmCzsfCVdkJStPp/b54XGjVaozRNx9Y+T3+REIvmvyR6m40Z412v5uII8mBlOvNEwV9XkvrkNX/UbgouwaAw2zhlVlK8r+0IaX1hCKgAwIssbjdoZxKvjBxOM6jnoCMyZy9HoKPJbNm2KvpPyg1PCgvWgI4/SSfDsLiitxaRbUoPJkzSc0zXUMEJwZun4I60eeubbb4+TZOZ+gzQ8detKnaOcz5Qt9GIU67spxewlBsd2ovNWgtaomCT7+JVuev0pVRk+PILvXBWycDjd9BlTWhNxLZPSpt5e/PXlDmOk8cNg8p4B+NBT9MJP5pYMj3e/WtUxLnZKI9QtDzWkU70UlQW7GcGNCHOCW79L5gLbg8enVfsYtJyMuNPRgraKjc8qClxzVPk2IDAMZtdwXpA5wTBPPpvnzd8V/kNBAJXJ2uAjIL5FFR0rf93ZbpcyHDGwAH1VuuVaR3+GQ+QwH4ZC7ulYe3Z7eMIHdTi1hmoloYq88MEafY6JpfW2e9iSIsrEpPvrxQGSG3dotEtmNw+shJa9EURv2/cgcXY0OdeJDj9gNRyFDxNNUv0KUcNYnB2E7CcJyKfDNIzpQUXR8zD+nYcjEiAIkyf+3ZD1LxQ0rL8/ssbpVr////f///fzsAgA==";

        let values: Vec<(String, String)> = ORDER
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        let body = STANDARD.decode(BODY_B64).unwrap();
        let signer = V5Signer::with_fixed(
            || 1_800_000_000_000i64,
            || 0.5f64,
            "AQEBAQEBAQEBAQEBAQEBAQEB",
            1_800_000_000_000i64,
        );
        let signed = signer
            .sign_post(BASE, &values, &body, 1_800_000_000_000i64)
            .unwrap();

        assert_eq!(signed.url, EXPECTED_URL);
        let headers: Vec<(String, String)> =
            signed.headers.into_iter().map(|(k, v)| (k, v)).collect();
        assert_eq!(
            headers[0],
            ("x-khronos".to_string(), "1800000000".to_string())
        );
        assert_eq!(
            headers[1],
            ("x-helios".to_string(), EXPECTED_HELIOS.to_string())
        );
        assert_eq!(
            headers[2],
            ("x-medusa".to_string(), EXPECTED_MEDUSA.to_string())
        );
        assert_eq!(
            headers[3],
            ("x-ss-stub".to_string(), EXPECTED_STUB.to_string())
        );
    }
}
