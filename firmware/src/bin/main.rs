#![no_std]
#![no_main]
#![deny(
    clippy::mem_forget,
    reason = "mem::forget is generally not safe to do with esp_hal types, especially those \
    holding buffers for the duration of a data transfer."
)]
#![deny(clippy::large_stack_frames)]

use esp_backtrace as _;
use esp_hal::analog::adc::{Adc, AdcConfig, Attenuation};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::main;
use esp_hal::time::{Duration, Instant};
use esp_hal::uart::{Config as UartConfig, Uart};

use esp32_firmware::config::{
    DMS_COOLDOWN_MS, DMS_MEASURE_MS, DS18B20_TRIGGER_AT_MS, NPK_BAUDRATE, TDS_SAMPLE_INTERVAL_MS,
};
use esp32_firmware::protocol::{Snapshot, emit_progress, emit_snapshot};
use esp32_firmware::sensors::{
    temperature::Ds18b20Sensor, moisture::MoistureSensor, npk::NpkSensor, ph_dms::PhDmsSensor,
    tds_ec::TdsEcSensor,
};

esp_bootloader_esp_idf::esp_app_desc!();

enum CyclePhase {
    Measuring {
        started_at: Instant,
        last_progress_s: u32,
        last_tds_sample: Instant,
        ds18b20_triggered: bool,
    },
    Cooldown {
        started_at: Instant,
    },
}

#[allow(
    clippy::large_stack_frames,
    reason = "it's not unusual to allocate larger buffers etc. in main"
)]
#[main]
fn main() -> ! {
    // 80 MHz (default): cukup cepat untuk semua sensor, lebih hemat daya ~30-40 mA saat colok OTG HP
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::default());
    let peripherals = esp_hal::init(config);

    // --- 1. Inisialisasi ADC1 bersama (D34 Moisture, D35 pH, D32 TDS/EC) ---
    let mut adc1_config = AdcConfig::new();
    let moisture_pin = adc1_config.enable_pin(peripherals.GPIO34, Attenuation::_11dB);
    let ph_pin = adc1_config.enable_pin(peripherals.GPIO35, Attenuation::_11dB);
    let tds_pin = adc1_config.enable_pin(peripherals.GPIO32, Attenuation::_11dB);
    let mut adc1 = Adc::new(peripherals.ADC1, adc1_config);

    // --- 2. Inisialisasi seluruh modul sensor ---
    let mut moisture = MoistureSensor::new(moisture_pin);
    let mut ds18b20 = Ds18b20Sensor::new(peripherals.GPIO4);

    let uart2 = Uart::new(
        peripherals.UART2,
        UartConfig::default().with_baudrate(NPK_BAUDRATE),
    )
    .unwrap()
    .with_rx(peripherals.GPIO16)
    .with_tx(peripherals.GPIO17);
    let mut npk = NpkSensor::new(uart2);

    let dms_out = Output::new(peripherals.GPIO13, Level::High, OutputConfig::default());
    let led_out = Output::new(peripherals.GPIO2, Level::Low, OutputConfig::default());
    let mut ph_dms = PhDmsSensor::new(ph_pin, dms_out, led_out);

    let mut tds_ec = TdsEcSensor::new(tds_pin);

    // --- 3. Mulai siklus Auto-Snapshot #1 ---
    let total_s = (DMS_MEASURE_MS / 1_000) as u32;
    let mut cycle: u32 = 1;

    ph_dms.start_measurement();
    tds_ec.reset_samples();
    emit_progress(cycle, 0, total_s);

    let now = Instant::now();
    let mut phase = CyclePhase::Measuring {
        started_at: now,
        last_progress_s: 0,
        last_tds_sample: now,
        ds18b20_triggered: false,
    };

    loop {
        // Selalu kuras UART2 di tiap iterasi agar paket NPK *x,y# tidak pernah drop
        npk.poll();

        match &mut phase {
            CyclePhase::Measuring {
                started_at,
                last_progress_s,
                last_tds_sample,
                ds18b20_triggered,
            } => {
                let elapsed = started_at.elapsed();

                // Kumpulkan sampel TDS non-blocking tiap 100ms (ring buffer 30 sampel terbaru)
                if last_tds_sample.elapsed() >= Duration::from_millis(TDS_SAMPLE_INTERVAL_MS) {
                    tds_ec.sample_once(&mut adc1);
                    *last_tds_sample = Instant::now();
                }

                // Picu konversi suhu DS18B20 pada detik ke-8,5 agar siap dibaca tepat di detik ke-10
                if !*ds18b20_triggered && elapsed >= Duration::from_millis(DS18B20_TRIGGER_AT_MS) {
                    ds18b20.start_conversion();
                    *ds18b20_triggered = true;
                }

                // Kirim status progress ke HP Android setiap detik (1..9)
                let elapsed_s = (elapsed.as_millis() / 1_000) as u32;
                if elapsed_s > *last_progress_s && elapsed_s < total_s {
                    *last_progress_s = elapsed_s;
                    emit_progress(cycle, elapsed_s, total_s);
                }

                // Detik ke-10: kunci semua 5 sensor serentak dalam 1 paket JSON snapshot
                if elapsed >= Duration::from_millis(DMS_MEASURE_MS) {
                    let ph_reading = ph_dms.read_and_stop(&mut adc1);
                    let temp_reading = ds18b20.read_temperature();
                    let moisture_reading = moisture.read(&mut adc1);
                    let tds_reading = tds_ec.compute(&mut adc1, temp_reading.map(|t| t.celsius));
                    npk.poll();
                    let npk_reading = npk.latest_fresh();

                    let snap = Snapshot {
                        cycle,
                        moisture: moisture_reading,
                        temperature: temp_reading,
                        npk: npk_reading,
                        ph: ph_reading,
                        tds_ec: tds_reading,
                    };
                    emit_snapshot(&snap);

                    phase = CyclePhase::Cooldown {
                        started_at: Instant::now(),
                    };
                }
            }
            CyclePhase::Cooldown { started_at } => {
                if started_at.elapsed() >= Duration::from_millis(DMS_COOLDOWN_MS) {
                    cycle = cycle.wrapping_add(1);
                    ph_dms.start_measurement();
                    tds_ec.reset_samples();
                    emit_progress(cycle, 0, total_s);

                    let next_now = Instant::now();
                    phase = CyclePhase::Measuring {
                        started_at: next_now,
                        last_progress_s: 0,
                        last_tds_sample: next_now,
                        ds18b20_triggered: false,
                    };
                }
            }
        }
    }
}