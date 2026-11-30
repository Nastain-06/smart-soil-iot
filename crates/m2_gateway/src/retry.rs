// ============================================================================
// FILE: src/retry.rs
// STATUS: PURE FUNCTIONS (MQTT/HTTP Retry Policy, Backoff Rekursif & Offline Buffering)
//         + SIDE-EFFECT FUNCTION (`send_with_retry` untuk eksekusi pengiriman dengan backoff)
// TUGAS MODUL 2:
//   - Implement MQTT/HTTP connectivity with retry logic
//   - Build offline buffering and upload-on-reconnect behavior
// ============================================================================

use crate::contracts::RawReading;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::time::Duration;

/// Item yang tersimpan di dalam antrean Offline Buffer saat sinyal lapangan putus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BufferedItem {
    pub raw: RawReading,
    pub failed_attempts: u32,
    pub reason: String,
}

// ============================================================================
// BAGIAN 1: PURE FUNCTIONS (Fungsi Murni Tanpa Efek Samping, Bebas I/O)
// ============================================================================

/// Pengecekan kode HTTP: status >= 500 atau timeout (`None`) wajib di-retry;
/// status 200/400/401/403/409 tidak di-retry.
pub fn should_retry(status_code: Option<u16>) -> bool {
    match status_code {
        Some(200) | Some(400) | Some(401) | Some(403) | Some(409) => false,
        Some(status) if status >= 500 => true,
        None => true,
        _ => false,
    }
}

/// Bukti Pemrograman Fungsional: Rekursi Murni (*Pure Recursion*).
/// Menghitung jeda waktu tunggu *exponential backoff* (500ms -> 1000ms -> 2000ms)
/// dengan memanggil dirinya sendiri tanpa loop mutabel.
pub fn hitung_backoff_ms(attempt: u32, base_ms: u64) -> u64 {
    if attempt <= 1 {
        base_ms
    } else {
        2 * hitung_backoff_ms(attempt - 1, base_ms)
    }
}

/// Fungsi murni (HOF + Rekursi): Menyusun daftar jadwal tunggu retry secara deklaratif.
pub fn rencanakan_jadwal_retry(max_attempts: u32, base_ms: u64) -> Vec<u64> {
    (1..=max_attempts)
        .map(|attempt| hitung_backoff_ms(attempt, base_ms))
        .collect()
}

/// Fungsi murni: Memvalidasi dan mengekstrak `device_id` dari topik MQTT
/// berformat `smart-soil/v1/{device_id}/telemetry`.
pub fn parse_mqtt_topic(topic: &str) -> Result<String, String> {
    let parts: Vec<&str> = topic.trim().split('/').collect();
    match parts.as_slice() {
        ["smart-soil", "v1", device_id, "telemetry"] if !device_id.trim().is_empty() => {
            Ok((*device_id).to_string())
        }
        _ => Err(format!(
            "Format topik MQTT '{topic}' tidak valid (gunakan: smart-soil/v1/<device_id>/telemetry)"
        )),
    }
}

/// Bukti Pemrograman Fungsional: Immutability (Antrean Offline Buffer).
/// Menambahkan data sensor ke antrean buffer memakai `.chain()` yang menghasilkan
/// `Vec<BufferedItem>` baru tanpa memutasi slice buffer lama, serta mencegah duplikat `event_id`.
pub fn enqueue_offline(
    current_buffer: &[BufferedItem],
    raw: RawReading,
    reason: &str,
) -> Vec<BufferedItem> {
    enqueue_offline_with_attempts(current_buffer, raw, 1, reason)
}

pub fn enqueue_offline_with_attempts(
    current_buffer: &[BufferedItem],
    raw: RawReading,
    failed_attempts: u32,
    reason: &str,
) -> Vec<BufferedItem> {
    let already_exists = current_buffer
        .iter()
        .any(|item| item.raw.event_id == raw.event_id);

    if already_exists {
        current_buffer.to_vec()
    } else {
        current_buffer
            .iter()
            .cloned()
            .chain(std::iter::once(BufferedItem {
                raw,
                failed_attempts,
                reason: reason.to_string(),
            }))
            .collect()
    }
}

/// Fungsi murni: Menyimpan ke Offline Buffer setelah seluruh percobaan retry gagal.
pub fn enqueue_after_retry_exhausted(
    current_buffer: &[BufferedItem],
    raw: RawReading,
    protocol: &str,
    max_attempts: u32,
    base_ms: u64,
) -> Vec<BufferedItem> {
    let jadwal: Vec<String> = rencanakan_jadwal_retry(max_attempts, base_ms)
        .into_iter()
        .map(|ms| format!("{ms}ms"))
        .collect();
    let reason = format!(
        "[{protocol}] Gagal kirim setelah {max_attempts}x retry (backoff: {}) -> diamankan di Offline Buffer",
        jadwal.join(", ")
    );
    enqueue_offline_with_attempts(current_buffer, raw, max_attempts, &reason)
}

/// Upload-on-Reconnect Batching (Pure Function):
/// Memisahkan data antrean buffer yang siap dikirim otomatis saat koneksi pulih.
pub fn take_reconnect_batch(
    current_buffer: &[BufferedItem],
    batch_size: usize,
) -> (Vec<BufferedItem>, Vec<BufferedItem>) {
    let to_send = current_buffer.iter().take(batch_size).cloned().collect();
    let remaining = current_buffer.iter().skip(batch_size).cloned().collect();
    (to_send, remaining)
}

/// Filter antrean buffer berdasarkan `device_id`.
pub fn filter_buffer_by_device(
    current_buffer: &[BufferedItem],
    device_id: &str,
) -> Vec<BufferedItem> {
    current_buffer
        .iter()
        .filter(|item| item.raw.device_id == device_id)
        .cloned()
        .collect()
}

// ============================================================================
// BAGIAN 2: HIGHER-ORDER ASYNC RETRY RUNNER (Komunikasi Jaringan HTTP/MQTT)
// ============================================================================

/// Higher-Order Async Function: Menjalankan pengiriman data sensor (`transport_fn`)
/// dengan mekanisme *auto-retry* dan *exponential backoff* rekursif.
pub async fn send_with_retry<F, Fut>(
    data: &RawReading,
    max_attempts: u32,
    base_ms: u64,
    mut transport_fn: F,
) -> Result<(), String>
where
    F: FnMut(RawReading) -> Fut,
    Fut: Future<Output = Option<u16>>,
{
    for attempt in 1..=max_attempts {
        let status_opt = transport_fn(data.clone()).await;
        if !should_retry(status_opt) {
            return match status_opt {
                Some(code) if (200..300).contains(&code) => Ok(()),
                Some(code) => Err(format!("Pengiriman ditolak dengan status HTTP {code}")),
                None => Err("Pengiriman gagal tanpa kode status".to_string()),
            };
        }

        if attempt < max_attempts {
            let wait_ms = hitung_backoff_ms(attempt, base_ms);
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
        }
    }

    Err(format!(
        "Koneksi gagal setelah {max_attempts} percobaan -> dialihkan ke Offline Buffer"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_raw(event_id: &str, device_id: &str) -> RawReading {
        RawReading {
            event_id: event_id.to_string(),
            device_id: device_id.to_string(),
            ts: "2026-11-01T10:00:00Z".to_string(),
            timestamp_sec: 100,
            moisture_raw: 65.0,
            temperature_raw: 28.0,
            ph_raw: 4.5,
            ec_raw: 1.1,
        }
    }

    #[test]
    fn test_retry_policy() {
        assert!(!should_retry(Some(200)));
        assert!(!should_retry(Some(400)));
        assert!(!should_retry(Some(401)));
        assert!(!should_retry(Some(409)));
        assert!(should_retry(Some(500)));
        assert!(should_retry(Some(503)));
        assert!(should_retry(None));
    }

    #[test]
    fn test_recursive_backoff_and_mqtt_topic() {
        assert_eq!(hitung_backoff_ms(1, 500), 500);
        assert_eq!(hitung_backoff_ms(2, 500), 1000);
        assert_eq!(hitung_backoff_ms(3, 500), 2000);
        assert_eq!(hitung_backoff_ms(4, 500), 4000);
        assert_eq!(rencanakan_jadwal_retry(3, 500), vec![500, 1000, 2000]);

        assert_eq!(
            parse_mqtt_topic("smart-soil/v1/ESP32-GAMBUT-01/telemetry").unwrap(),
            "ESP32-GAMBUT-01"
        );
        assert!(parse_mqtt_topic("topik/salah").is_err());
    }

    #[test]
    fn test_immutable_offline_buffering_and_reconnect() {
        let empty: Vec<BufferedItem> = Vec::new();
        let buf1 =
            enqueue_after_retry_exhausted(&empty, sample_raw("evt-1", "ESP32-01"), "MQTT", 3, 500);
        assert!(empty.is_empty());
        assert_eq!(buf1.len(), 1);
        assert_eq!(buf1[0].failed_attempts, 3);

        let buf_dup = enqueue_offline(&buf1, sample_raw("evt-1", "ESP32-01"), "Offline");
        assert_eq!(buf_dup.len(), 1);

        let buf2 = enqueue_offline(&buf1, sample_raw("evt-2", "ESP32-02"), "Offline");
        assert_eq!(buf2.len(), 2);

        let (batch, remaining) = take_reconnect_batch(&buf2, 1);
        assert_eq!(batch.len(), 1);
        assert_eq!(remaining.len(), 1);
        assert_eq!(batch[0].raw.event_id, "evt-1");
        assert_eq!(remaining[0].raw.event_id, "evt-2");
    }
}
