use esp_hal::Blocking;
use esp_hal::analog::adc::{Adc, AdcPin};
use esp_hal::peripherals::{ADC1, GPIO32};

use crate::config::{ADC_VREF, TDS_DEFAULT_TEMP_C, TDS_K_VALUE, TDS_SAMPLE_COUNT};

#[derive(Clone, Copy)]
pub struct TdsEcReading {
    pub raw_12bit: u16,
    pub voltage: f32,
    pub ec_us_cm: f32,
    pub tds_ppm: f32,
    pub temp_compensated: bool,
}

pub struct TdsEcSensor<'d> {
    pin: AdcPin<GPIO32<'d>, ADC1<'d>>,
    samples: [u16; TDS_SAMPLE_COUNT],
    write_idx: usize,
    count: usize,
}

impl<'d> TdsEcSensor<'d> {
    pub fn new(pin: AdcPin<GPIO32<'d>, ADC1<'d>>) -> Self {
        Self {
            pin,
            samples: [0; TDS_SAMPLE_COUNT],
            write_idx: 0,
            count: 0,
        }
    }

    pub fn reset_samples(&mut self) {
        self.write_idx = 0;
        self.count = 0;
    }

    /// Ambil 1 sampel ADC (dipanggil rutin tiap ~100ms selama fase pengukuran)
    pub fn sample_once(&mut self, adc: &mut Adc<'d, ADC1<'d>, Blocking>) {
        let val = loop {
            if let Ok(v) = adc.read_oneshot(&mut self.pin) {
                break v;
            }
        };
        self.samples[self.write_idx] = val;
        self.write_idx = (self.write_idx + 1) % TDS_SAMPLE_COUNT;
        if self.count < TDS_SAMPLE_COUNT {
            self.count += 1;
        }
    }

    pub fn compute(
        &mut self,
        adc: &mut Adc<'d, ADC1<'d>, Blocking>,
        temp_c: Option<f32>,
    ) -> TdsEcReading {
        if self.count == 0 {
            self.sample_once(adc);
        }

        let mut buf = [0u16; TDS_SAMPLE_COUNT];
        let n = self.count;
        buf[..n].copy_from_slice(&self.samples[..n]);
        let raw_median = Self::median(&mut buf[..n]);

        let voltage = (raw_median as f32) * (ADC_VREF / 4095.0);
        let (effective_temp, temp_compensated) = match temp_c {
            Some(t) => (t, true),
            None => (TDS_DEFAULT_TEMP_C, false),
        };

        let comp_coeff = 1.0 + 0.02 * (effective_temp - 25.0);
        let comp_v = voltage / comp_coeff;

        let ec_us_cm = if raw_median == 0 {
            0.0
        } else {
            let ec = (133.42 * comp_v * comp_v * comp_v
                - 255.86 * comp_v * comp_v
                + 857.39 * comp_v)
                * TDS_K_VALUE;
            if ec > 0.0 { ec } else { 0.0 }
        };

        TdsEcReading {
            raw_12bit: raw_median,
            voltage,
            ec_us_cm,
            tds_ppm: ec_us_cm * 0.5,
            temp_compensated,
        }
    }

    fn median(samples: &mut [u16]) -> u16 {
        samples.sort_unstable();
        let mid = samples.len() / 2;
        if samples.len() % 2 == 1 {
            samples[mid]
        } else {
            ((samples[mid - 1] as u32 + samples[mid] as u32) / 2) as u16
        }
    }
}