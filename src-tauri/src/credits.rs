use crate::ud::CREATE_NO_WINDOW;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Duration as ChronoDuration, Local, TimeZone};
use ed25519_compact::{PublicKey, Signature};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};

pub const NO_CREDITS: &str = "NO_CREDITS";
pub const INVALID_CODE: &str = "INVALID_CODE";
pub const CODE_ALREADY_USED: &str = "CODE_ALREADY_USED";
pub const MANUAL_PATCH_COST: u32 = 1;
pub const WATCH_PATCH_COST: u32 = 10;
pub const DEFAULT_DAILY_ALLOWANCE: u32 = 30;

const STORE_FILE: &str = "fps-credits.json";
const STORE_VERSION: u32 = 1;
const MAC_SALT: &str = "x1t-hub.fps-credits.v1";
const MAX_TRANSACTIONS: usize = 50;
const MAX_REDEEM_CREDITS: u32 = 100_000;

const VENDOR_PUBLIC_KEY: [u8; 32] = [
    0x94, 0x3a, 0xe2, 0xa1, 0xc7, 0x3c, 0x01, 0x9c, 0x87, 0x62, 0x1a, 0x8b, 0xa2, 0x5b, 0x4a, 0xbc,
    0x05, 0x61, 0x1f, 0x89, 0x62, 0xc8, 0x9e, 0x0c, 0xff, 0x63, 0x03, 0x64, 0xd6, 0x6a, 0x36, 0x47,
];

#[derive(Clone, Serialize, Deserialize)]
pub struct CreditTransaction {
    pub timestamp: String,
    pub kind: String,
    pub amount: i64,
    pub note: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct StoredCredits {
    pub version: u32,
    pub daily_allowance: u32,
    pub daily_remaining: u32,
    pub last_reset_date: String,
    pub purchased_credits: u32,
    pub redeemed_ids: Vec<String>,
    pub transactions: Vec<CreditTransaction>,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    payload: StoredCredits,
    mac: String,
}

#[derive(Deserialize, Serialize)]
pub struct RedeemPayload {
    pub v: u32,
    pub id: String,
    pub credits: u32,
}

pub trait RedeemProvider {
    fn id(&self) -> &'static str;
    fn redeem(&self, code: &str) -> Result<RedeemPayload, String>;
}

pub struct LicenseKeyProvider;

impl RedeemProvider for LicenseKeyProvider {
    fn id(&self) -> &'static str {
        "license"
    }

    fn redeem(&self, code: &str) -> Result<RedeemPayload, String> {
        verify_code(code)
    }
}

struct Inner {
    path: PathBuf,
    mac_key: String,
    state: StoredCredits,
    integrity_ok: bool,
}

#[derive(Clone)]
pub struct CreditService(Arc<Mutex<Inner>>);

#[derive(Debug)]
pub struct Reservation {
    pub amount: u32,
    pub from_daily: u32,
    note: String,
}

impl CreditService {
    pub fn load(app: &AppHandle) -> Self {
        let path = app
            .path()
            .app_data_dir()
            .map(|dir| dir.join(STORE_FILE))
            .unwrap_or_else(|_| std::env::temp_dir().join("com.x1t.hub").join(STORE_FILE));
        let fingerprint = machine_fingerprint();
        Self::load_from_path(path, derive_mac_key(&fingerprint), None)
    }

    fn load_from_path(path: PathBuf, mac_key: String, allowance_override: Option<u32>) -> Self {
        let today = today_string();
        let mut integrity_ok = true;
        let mut state = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<Envelope>(&raw) {
                Ok(envelope)
                    if envelope.payload.version == STORE_VERSION
                        && compute_mac(
                            &mac_key,
                            &serde_json::to_string(&envelope.payload).unwrap_or_default(),
                        ) == envelope.mac =>
                {
                    envelope.payload
                }
                _ => {
                    integrity_ok = false;
                    default_state(DEFAULT_DAILY_ALLOWANCE, &today)
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                default_state(DEFAULT_DAILY_ALLOWANCE, &today)
            }
            Err(_) => {
                integrity_ok = false;
                default_state(DEFAULT_DAILY_ALLOWANCE, &today)
            }
        };

        let allowance = allowance_override
            .or_else(env_allowance)
            .unwrap_or(state.daily_allowance)
            .min(1000);
        state.daily_allowance = allowance;
        if state.daily_remaining > allowance {
            state.daily_remaining = allowance;
        }
        ensure_reset(&mut state, allowance, &today);

        let inner = Inner {
            path,
            mac_key,
            state,
            integrity_ok,
        };
        let _ = persist(&inner);
        Self(Arc::new(Mutex::new(inner)))
    }

    pub fn status(&self) -> Value {
        let mut inner = self.0.lock().unwrap();
        refresh_state(&mut inner);
        snapshot(&inner)
    }

    pub fn reserve(&self, cost: u32, note: &str) -> Result<(Reservation, Value), String> {
        let cost = cost.max(1);
        let mut inner = self.0.lock().unwrap();
        refresh_state(&mut inner);
        let backup = inner.state.clone();
        let reservation;
        {
            let state = &mut inner.state;
            if state
                .daily_remaining
                .saturating_add(state.purchased_credits)
                < cost
            {
                return Err(NO_CREDITS.into());
            }
            let from_daily = state.daily_remaining.min(cost);
            state.daily_remaining -= from_daily;
            state.purchased_credits -= cost - from_daily;
            record(state, "spend", -(cost as i64), note);
            reservation = Reservation {
                amount: cost,
                from_daily,
                note: note.to_string(),
            };
        }
        if let Err(err) = persist(&inner) {
            inner.state = backup;
            return Err(err);
        }
        Ok((reservation, snapshot(&inner)))
    }

    pub fn refund(&self, reservation: &Reservation) {
        let mut inner = self.0.lock().unwrap();
        let today = today_string();
        let allowance = inner.state.daily_allowance;
        let reset = ensure_reset(&mut inner.state, allowance, &today);
        let from_purchased = reservation.amount.saturating_sub(reservation.from_daily);
        let refunded = if reset {
            // Daily bucket already reset to `allowance`; only restore purchased credits.
            inner.state.purchased_credits =
                inner.state.purchased_credits.saturating_add(from_purchased);
            from_purchased
        } else {
            inner.state.daily_remaining = inner
                .state
                .daily_remaining
                .saturating_add(reservation.from_daily)
                .min(allowance);
            inner.state.purchased_credits =
                inner.state.purchased_credits.saturating_add(from_purchased);
            reservation.amount
        };
        record(
            &mut inner.state,
            "refund",
            refunded as i64,
            &reservation.note,
        );
        let _ = persist(&inner);
    }

    pub fn redeem(&self, code: &str) -> Result<Value, String> {
        let provider = LicenseKeyProvider;
        let payload = provider.redeem(code)?;
        self.apply_redeem(payload, provider.id())
    }

    #[cfg(test)]
    fn redeem_with_key(&self, code: &str, public_key_bytes: &[u8; 32]) -> Result<Value, String> {
        let payload = verify_code_with_key(code, public_key_bytes)?;
        self.apply_redeem(payload, "license")
    }

    fn apply_redeem(&self, payload: RedeemPayload, provider_id: &str) -> Result<Value, String> {
        let mut inner = self.0.lock().unwrap();
        refresh_state(&mut inner);
        if inner.state.redeemed_ids.iter().any(|id| id == &payload.id) {
            return Err(CODE_ALREADY_USED.into());
        }

        let backup = inner.state.clone();
        inner.state.purchased_credits = inner
            .state
            .purchased_credits
            .saturating_add(payload.credits);
        inner.state.redeemed_ids.push(payload.id);
        record(
            &mut inner.state,
            "redeem",
            payload.credits as i64,
            &format!("{provider_id} key"),
        );
        if let Err(err) = persist(&inner) {
            inner.state = backup;
            return Err(err);
        }

        Ok(json!({
            "credits_added": payload.credits,
            "status": snapshot(&inner),
        }))
    }
}

pub fn packages() -> Value {
    json!([
        { "id": "starter", "name": "Starter", "credits": 50, "price_thb": 19 },
        { "id": "pro", "name": "Pro", "credits": 100, "price_thb": 29 },
        { "id": "bulk", "name": "Bulk", "credits": 500, "price_thb": 129 },
    ])
}

pub fn patch_succeeded(value: &Value) -> bool {
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let Some(first) = value
        .get("files")
        .and_then(Value::as_array)
        .and_then(|f| f.first())
    else {
        return false;
    };
    if first.get("ok").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    first
        .get("output")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

fn default_state(allowance: u32, today: &str) -> StoredCredits {
    StoredCredits {
        version: STORE_VERSION,
        daily_allowance: allowance,
        daily_remaining: allowance,
        last_reset_date: today.to_string(),
        purchased_credits: 0,
        redeemed_ids: Vec::new(),
        transactions: Vec::new(),
    }
}

fn today_string() -> String {
    Local::now().date_naive().format("%Y-%m-%d").to_string()
}

fn env_allowance() -> Option<u32> {
    std::env::var("X1T_FPS_DAILY_CREDITS")
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .map(|value| value.min(1000))
}

fn ensure_reset(state: &mut StoredCredits, allowance: u32, today: &str) -> bool {
    if state.last_reset_date.as_str() >= today {
        return false;
    }
    state.daily_remaining = allowance;
    state.last_reset_date = today.to_string();
    true
}

fn refresh_state(inner: &mut Inner) {
    let allowance = inner.state.daily_allowance;
    let today = today_string();
    if ensure_reset(&mut inner.state, allowance, &today) {
        let _ = persist(inner);
    }
}

fn record(state: &mut StoredCredits, kind: &str, amount: i64, note: &str) {
    state.transactions.insert(
        0,
        CreditTransaction {
            timestamp: Local::now().to_rfc3339(),
            kind: kind.to_string(),
            amount,
            note: note.to_string(),
        },
    );
    state.transactions.truncate(MAX_TRANSACTIONS);
}

fn reset_info(now: DateTime<Local>) -> (String, u64) {
    let midnight = now
        .date_naive()
        .succ_opt()
        .and_then(|date| date.and_hms_opt(0, 0, 0));
    let next = midnight
        .and_then(|naive| Local.from_local_datetime(&naive).earliest())
        .unwrap_or_else(|| now + ChronoDuration::days(1));
    let seconds = (next - now).num_seconds().max(0) as u64;
    (next.to_rfc3339(), seconds)
}

fn snapshot(inner: &Inner) -> Value {
    let (reset_at, seconds_until_reset) = reset_info(Local::now());
    let transactions: Vec<CreditTransaction> =
        inner.state.transactions.iter().take(10).cloned().collect();
    json!({
        "daily_remaining": inner.state.daily_remaining,
        "daily_allowance": inner.state.daily_allowance,
        "purchased_credits": inner.state.purchased_credits,
        "last_reset_date": inner.state.last_reset_date,
        "reset_at": reset_at,
        "seconds_until_reset": seconds_until_reset,
        "integrity_ok": inner.integrity_ok,
        "transactions": transactions,
    })
}

fn persist(inner: &Inner) -> Result<(), String> {
    let payload = serde_json::to_string(&inner.state).map_err(|err| err.to_string())?;
    let mac = compute_mac(&inner.mac_key, &payload);
    let envelope = Envelope {
        payload: inner.state.clone(),
        mac,
    };
    let body = serde_json::to_string_pretty(&envelope).map_err(|err| err.to_string())?;
    if let Some(parent) = inner.path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let tmp = inner.path.with_extension("json.tmp");
    fs::write(&tmp, body).map_err(|err| err.to_string())?;
    fs::rename(&tmp, &inner.path).map_err(|err| err.to_string())
}

fn compute_mac(mac_key: &str, payload: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(mac_key.as_bytes());
    hasher.update(b"|");
    hasher.update(payload.as_bytes());
    hex_encode(&hasher.finalize())
}

fn derive_mac_key(fingerprint: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(fingerprint.as_bytes());
    hasher.update(b"|");
    hasher.update(MAC_SALT.as_bytes());
    hex_encode(&hasher.finalize())
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn verify_code(code: &str) -> Result<RedeemPayload, String> {
    verify_code_with_key(code, &VENDOR_PUBLIC_KEY)
}

fn verify_code_with_key(code: &str, public_key_bytes: &[u8; 32]) -> Result<RedeemPayload, String> {
    let trimmed = code.trim();
    let mut parts = trimmed.split('.');
    if parts.next() != Some("X1T1") {
        return Err(INVALID_CODE.into());
    }
    let payload_part = parts.next().ok_or(INVALID_CODE)?;
    let signature_part = parts.next().ok_or(INVALID_CODE)?;
    if parts.next().is_some() {
        return Err(INVALID_CODE.into());
    }

    let payload_bytes = URL_SAFE_NO_PAD
        .decode(payload_part)
        .map_err(|_| INVALID_CODE.to_string())?;
    let signature_bytes = URL_SAFE_NO_PAD
        .decode(signature_part)
        .map_err(|_| INVALID_CODE.to_string())?;
    let public_key =
        PublicKey::from_slice(public_key_bytes).map_err(|_| INVALID_CODE.to_string())?;
    let signature =
        Signature::from_slice(&signature_bytes).map_err(|_| INVALID_CODE.to_string())?;
    public_key
        .verify(&payload_bytes, &signature)
        .map_err(|_| INVALID_CODE.to_string())?;

    let payload: RedeemPayload =
        serde_json::from_slice(&payload_bytes).map_err(|_| INVALID_CODE.to_string())?;
    if payload.v != 1 || payload.credits == 0 || payload.credits > MAX_REDEEM_CREDITS {
        return Err(INVALID_CODE.into());
    }
    let id_ok = (8..=64).contains(&payload.id.len())
        && payload
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !id_ok {
        return Err(INVALID_CODE.into());
    }
    Ok(payload)
}

#[cfg(windows)]
fn machine_fingerprint() -> String {
    use std::os::windows::process::CommandExt;
    if let Ok(output) = std::process::Command::new("reg")
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\Cryptography",
            "/v",
            "MachineGuid",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            if let Some(line) = text
                .lines()
                .find(|line| line.to_ascii_lowercase().contains("machineguid"))
            {
                if let Some(id) = line.split_whitespace().last() {
                    if !id.is_empty() {
                        return id.trim().to_string();
                    }
                }
            }
        }
    }
    fallback_fingerprint()
}

#[cfg(not(windows))]
fn machine_fingerprint() -> String {
    fallback_fingerprint()
}

fn fallback_fingerprint() -> String {
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "unknown".to_string());
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".to_string());
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    format!("{name}:{user}:{home}").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_compact::{KeyPair, Seed};
    use std::path::Path;

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!("x1t-credit-test-{}", uuid::Uuid::new_v4().simple()))
    }

    fn service(path: &Path) -> CreditService {
        CreditService::load_from_path(path.to_path_buf(), "test-mac-key".to_string(), Some(30))
    }

    fn ephemeral_keypair() -> KeyPair {
        let digest = Sha256::digest(uuid::Uuid::new_v4().as_bytes());
        let keypair = KeyPair::from_seed(Seed::from_slice(&digest).unwrap());
        assert_ne!(&*keypair.pk, &VENDOR_PUBLIC_KEY);
        keypair
    }

    fn public_key_bytes(keypair: &KeyPair) -> [u8; 32] {
        let mut pk = [0u8; 32];
        pk.copy_from_slice(&*keypair.pk);
        pk
    }

    fn signed_code(keypair: &KeyPair, id: &str, credits: u32) -> String {
        let payload = serde_json::to_vec(&RedeemPayload {
            v: 1,
            id: id.to_string(),
            credits,
        })
        .unwrap();
        let signature = keypair.sk.sign(&payload, None);
        format!(
            "X1T1.{}.{}",
            URL_SAFE_NO_PAD.encode(&payload),
            URL_SAFE_NO_PAD.encode(signature.as_ref())
        )
    }

    fn set_state(service: &CreditService, daily: u32, purchased: u32, date: &str) {
        let mut inner = service.0.lock().unwrap();
        inner.state.daily_allowance = 30;
        inner.state.daily_remaining = daily;
        inner.state.purchased_credits = purchased;
        inner.state.last_reset_date = date.to_string();
        persist(&inner).unwrap();
    }

    fn balances(service: &CreditService) -> (u32, u32) {
        let inner = service.0.lock().unwrap();
        (inner.state.daily_remaining, inner.state.purchased_credits)
    }

    #[test]
    fn resets_daily_preserving_purchased() {
        let path = temp_path();
        let service = service(&path);
        set_state(&service, 0, 7, "2026-11-16");

        {
            let mut inner = service.0.lock().unwrap();
            assert!(ensure_reset(&mut inner.state, 30, "2026-11-17"));
            assert_eq!(inner.state.daily_remaining, 30);
            assert_eq!(inner.state.purchased_credits, 7);
            assert!(!ensure_reset(&mut inner.state, 30, "2026-11-17"));
            assert!(!ensure_reset(&mut inner.state, 30, "2026-11-16"));
            assert_eq!(inner.state.daily_remaining, 30);
        }

        let _ = fs::remove_dir_all(&path);
    }

    #[test]
    fn spends_daily_before_purchased_and_blocks_at_zero() {
        let path = temp_path();
        let service = service(&path);
        set_state(&service, 2, 3, &today_string());

        for _ in 0..5 {
            service.reserve(1, "manual patch").unwrap();
        }
        assert_eq!(balances(&service), (0, 0));

        let before = service.status();
        let err = service.reserve(1, "manual patch").unwrap_err();
        assert_eq!(err, NO_CREDITS);
        let after = service.status();
        assert_eq!(before["daily_remaining"], after["daily_remaining"]);
        assert_eq!(before["purchased_credits"], after["purchased_credits"]);

        let _ = fs::remove_dir_all(&path);
    }

    #[test]
    fn refunds_restore_the_bucket() {
        let path = temp_path();
        let service = service(&path);
        set_state(&service, 1, 1, &today_string());

        let (first, _) = service.reserve(1, "manual patch").unwrap();
        let (second, _) = service.reserve(1, "manual patch").unwrap();
        service.refund(&first);
        service.refund(&second);

        assert_eq!(balances(&service), (1, 1));
        let inner = service.0.lock().unwrap();
        let refunds = inner
            .state
            .transactions
            .iter()
            .filter(|txn| txn.kind == "refund")
            .count();
        assert_eq!(refunds, 2);

        drop(inner);
        let _ = fs::remove_dir_all(&path);
    }

    #[test]
    fn redeem_key_adds_purchased_once() {
        let path = temp_path();
        let service = service(&path);
        let keypair = ephemeral_keypair();
        let pk = public_key_bytes(&keypair);

        let code = signed_code(&keypair, "testcode0001", 50);
        // Ephemeral test keys must never verify against the embedded vendor public key.
        assert_eq!(verify_code(&code).err().as_deref(), Some(INVALID_CODE));

        let result = service.redeem_with_key(&code, &pk).unwrap();
        assert_eq!(result["credits_added"], 50);
        assert_eq!(result["status"]["purchased_credits"], 50);

        assert_eq!(
            service.redeem_with_key(&code, &pk).unwrap_err(),
            CODE_ALREADY_USED
        );

        let mut tampered = signed_code(&keypair, "testcode0003", 50).into_bytes();
        let last = tampered.len() - 1;
        tampered[last] = if tampered[last] == b'A' { b'B' } else { b'A' };
        let tampered = String::from_utf8(tampered).unwrap();
        assert_eq!(
            service.redeem_with_key(&tampered, &pk).unwrap_err(),
            INVALID_CODE
        );

        let _ = fs::remove_dir_all(&path);
    }

    #[test]
    fn tampering_with_the_store_drops_purchased_credits() {
        let path = temp_path();
        let service = service(&path);
        set_state(&service, 5, 10, &today_string());
        drop(service);

        let raw = fs::read_to_string(&path).unwrap();
        let edited = raw.replace("\"purchased_credits\": 10", "\"purchased_credits\": 100");
        assert_ne!(raw, edited);
        fs::write(&path, edited).unwrap();

        let reloaded =
            CreditService::load_from_path(path.clone(), "test-mac-key".to_string(), Some(30));
        let inner = reloaded.0.lock().unwrap();
        assert!(!inner.integrity_ok);
        assert_eq!(inner.state.purchased_credits, 0);

        drop(inner);
        let rewritten = fs::read_to_string(&path).unwrap();
        let envelope: Envelope = serde_json::from_str(&rewritten).unwrap();
        assert_eq!(
            envelope.mac,
            compute_mac(
                "test-mac-key",
                &serde_json::to_string(&envelope.payload).unwrap()
            )
        );

        let _ = fs::remove_dir_all(&path);
    }

    #[test]
    fn patch_succeeded_requires_non_empty_output() {
        assert!(patch_succeeded(&json!({
            "ok": true,
            "files": [{ "ok": true, "output": "C:\\Out\\clip_X1T.mp4" }]
        })));
        assert!(!patch_succeeded(&json!({ "ok": true, "files": [] })));
        assert!(!patch_succeeded(&json!({
            "ok": true,
            "files": [{ "ok": true, "output": "" }]
        })));
        assert!(!patch_succeeded(&json!({
            "ok": true,
            "files": [{ "ok": true, "output": null }]
        })));
        assert!(!patch_succeeded(&json!({
            "ok": false,
            "files": [{ "ok": false, "output": "C:\\Out\\clip_X1T.mp4" }]
        })));
    }

    #[test]
    fn refund_across_midnight_rollover_preserves_allowance_and_restores_purchased_only() {
        let path = temp_path();
        let service = service(&path);
        set_state(&service, 1, 5, &today_string());

        let (reservation, _) = service.reserve(3, "watch folder patch").unwrap();
        assert_eq!(reservation.from_daily, 1);
        assert_eq!(balances(&service), (0, 3));

        // Simulate midnight having rolled over so today > last_reset_date.
        {
            let mut inner = service.0.lock().unwrap();
            inner.state.last_reset_date = "2000-01-01".to_string();
        }
        service.refund(&reservation);

        // Daily resets to 30; only the 2 purchased credits are refunded, not the expired daily credit.
        assert_eq!(balances(&service), (30, 5));

        let _ = fs::remove_dir_all(&path);
    }
}
