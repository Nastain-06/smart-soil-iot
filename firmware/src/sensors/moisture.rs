use esp_hal::Blocking;
use esp_hal::analog::adc::{Adc, AdcPin};
use esp_hal::peripherals::{ADC1, GPIO34};

use crate::config::{ADC_AVG_SAMPLES, MOISTURE_DRY_RAW, MOISTURE_WET_RAW};
use crate::sensors::delay_ms;

#[derive(Clone, Copy)]
pub struct MoistureReading {
    pub raw: u16,
    pub pct: f32,
}

pub struct MoistureSensor<'d> {
    pin: AdcPin<GPIO34<'d>, ADC1<'d>>,
}

impl<'d> MoistureSensor<'d> {
    pub fn new(pin: AdcPin<GPIO34<'d>, ADC1<'d>>) -> Self {
        Self { pin }
    }

    pub fn read(&mut self, adc: &mut Adc<'d, ADC1<'d>, Blocking>) -> MoistureReading {
        let mut sum: u32 = 0;
        for _ in 0..ADC_AVG_SAMPLES {
            let sample = loop {
                if let Ok(v) = adc.read_oneshot(&mut self.pin) {
                    break v;
                }
            };
            sum += sample as u32;
            delay_ms(2);
        }

        let raw = (sum / ADC_AVG_SAMPLES as u32) as u16;
        let span = (MOISTURE_DRY_RAW as f32) - (MOISTURE_WET_RAW as f32);
        let pct = if span.abs() > f32::EPSILON {
            (((MOISTURE_DRY_RAW as f32) - (raw as f32)) / span * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };

        MoistureReading { raw, pct }
    }
}