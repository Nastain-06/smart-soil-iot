use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use rusqlite::types::Type;
use rusqlite::{params, Connection, OptionalExtension, Row, ToSql};
use soil_contracts::reading::NutrientCategory;
use soil_contracts::{
    Alert, AlertLevel, AlertSink, ContractError, DeviceId, PlotId, Provenance, QualityFlag,
    ReadingSink, ReadingSource, ReadingWindow, Result, SoilReading,
};

use crate::aggregate::{validate_integrity, validate_reading};
use crate::devices::DeviceMeta;
use crate::plots::PlotMeta;

const MAX_ALERT_MESSAGE_CHARS: usize = 500;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS readings (
    device_id    TEXT    NOT NULL,
    plot_id      TEXT    NOT NULL,
    ts_ms        INTEGER NOT NULL,
    moisture     REAL    NOT NULL,
    temperature  REAL    NOT NULL,
    ph           REAL    NOT NULL,
    ec           REAL    NOT NULL,
    quality      TEXT    NOT NULL,
    npk_pct      REAL    NOT NULL DEFAULT 0.0,
    npk_category TEXT    NOT NULL DEFAULT 'ideal',
    PRIMARY KEY (device_id, ts_ms)
);
CREATE INDEX IF NOT EXISTS idx_readings_plot_ts ON readings (plot_id, ts_ms);

CREATE TABLE IF NOT EXISTS alerts (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    plot_id    TEXT    NOT NULL,
    ts_ms      INTEGER NOT NULL,
    level      TEXT    NOT NULL,
    message    TEXT    NOT NULL,
    provenance TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_alerts_plot_ts ON alerts (plot_id, ts_ms);

CREATE TABLE IF NOT EXISTS plots (
    plot_id   TEXT PRIMARY KEY,
    name      TEXT NOT NULL,
    latitude  REAL,
    longitude REAL,
    area_ha   REAL,
    plant     TEXT
);

CREATE TABLE IF NOT EXISTS devices (
    device_id   TEXT PRIMARY KEY,
    external_id TEXT UNIQUE,
    name        TEXT NOT NULL,
    region      TEXT,
    latitude    REAL,
    longitude   REAL,
    plot_id     TEXT,
    plant       TEXT
);

CREATE TABLE IF NOT EXISTS plot_aliases (
    external_id TEXT PRIMARY KEY,
    plot_id     TEXT NOT NULL
);
";

const READING_COLUMNS: &str =
    "device_id, plot_id, ts_ms, moisture, temperature, ph, ec, quality, npk_pct, npk_category";
const DEVICE_COLUMNS: &str =
    "device_id, external_id, name, region, latitude, longitude, plot_id, plant";

fn poisoned() -> ContractError {
    ContractError::Storage("lock rusak".into())
}

fn db(error: rusqlite::Error) -> ContractError {
    ContractError::Storage(error.to_string())
}

// Fungsi murni: pengubah tipe kontrak <-> teks/angka di tabel.

fn quality_text(quality: QualityFlag) -> &'static str {
    match quality {
        QualityFlag::Good => "good",
        QualityFlag::Suspect => "suspect",
        QualityFlag::Bad => "bad",
        QualityFlag::Calibrating => "calibrating",
    }
}

fn quality_from_text(text: &str) -> Option<QualityFlag> {
    match text {
        "good" => Some(QualityFlag::Good),
        "suspect" => Some(QualityFlag::Suspect),
        "bad" => Some(QualityFlag::Bad),
        "calibrating" => Some(QualityFlag::Calibrating),
        _ => None,
    }
}

fn nutrient_text(category: NutrientCategory) -> &'static str {
    match category {
        NutrientCategory::TooLittle => "too_little",
        NutrientCategory::Ideal => "ideal",
        NutrientCategory::TooMuch => "too_much",
    }
}

fn nutrient_from_text(text: &str) -> Option<NutrientCategory> {
    match text {
        "too_little" => Some(NutrientCategory::TooLittle),
        "ideal" => Some(NutrientCategory::Ideal),
        "too_much" => Some(NutrientCategory::TooMuch),
        _ => None,
    }
}

fn level_text(level: AlertLevel) -> &'static str {
    match level {
        AlertLevel::Info => "info",
        AlertLevel::Warning => "warning",
        AlertLevel::Critical => "critical",
    }
}

fn level_from_text(text: &str) -> Option<AlertLevel> {
    match text {
        "info" => Some(AlertLevel::Info),
        "warning" => Some(AlertLevel::Warning),
        "critical" => Some(AlertLevel::Critical),
        _ => None,
    }
}

fn time_from_millis(ms: i64) -> Option<DateTime<Utc>> {
    Utc.timestamp_millis_opt(ms).single()
}

fn bad_column(index: usize, why: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, Type::Text, why.into())
}

fn uuid_at(row: &Row, index: usize) -> rusqlite::Result<uuid::Uuid> {
    let text: String = row.get(index)?;
    uuid::Uuid::parse_str(&text).map_err(|_| bad_column(index, "uuid tidak valid"))
}

fn optional_uuid_at(row: &Row, index: usize) -> rusqlite::Result<Option<uuid::Uuid>> {
    let text: Option<String> = row.get(index)?;
    text.map(|t| uuid::Uuid::parse_str(&t).map_err(|_| bad_column(index, "uuid tidak valid")))
        .transpose()
}

fn time_at(row: &Row, index: usize) -> rusqlite::Result<DateTime<Utc>> {
    let ms: i64 = row.get(index)?;
    time_from_millis(ms).ok_or_else(|| bad_column(index, "waktu tidak valid"))
}

fn reading_from_row(row: &Row) -> rusqlite::Result<SoilReading> {
    let quality: String = row.get(7)?;
    let npk_category: String = row.get(9)?;
    Ok(SoilReading {
        device_id: DeviceId(uuid_at(row, 0)?),
        plot_id: PlotId(uuid_at(row, 1)?),
        ts: time_at(row, 2)?,
        moisture_pct: row.get::<_, f64>(3)? as f32,
        temperature_c: row.get::<_, f64>(4)? as f32,
        npk_pct: row.get::<_, f64>(8)? as f32,
        npk_category: nutrient_from_text(&npk_category)
            .ok_or_else(|| bad_column(9, "kategori NPK tidak dikenal"))?,
        ph: row.get::<_, f64>(5)? as f32,
        ec_ms_cm: row.get::<_, f64>(6)? as f32,
        quality: quality_from_text(&quality)
            .ok_or_else(|| bad_column(7, "status kualitas tidak dikenal"))?,
    })
}

fn alert_from_row(row: &Row) -> rusqlite::Result<Alert> {
    let level: String = row.get(2)?;
    let provenance: String = row.get(4)?;
    Ok(Alert {
        plot_id: PlotId(uuid_at(row, 0)?),
        ts: time_at(row, 1)?,
        level: level_from_text(&level).ok_or_else(|| bad_column(2, "level tidak dikenal"))?,
        message: row.get(3)?,
        provenance: serde_json::from_str::<Provenance>(&provenance)
            .map_err(|_| bad_column(4, "provenance rusak"))?,
    })
}

fn plot_from_row(row: &Row) -> rusqlite::Result<PlotMeta> {
    Ok(PlotMeta {
        plot_id: PlotId(uuid_at(row, 0)?),
        name: row.get(1)?,
        latitude: row.get(2)?,
        longitude: row.get(3)?,
        area_ha: row.get(4)?,
        plant: row.get(5)?,
    })
}

fn device_from_row(row: &Row) -> rusqlite::Result<DeviceMeta> {
    Ok(DeviceMeta {
        device_id: DeviceId(uuid_at(row, 0)?),
        external_id: row.get(1)?,
        name: row.get(2)?,
        region: row.get(3)?,
        latitude: row.get(4)?,
        longitude: row.get(5)?,
        plot_id: optional_uuid_at(row, 6)?.map(PlotId),
        plant: row.get(7)?,
    })
}

fn readings_columns(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("PRAGMA table_info(readings)").map_err(db)?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(db)?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
}

fn migrate_readings_table(conn: &Connection) -> Result<()> {
    let cols = readings_columns(conn)?;
    if !cols.iter().any(|c| c == "npk_pct") {
        conn.execute(
            "ALTER TABLE readings ADD COLUMN npk_pct REAL NOT NULL DEFAULT 0.0",
            [],
        )
        .map_err(db)?;
    }
    if !cols.iter().any(|c| c == "npk_category") {
        conn.execute(
            "ALTER TABLE readings ADD COLUMN npk_category TEXT NOT NULL DEFAULT 'ideal'",
            [],
        )
        .map_err(db)?;
    }
    Ok(())
}

/// Penyimpanan M3 di database SQLite (satu berkas). Data tetap ada setelah server restart.
pub struct SqlitePlatform {
    conn: Mutex<Connection>,
}

impl SqlitePlatform {
    /// Membuka (atau membuat) berkas database di `path`, lalu menyiapkan tabelnya.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::from_connection(Connection::open(path).map_err(db)?)
    }

    /// Database sementara di RAM, khusus untuk tes dan demo.
    pub fn open_in_memory() -> Result<Self> {
        Self::from_connection(Connection::open_in_memory().map_err(db)?)
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch(SCHEMA).map_err(db)?;
        migrate_readings_table(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| poisoned())
    }

    fn readings_where(&self, sql: &str, args: &[&dyn ToSql]) -> Result<Vec<SoilReading>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(sql).map_err(db)?;
        let rows = stmt.query_map(args, reading_from_row).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Simpan satu pembacaan setelah divalidasi. `Ok(false)` berarti duplikat (device + waktu sama).
    pub fn ingest_checked(&self, reading: SoilReading) -> Result<bool> {
        validate_reading(&reading)?;
        validate_integrity(&reading, Utc::now())?;
        let conn = self.lock()?;
        let changed = conn
            .execute(
                "INSERT OR IGNORE INTO readings
                 (device_id, plot_id, ts_ms, moisture, temperature, ph, ec, quality, npk_pct, npk_category)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    reading.device_id.to_string(),
                    reading.plot_id.to_string(),
                    reading.ts.timestamp_millis(),
                    f64::from(reading.moisture_pct),
                    f64::from(reading.temperature_c),
                    f64::from(reading.ph),
                    f64::from(reading.ec_ms_cm),
                    quality_text(reading.quality),
                    f64::from(reading.npk_pct),
                    nutrient_text(reading.npk_category),
                ],
            )
            .map_err(db)?;
        Ok(changed == 1)
    }
}

impl SqlitePlatform {
    pub fn register_plot(&self, meta: PlotMeta) -> Result<()> {
        self.lock()?
            .execute(
                "INSERT OR REPLACE INTO plots (plot_id, name, latitude, longitude, area_ha, plant)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    meta.plot_id.to_string(),
                    meta.name,
                    meta.latitude,
                    meta.longitude,
                    meta.area_ha,
                    meta.plant,
                ],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn list_plots(&self) -> Result<Vec<PlotMeta>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT plot_id, name, latitude, longitude, area_ha, plant
                 FROM plots ORDER BY name",
            )
            .map_err(db)?;
        let rows = stmt.query_map([], plot_from_row).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    /// Cari petak lewat id teks dari M2.
    pub fn plot_by_alias(&self, external_id: &str) -> Result<Option<PlotId>> {
        let conn = self.lock()?;
        let text: Option<String> = conn
            .query_row(
                "SELECT plot_id FROM plot_aliases WHERE external_id = ?1",
                params![external_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db)?;
        text.map(|t| {
            uuid::Uuid::parse_str(&t)
                .map(PlotId)
                .map_err(|_| ContractError::Storage("plot_id rusak".into()))
        })
        .transpose()
    }

    /// Catat bahwa id teks dari M2 mengacu ke petak ini.
    pub fn register_plot_alias(&self, external_id: &str, plot_id: &PlotId) -> Result<()> {
        self.lock()?
            .execute(
                "INSERT OR REPLACE INTO plot_aliases (external_id, plot_id) VALUES (?1, ?2)",
                params![external_id, plot_id.to_string()],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn register_device(&self, meta: DeviceMeta) -> Result<()> {
        self.lock()?
            .execute(
                &format!(
                    "INSERT INTO devices ({DEVICE_COLUMNS})
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(device_id) DO UPDATE SET
                        external_id = excluded.external_id,
                        name = excluded.name,
                        region = excluded.region,
                        latitude = excluded.latitude,
                        longitude = excluded.longitude,
                        plot_id = excluded.plot_id,
                        plant = excluded.plant"
                ),
                params![
                    meta.device_id.to_string(),
                    meta.external_id,
                    meta.name,
                    meta.region,
                    meta.latitude,
                    meta.longitude,
                    meta.plot_id.map(|p| p.to_string()),
                    meta.plant,
                ],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(f, _)
                    if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    ContractError::Validation("id eksternal perangkat sudah dipakai".into())
                }
                other => db(other),
            })?;
        Ok(())
    }

    pub fn list_devices(&self) -> Result<Vec<DeviceMeta>> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {DEVICE_COLUMNS} FROM devices ORDER BY name, device_id"
            ))
            .map_err(db)?;
        let rows = stmt.query_map([], device_from_row).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    pub fn device(&self, device_id: &DeviceId) -> Result<Option<DeviceMeta>> {
        let conn = self.lock()?;
        conn.query_row(
            &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE device_id = ?1"),
            params![device_id.to_string()],
            device_from_row,
        )
        .optional()
        .map_err(db)
    }

    pub fn device_by_external(&self, external_id: &str) -> Result<Option<DeviceMeta>> {
        let conn = self.lock()?;
        conn.query_row(
            &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE external_id = ?1"),
            params![external_id],
            device_from_row,
        )
        .optional()
        .map_err(db)
    }

    /// Pembacaan satu perangkat dalam rentang waktu, urut dari terlama.
    pub fn window_for_device(
        &self,
        device_id: &DeviceId,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<SoilReading>> {
        let device = device_id.to_string();
        let (from_ms, to_ms) = (from.timestamp_millis(), to.timestamp_millis());
        self.readings_where(
            &format!(
                "SELECT {READING_COLUMNS} FROM readings
                 WHERE device_id = ?1 AND ts_ms BETWEEN ?2 AND ?3
                 ORDER BY ts_ms ASC"
            ),
            &[&device, &from_ms, &to_ms],
        )
    }

    /// Pembacaan terbaru satu perangkat (termasuk yang berstatus Bad).
    pub fn latest_for_device(&self, device_id: &DeviceId) -> Result<Option<SoilReading>> {
        let device = device_id.to_string();
        let rows = self.readings_where(
            &format!(
                "SELECT {READING_COLUMNS} FROM readings
                 WHERE device_id = ?1 ORDER BY ts_ms DESC LIMIT 1"
            ),
            &[&device],
        )?;
        Ok(rows.into_iter().next())
    }

    /// Pembacaan terbaru satu perangkat yang layak pakai (bukan Bad atau Calibrating).
    pub fn latest_usable_for_device(&self, device_id: &DeviceId) -> Result<Option<SoilReading>> {
        let device = device_id.to_string();
        let rows = self.readings_where(
            &format!(
                "SELECT {READING_COLUMNS} FROM readings
                 WHERE device_id = ?1 AND quality IN ('good', 'suspect')
                 ORDER BY ts_ms DESC LIMIT 1"
            ),
            &[&device],
        )?;
        Ok(rows.into_iter().next())
    }

    pub fn latest_usable(&self, plot_id: &PlotId) -> Result<Option<SoilReading>> {
        let plot = plot_id.to_string();
        let rows = self.readings_where(
            &format!(
                "SELECT {READING_COLUMNS} FROM readings
                 WHERE plot_id = ?1 AND quality IN ('good', 'suspect')
                 ORDER BY ts_ms DESC LIMIT 1"
            ),
            &[&plot],
        )?;
        Ok(rows.into_iter().next())
    }

    fn alerts_where(&self, sql: &str, args: &[&dyn ToSql]) -> Result<Vec<Alert>> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(sql).map_err(db)?;
        let rows = stmt.query_map(args, alert_from_row).map_err(db)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db)
    }

    pub fn all_alerts(&self) -> Result<Vec<Alert>> {
        self.alerts_where(
            "SELECT plot_id, ts_ms, level, message, provenance FROM alerts ORDER BY id",
            &[],
        )
    }

    pub fn alerts_for(&self, plot_id: &PlotId) -> Result<Vec<Alert>> {
        let plot = plot_id.to_string();
        self.alerts_where(
            "SELECT plot_id, ts_ms, level, message, provenance FROM alerts
             WHERE plot_id = ?1 ORDER BY id",
            &[&plot],
        )
    }
}

#[async_trait]
impl ReadingSink for SqlitePlatform {
    async fn ingest(&self, reading: SoilReading) -> Result<()> {
        self.ingest_checked(reading)?;
        Ok(())
    }
}

#[async_trait]
impl ReadingSource for SqlitePlatform {
    async fn window(
        &self,
        plot_id: &PlotId,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<ReadingWindow> {
        let plot = plot_id.to_string();
        let (from_ms, to_ms) = (from.timestamp_millis(), to.timestamp_millis());
        let readings = self.readings_where(
            &format!(
                "SELECT {READING_COLUMNS} FROM readings
                 WHERE plot_id = ?1 AND ts_ms BETWEEN ?2 AND ?3
                 ORDER BY ts_ms ASC, device_id ASC"
            ),
            &[&plot, &from_ms, &to_ms],
        )?;
        Ok(ReadingWindow {
            plot_id: *plot_id,
            from,
            to,
            readings,
        })
    }

    async fn latest(&self, plot_id: &PlotId) -> Result<Option<SoilReading>> {
        let plot = plot_id.to_string();
        let rows = self.readings_where(
            &format!(
                "SELECT {READING_COLUMNS} FROM readings
                 WHERE plot_id = ?1 ORDER BY ts_ms DESC LIMIT 1"
            ),
            &[&plot],
        )?;
        Ok(rows.into_iter().next())
    }
}

#[async_trait]
impl AlertSink for SqlitePlatform {
    async fn raise(&self, alert: Alert) -> Result<()> {
        let message = alert.message.trim();
        if message.is_empty() {
            return Err(ContractError::Validation("pesan peringatan kosong".into()));
        }
        if message.chars().count() > MAX_ALERT_MESSAGE_CHARS {
            return Err(ContractError::Validation(format!(
                "pesan peringatan lebih dari {MAX_ALERT_MESSAGE_CHARS} karakter"
            )));
        }
        let provenance = serde_json::to_string(&alert.provenance)
            .map_err(|e| ContractError::Internal(e.to_string()))?;
        self.lock()?
            .execute(
                "INSERT INTO alerts (plot_id, ts_ms, level, message, provenance)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    alert.plot_id.to_string(),
                    alert.ts.timestamp_millis(),
                    level_text(alert.level),
                    alert.message,
                    provenance,
                ],
            )
            .map_err(db)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/store.rs"]
mod tests;
