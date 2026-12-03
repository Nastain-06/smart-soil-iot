use esp_println::{print, println};

use crate::sensors::{
    temperature::TemperatureReading, moisture::MoistureReading, npk::NpkReading, ph_dms::PhReading,
    tds_ec::TdsEcReading,
};

pub struct Snapshot {
    pub cycle: u32,
    pub moisture: MoistureReading,
    pub temperature: Option<TemperatureReading>,
    pub npk: Option<NpkReading>,
    pub ph: PhReading,
    pub tds_ec: TdsEcReading,
}

pub fn emit_progress(cycle: u32, elapsed_s: u32, total_s: u32) {
    println!(
        "{{\"type\":\"progress\",\"cycle\":{},\"elapsed_s\":{},\"total_s\":{}}}",
        cycle, elapsed_s, total_s
    );
}

pub fn emit_snapshot(snap: &Snapshot) {
    print!(
        "{{\"type\":\"snapshot\",\"cycle\":{},\"soil_moisture\":{{\"status\":\"ok\",\"raw\":{},\"pct\":{:.1}}},",
        snap.cycle, snap.moisture.raw, snap.moisture.pct
    );

    match snap.temperature {
        Some(t) => print!("\"temperature\":{{\"status\":\"ok\",\"c\":{:.2}}},", t.celsius),
        None => print!("\"temperature\":{{\"status\":\"error\",\"c\":null}},"),
    }

    match snap.npk {
        Some(n) => print!(
            "\"npk\":{{\"status\":\"ok\",\"category_code\":{},\"category\":\"{}\",\"value\":{:.2},\"index\":{:.2}}},",
            n.code, n.category, n.value, n.continuous_index
        ),
        None => print!(
            "\"npk\":{{\"status\":\"timeout\",\"category_code\":null,\"category\":null,\"value\":null,\"index\":null}},"
        ),
    }

    match snap.ph.value {
        Some(v) => print!(
            "\"ph\":{{\"status\":\"ok\",\"raw_12bit\":{},\"adc_10bit\":{},\"value\":{:.1}}},",
            snap.ph.raw_12bit, snap.ph.adc_10bit, v
        ),
        None => print!(
            "\"ph\":{{\"status\":\"out_of_range\",\"raw_12bit\":{},\"adc_10bit\":{},\"value\":null}},",
            snap.ph.raw_12bit, snap.ph.adc_10bit
        ),
    }

    println!(
        "\"tds_ec\":{{\"status\":\"ok\",\"raw_12bit\":{},\"voltage\":{:.3},\"ec_us_cm\":{:.1},\"tds_ppm\":{:.1},\"temp_compensated\":{}}}}}",
        snap.tds_ec.raw_12bit,
        snap.tds_ec.voltage,
        snap.tds_ec.ec_us_cm,
        snap.tds_ec.tds_ppm,
        snap.tds_ec.temp_compensated
    );
}