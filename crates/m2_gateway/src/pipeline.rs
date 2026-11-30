// ============================================================================
// FILE: src/pipeline.rs
// STATUS: 100% PURE FUNCTION COMPOSITION & IMMUTABLE STATE MACHINE (Jantung Gateway Modul 2)
// TUGAS MODUL 2: Menyatukan seluruh alur transmisi tervalidasi, identifikasi perangkat,
//                kontrol interval, deteksi anomali edge, retry & offline buffering,
//                serta penyerahan kontrak ke Modul 3 (`ReadingSink`).
// ============================================================================

use crate::anomaly::{
    check_anomaly, check_interval, should_trigger_buzzer, validate_and_transform,
};
use crate::contracts::{M3IngestEnvelope, PlotMeta, RawReading};
use crate::device::{Device, Registry};
use crate::rbac::Role;
use crate::retry::{enqueue_after_retry_exhausted, take_reconnect_batch, BufferedItem};
use crate::user::{sinkron_perangkat_user_murni, Kepemilikan, User};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewaySnapshot {
    pub registry: Registry,
    pub kepemilikan: Kepemilikan,
    pub users: Vec<User>,
    pub network_online: bool,
    pub offline_buffer: Vec<BufferedItem>,
    pub processed_events: HashSet<String>,
    pub last_sampling_time: HashMap<String, u64>,
    pub m3_sink_records: Vec<M3IngestEnvelope>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PipelineOutcome {
    ForwardedToM3 {
        envelope: M3IngestEnvelope,
        message: String,
    },
    BufferedOffline {
        buffered_count: usize,
        message: String,
    },
    Rejected {
        code: u16,
        reason: String,
    },
}

impl GatewaySnapshot {
    /// Fungsi murni: Membuat state awal sistem beserta akun pengguna (`Admin`, `Operator`, `Viewer`),
    /// perangkat terdaftar, dan pemetaan petak lahan gambut.
    pub fn initial_seed() -> Self {
        let dev1 = Device::provision(
            "ESP32-GAMBUT-01",
            "Node Sensor Gambut Blok A (Kalimantan)",
            "ESP32-DOIT + SIM7000E + ADS1115 + DS18B20 + DFRobot Moisture/pH/EC",
            10,
        )
        .unwrap_or_else(|_| Device::new("ESP32-GAMBUT-01", "Node Blok A", "ESP32"));

        let dev2 = Device::provision(
            "ESP32-GAMBUT-02",
            "Node Sensor Gambut Blok B (Kalimantan)",
            "ESP32-DOIT + SIM7000E + ADS1115 + DS18B20 + DFRobot Moisture/pH/EC",
            15,
        )
        .unwrap_or_else(|_| Device::new("ESP32-GAMBUT-02", "Node Blok B", "ESP32"));

        let registry = Registry::new()
            .registrasi_murni(dev1)
            .and_then(|r| r.registrasi_murni(dev2))
            .unwrap_or_default();

        let plot1 = PlotMeta {
            plot_id: "PLOT-KALTENG-01".to_string(),
            name: "Petak Nanas Gambut Blok A".to_string(),
            latitude: -2.2083,
            longitude: 113.9167,
            area_ha: 1.5,
            plant: "nanas".to_string(),
        };
        let plot2 = PlotMeta {
            plot_id: "PLOT-KALTENG-02".to_string(),
            name: "Petak Padi Rawa Gambut Blok B".to_string(),
            latitude: -2.2150,
            longitude: 113.9220,
            area_ha: 2.2,
            plant: "padi-gambut".to_string(),
        };

        let kepemilikan = Kepemilikan::new()
            .tetapkan_lengkap_murni("ESP32-GAMBUT-01", "petani_budi", plot1)
            .tetapkan_lengkap_murni("ESP32-GAMBUT-02", "petani_siti", plot2);

        let base_users = vec![
            User::new("admin_utama", Role::Admin).with_password("admin123"),
            User::new("petani_budi", Role::Operator).with_password("budi123"),
            User::new("petani_siti", Role::Operator).with_password("siti123"),
            User::new("peneliti_rina", Role::Viewer).with_password("rina123"),
        ];
        let users = sinkron_perangkat_user_murni(&base_users, &kepemilikan);

        Self {
            registry,
            kepemilikan,
            users,
            network_online: true,
            offline_buffer: Vec::new(),
            processed_events: HashSet::new(),
            last_sampling_time: HashMap::new(),
            m3_sink_records: Vec::new(),
        }
    }

    /// Fungsi murni: Membuat state awal server lengkap dengan deret data pembacaan awal
    /// untuk 2 petak lahan (Petani Budi & Petani Siti).
    pub fn initial_seed_with_readings() -> Self {
        let initial_readings: Vec<RawReading> = vec![
            RawReading {
                event_id: "evt-init-budi-01".to_string(),
                device_id: "ESP32-GAMBUT-01".to_string(),
                ts: "2026-11-30T01:00:00Z".to_string(),
                timestamp_sec: 100,
                moisture_raw: 62.0,
                temperature_raw: 27.6,
                ph_raw: 4.5,
                ec_raw: 1.05,
            },
            RawReading {
                event_id: "evt-init-budi-02".to_string(),
                device_id: "ESP32-GAMBUT-01".to_string(),
                ts: "2026-11-30T02:00:00Z".to_string(),
                timestamp_sec: 120,
                moisture_raw: 64.5,
                temperature_raw: 28.0,
                ph_raw: 4.6,
                ec_raw: 1.10,
            },
            RawReading {
                event_id: "evt-init-siti-01".to_string(),
                device_id: "ESP32-GAMBUT-02".to_string(),
                ts: "2026-11-30T01:00:00Z".to_string(),
                timestamp_sec: 100,
                moisture_raw: 72.0,
                temperature_raw: 27.2,
                ph_raw: 4.8,
                ec_raw: 1.30,
            },
            RawReading {
                event_id: "evt-init-siti-02".to_string(),
                device_id: "ESP32-GAMBUT-02".to_string(),
                ts: "2026-11-30T02:00:00Z".to_string(),
                timestamp_sec: 120,
                moisture_raw: 84.0,
                temperature_raw: 27.8,
                ph_raw: 4.9,
                ec_raw: 1.42,
            },
        ];

        initial_readings
            .into_iter()
            .fold(Self::initial_seed(), |snap, raw| {
                process_sensor_event_pure(&snap, raw).0
            })
    }
}

/// Fungsi murni utama (default protokol HTTP).
pub fn process_sensor_event_pure(
    snapshot: &GatewaySnapshot,
    raw: RawReading,
) -> (GatewaySnapshot, PipelineOutcome) {
    process_sensor_event_with_protocol_pure(snapshot, raw, "HTTP")
}

/// Jantung pipa pemrosesan murni Modul 2 (mendukung HTTP & MQTT).
pub fn process_sensor_event_with_protocol_pure(
    snapshot: &GatewaySnapshot,
    raw: RawReading,
    protocol: &str,
) -> (GatewaySnapshot, PipelineOutcome) {
    // 1. Cek jika jaringan sedang Offline -> retry habis -> simpan ke Offline Buffer (Immutable)
    if !snapshot.network_online {
        let next_buffer =
            enqueue_after_retry_exhausted(&snapshot.offline_buffer, raw.clone(), protocol, 3, 500);
        let count = next_buffer.len();
        let next_snapshot = GatewaySnapshot {
            offline_buffer: next_buffer,
            ..snapshot.clone()
        };
        return (
            next_snapshot,
            PipelineOutcome::BufferedOffline {
                buffered_count: count,
                message: format!(
                    "[{protocol}] Jaringan OFFLINE: Retry 3x (500ms, 1000ms, 2000ms) gagal -> Event '{}' dari '{}' disimpan ke Offline Buffer (Total antrean: {count})",
                    raw.event_id, raw.device_id
                ),
            },
        );
    }

    // 2. Cek duplikasi event_id (Idempotency)
    if snapshot.processed_events.contains(&raw.event_id) {
        return (
            snapshot.clone(),
            PipelineOutcome::Rejected {
                code: 409,
                reason: format!("Event '{}' sudah pernah diproses sebelumnya", raw.event_id),
            },
        );
    }

    // 3. Cek apakah perangkat terdaftar di Registry (Device Identification)
    let device = match snapshot.registry.cari(&raw.device_id) {
        Some(d) => d,
        None => {
            return (
                snapshot.clone(),
                PipelineOutcome::Rejected {
                    code: 401,
                    reason: format!(
                        "Perangkat '{}' tidak terdaftar di Registry Modul 2",
                        raw.device_id
                    ),
                },
            );
        }
    };

    // 4. Cek pemetaan pemilik & PlotMeta untuk kontrak Modul 3
    let (owner, plot_meta) = match (
        snapshot.kepemilikan.pemilik(&raw.device_id),
        snapshot.kepemilikan.plot_of(&raw.device_id),
    ) {
        (Some(o), Some(p)) => (o.clone(), p.clone()),
        _ => {
            return (
                snapshot.clone(),
                PipelineOutcome::Rejected {
                    code: 403,
                    reason: format!(
                        "Perangkat '{}' belum dipetakan ke pemilik atau PlotMeta",
                        raw.device_id
                    ),
                },
            );
        }
    };

    // 5. Cek Interval Sampling (Sampling Interval Control)
    if let Some(&last_ts) = snapshot
        .last_sampling_time
        .get(&raw.device_id)
        .filter(|&&last_ts| {
            !check_interval(raw.timestamp_sec, last_ts, device.sampling_interval_sec)
        })
    {
        let selisih = raw.timestamp_sec.saturating_sub(last_ts);
        return (
            snapshot.clone(),
            PipelineOutcome::Rejected {
                code: 429,
                reason: format!(
                    "Sampling terlalu cepat ({selisih}s < interval {}s). Menghemat baterai 18650 & kuota SIM7000E.",
                    device.sampling_interval_sec
                ),
            },
        );
    }

    // 6. Validasi & Transformasi Fungsional (RawReading -> SoilReading) + Deteksi Anomali Edge
    let soil_reading = match validate_and_transform(&raw, &plot_meta) {
        Ok(r) => r,
        Err(err_msg) => {
            return (
                snapshot.clone(),
                PipelineOutcome::Rejected {
                    code: 400,
                    reason: err_msg,
                },
            );
        }
    };

    let anomalies = check_anomaly(&raw);
    let buzzer_alarm_active = should_trigger_buzzer(soil_reading.quality);

    let envelope = M3IngestEnvelope {
        reading: soil_reading,
        plot_meta,
        owner_username: owner,
        anomalies,
        buzzer_alarm_active,
    };

    // 7. Bangun Snapshot Baru secara Immutable (Tanpa memutasi snapshot lama)
    let next_events: HashSet<String> = snapshot
        .processed_events
        .iter()
        .cloned()
        .chain(std::iter::once(raw.event_id.clone()))
        .collect();

    let next_last_time: HashMap<String, u64> = snapshot
        .last_sampling_time
        .iter()
        .map(|(k, v)| (k.clone(), *v))
        .chain(std::iter::once((raw.device_id.clone(), raw.timestamp_sec)))
        .collect();

    let next_m3_records: Vec<M3IngestEnvelope> = snapshot
        .m3_sink_records
        .iter()
        .cloned()
        .chain(std::iter::once(envelope.clone()))
        .collect();

    let next_snapshot = GatewaySnapshot {
        processed_events: next_events,
        last_sampling_time: next_last_time,
        m3_sink_records: next_m3_records,
        ..snapshot.clone()
    };

    let msg = if envelope.buzzer_alarm_active {
        format!(
            "[{protocol}] Diterima dengan ALARM BUZZER AKTIF (Quality: {:?}) -> Diteruskan ke ReadingSink M3",
            envelope.reading.quality
        )
    } else {
        format!(
            "[{protocol}] Validasi sukses (Quality: {:?}) -> SoilReading & PlotMeta diteruskan ke ReadingSink M3",
            envelope.reading.quality
        )
    };

    (
        next_snapshot,
        PipelineOutcome::ForwardedToM3 {
            envelope,
            message: msg,
        },
    )
}

/// Upload-on-Reconnect murni menggunakan Higher-Order Function `.fold()`.
pub fn flush_offline_buffer_pure(
    snapshot: &GatewaySnapshot,
) -> (GatewaySnapshot, Vec<PipelineOutcome>) {
    let online_snapshot = GatewaySnapshot {
        network_online: true,
        offline_buffer: Vec::new(),
        ..snapshot.clone()
    };

    let (batch_to_send, _) =
        take_reconnect_batch(&snapshot.offline_buffer, snapshot.offline_buffer.len());

    batch_to_send.into_iter().fold(
        (online_snapshot, Vec::new()),
        |(current_snap, outcomes), item| {
            let (next_snap, outcome) = process_sensor_event_pure(&current_snap, item.raw);
            let next_outcomes = outcomes
                .into_iter()
                .chain(std::iter::once(outcome))
                .collect();
            (next_snap, next_outcomes)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::QualityFlag;

    #[test]
    fn test_end_to_end_pure_pipeline_and_offline_reconnect() {
        let s0 = GatewaySnapshot::initial_seed();

        let raw1 = RawReading {
            event_id: "evt-100".to_string(),
            device_id: "ESP32-GAMBUT-01".to_string(),
            ts: "2026-11-01T10:00:00Z".to_string(),
            timestamp_sec: 1000,
            moisture_raw: 65.0,
            temperature_raw: 28.5,
            ph_raw: 4.4,
            ec_raw: 1.1,
        };

        // 1. Kirim saat Online -> Masuk ke M3 Sink dengan Quality Good
        let (s1, out1) = process_sensor_event_pure(&s0, raw1);
        assert!(matches!(out1, PipelineOutcome::ForwardedToM3 { .. }));
        assert_eq!(s1.m3_sink_records.len(), 1);
        assert_eq!(s1.m3_sink_records[0].reading.quality, QualityFlag::Good);

        // 2. Matikan jaringan (Offline) -> Kirim data via MQTT -> Masuk ke Offline Buffer setelah 3x retry
        let s_offline = GatewaySnapshot {
            network_online: false,
            ..s1
        };
        let raw2 = RawReading {
            event_id: "evt-101".to_string(),
            device_id: "ESP32-GAMBUT-01".to_string(),
            ts: "2026-11-01T10:00:20Z".to_string(),
            timestamp_sec: 1020,
            moisture_raw: 62.0,
            temperature_raw: 29.0,
            ph_raw: 4.3,
            ec_raw: 1.2,
        };
        let (s2, out2) = process_sensor_event_with_protocol_pure(&s_offline, raw2, "MQTT");
        assert!(matches!(out2, PipelineOutcome::BufferedOffline { .. }));
        assert_eq!(s2.offline_buffer.len(), 1);
        assert_eq!(s2.offline_buffer[0].failed_attempts, 3);
        assert_eq!(s2.m3_sink_records.len(), 1);

        // 3. Reconnect (Upload-on-Reconnect dengan fold murni) -> Buffer terkirim ke M3!
        let (s3, flush_outcomes) = flush_offline_buffer_pure(&s2);
        assert_eq!(flush_outcomes.len(), 1);
        assert!(s3.offline_buffer.is_empty());
        assert_eq!(s3.m3_sink_records.len(), 2);
    }
}
