//! Regresi tren deret waktu multi-parameter untuk analitik tanah.

use chrono::{DateTime, Utc};
use soil_contracts::{Confidence, Parameter, ReadingWindow, Trend, TrendDirection};

/// Menghitung kemiringan regresi linear sederhana (satuan per jam) pada deret `(waktu, nilai)`.
///
/// Mengembalikan `None` jika jumlah titik kurang dari dua, semua timestamp
/// identik, atau ada nilai non-finite. Input tidak diubah atau diurutkan.
fn linear_regression_slope(points: &[(DateTime<Utc>, f64)]) -> Option<f64> {
    if points.len() < 2 || points.iter().any(|(_, value)| !value.is_finite()) {
        return None;
    }

    let start = points[0].0;
    let elapsed_hours: Vec<f64> = points
        .iter()
        .map(|(timestamp, _)| {
            timestamp.signed_duration_since(start).num_milliseconds() as f64 / 3_600_000.0
        })
        .collect();
    let n = points.len() as f64;
    let mean_x = elapsed_hours.iter().fold(0.0, |acc, x| acc + x) / n;
    let mean_y = points.iter().fold(0.0, |acc, (_, value)| acc + value) / n;
    let sum_squared_x = elapsed_hours
        .iter()
        .fold(0.0, |acc, x| acc + (x - mean_x).powi(2));

    if sum_squared_x == 0.0 || !sum_squared_x.is_finite() {
        return None;
    }

    let covariance = elapsed_hours
        .iter()
        .zip(points.iter())
        .fold(0.0, |acc, (x, (_, value))| {
            acc + (x - mean_x) * (value - mean_y)
        });

    let slope = covariance / sum_squared_x;
    slope.is_finite().then_some(slope)
}

/// Menghitung kemiringan regresi linear kelembapan terhadap waktu.
///
/// Hasil dinyatakan dalam persentase kelembapan per jam (`%/jam`). Nilai
/// negatif menunjukkan pengeringan, sedangkan nilai positif menunjukkan
/// peningkatan kelembapan. Titik harus diberikan dalam urutan waktu dan tidak
/// diurutkan atau dimutasi oleh fungsi.
///
/// Mengembalikan `None` jika jumlah titik kurang dari dua, semua timestamp
/// identik, atau ada nilai waktu/kelembapan non-finite.
pub fn drying_rate_regression(points: &[(DateTime<Utc>, f64)]) -> Option<f64> {
    linear_regression_slope(points)
}

/// Menghitung kemiringan regresi linear sederhana (satuan per jam) untuk data `f32`.
///
/// Mengembalikan `None` jika jumlah titik kurang dari dua, seluruh timestamp
/// identik, atau terdapat nilai non-finite.
pub fn slope_per_hour(points: &[(DateTime<Utc>, f32)]) -> Option<f32> {
    if points.len() < 2 || points.iter().any(|(_, y)| !y.is_finite()) {
        return None;
    }
    let points_f64: Vec<(DateTime<Utc>, f64)> =
        points.iter().map(|&(ts, y)| (ts, f64::from(y))).collect();
    let slope = linear_regression_slope(&points_f64)? as f32;
    slope.is_finite().then_some(slope)
}

/// Ambang sensitivitas perubahan per jam untuk mengklasifikasikan arah tren
/// pada masing-masing parameter tanah.
pub fn trend_threshold(param: Parameter) -> f32 {
    match param {
        Parameter::Moisture | Parameter::Temperature | Parameter::Npk => 0.5,
        Parameter::Ph | Parameter::Ec => 0.05,
    }
}

/// Evaluasi tren per jam untuk parameter tertentu (kelembapan, pH, EC, atau suhu).
///
/// Menghitung kemiringan regresi linear per jam dan mengklasifikasikan arahnya
/// menjadi `Rising`, `Falling`, atau `Stable` berdasarkan ambang sensitivitas
/// parameter yang bersangkutan.
pub fn evaluate_trend(
    param: Parameter,
    points: &[(DateTime<Utc>, f32)],
    confidence: Confidence,
) -> Option<Trend> {
    let slope = slope_per_hour(points)?;
    let threshold = trend_threshold(param);
    let direction = if slope > threshold {
        TrendDirection::Rising
    } else if slope < -threshold {
        TrendDirection::Falling
    } else {
        TrendDirection::Stable
    };

    Some(Trend {
        parameter: param,
        direction,
        slope_per_hour: slope,
        confidence,
    })
}

/// Mengevaluasi tren per jam untuk beberapa parameter sekaligus dari satu `ReadingWindow`.
///
/// Parameter dengan data tidak cukup atau tidak valid dilewati tanpa menyebabkan panic.
pub fn evaluate_multi_parameter_trends(
    window: &ReadingWindow,
    parameters: &[Parameter],
    confidence: Confidence,
) -> Vec<Trend> {
    parameters
        .iter()
        .filter_map(|&param| {
            let series = window.series(param);
            evaluate_trend(param, &series, confidence)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};
    use soil_contracts::{DeviceId, PlotId, QualityFlag, SoilReading};

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap()
    }

    fn approx_eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn evaluate_trend_moisture_rising_falling_and_stable() {
        let start = t0();
        let conf = Confidence::new(0.8);

        let falling = [
            (start, 60.0),
            (start + Duration::hours(1), 58.0),
            (start + Duration::hours(2), 56.0),
        ];
        let t_fall = evaluate_trend(Parameter::Moisture, &falling, conf).unwrap();
        assert_eq!(t_fall.parameter, Parameter::Moisture);
        assert_eq!(t_fall.direction, TrendDirection::Falling);
        assert!(approx_eq(t_fall.slope_per_hour, -2.0));

        let rising = [
            (start, 50.0),
            (start + Duration::hours(1), 51.5),
            (start + Duration::hours(2), 53.0),
        ];
        let t_rise = evaluate_trend(Parameter::Moisture, &rising, conf).unwrap();
        assert_eq!(t_rise.direction, TrendDirection::Rising);
        assert!(approx_eq(t_rise.slope_per_hour, 1.5));

        let stable = [
            (start, 60.0),
            (start + Duration::hours(1), 60.2),
            (start + Duration::hours(2), 60.4),
        ];
        let t_stable = evaluate_trend(Parameter::Moisture, &stable, conf).unwrap();
        assert_eq!(t_stable.direction, TrendDirection::Stable);
        assert!(approx_eq(t_stable.slope_per_hour, 0.2));
    }

    #[test]
    fn evaluate_trend_ph_detects_acidification_alkalization_and_stability() {
        let start = t0();
        let conf = Confidence::new(0.9);

        // Penurunan pH -0.20 per jam -> Falling (ambang 0.05)
        let acidifying = [
            (start, 4.8),
            (start + Duration::minutes(30), 4.7),
            (start + Duration::hours(1), 4.6),
        ];
        let t_fall = evaluate_trend(Parameter::Ph, &acidifying, conf).unwrap();
        assert_eq!(t_fall.parameter, Parameter::Ph);
        assert_eq!(t_fall.direction, TrendDirection::Falling);
        assert!(approx_eq(t_fall.slope_per_hour, -0.2));

        // Kenaikan pH +0.15 per jam -> Rising
        let rising = [
            (start, 4.0),
            (start + Duration::hours(1), 4.15),
            (start + Duration::hours(2), 4.30),
        ];
        let t_rise = evaluate_trend(Parameter::Ph, &rising, conf).unwrap();
        assert_eq!(t_rise.direction, TrendDirection::Rising);
        assert!(approx_eq(t_rise.slope_per_hour, 0.15));

        // Perubahan kecil +0.02 per jam (< 0.05) -> Stable
        let stable = [
            (start, 4.5),
            (start + Duration::hours(1), 4.52),
            (start + Duration::hours(2), 4.54),
        ];
        let t_stable = evaluate_trend(Parameter::Ph, &stable, conf).unwrap();
        assert_eq!(t_stable.direction, TrendDirection::Stable);
        assert!(approx_eq(t_stable.slope_per_hour, 0.02));
    }

    #[test]
    fn evaluate_trend_ec_detects_salinity_rise_drop_and_stability() {
        let start = t0();
        let conf = Confidence::new(0.9);

        // Kenaikan EC +0.30 mS/cm per jam -> Rising (ambang 0.05)
        let rising = [
            (start, 0.50),
            (start + Duration::minutes(30), 0.65),
            (start + Duration::hours(1), 0.80),
        ];
        let t_rise = evaluate_trend(Parameter::Ec, &rising, conf).unwrap();
        assert_eq!(t_rise.parameter, Parameter::Ec);
        assert_eq!(t_rise.direction, TrendDirection::Rising);
        assert!(approx_eq(t_rise.slope_per_hour, 0.30));

        // Penurunan EC -0.10 mS/cm per jam -> Falling
        let falling = [
            (start, 1.20),
            (start + Duration::hours(1), 1.10),
            (start + Duration::hours(2), 1.00),
        ];
        let t_fall = evaluate_trend(Parameter::Ec, &falling, conf).unwrap();
        assert_eq!(t_fall.direction, TrendDirection::Falling);
        assert!(approx_eq(t_fall.slope_per_hour, -0.10));

        // Perubahan kecil -0.02 mS/cm per jam -> Stable
        let stable = [
            (start, 0.60),
            (start + Duration::hours(1), 0.58),
            (start + Duration::hours(2), 0.56),
        ];
        let t_stable = evaluate_trend(Parameter::Ec, &stable, conf).unwrap();
        assert_eq!(t_stable.direction, TrendDirection::Stable);
        assert!(approx_eq(t_stable.slope_per_hour, -0.02));
    }

    #[test]
    fn evaluate_trend_rejects_invalid_or_insufficient_series() {
        let start = t0();
        let conf = Confidence::new(1.0);

        assert_eq!(evaluate_trend(Parameter::Ph, &[], conf), None);
        assert_eq!(evaluate_trend(Parameter::Ec, &[(start, 0.5)], conf), None);
        assert_eq!(
            evaluate_trend(Parameter::Ph, &[(start, 4.0), (start, 4.5)], conf),
            None
        );
        assert_eq!(
            evaluate_trend(
                Parameter::Ec,
                &[(start, f32::NAN), (start + Duration::hours(1), 1.0)],
                conf
            ),
            None
        );
        assert_eq!(
            evaluate_trend(
                Parameter::Ph,
                &[(start, 4.0), (start + Duration::hours(1), f32::INFINITY)],
                conf
            ),
            None
        );
    }

    #[test]
    fn evaluate_multi_parameter_trends_computes_moisture_ph_and_ec_together() {
        let start = t0();
        let (dev, plot) = (DeviceId::new(), PlotId::new());
        // 7 sampel tiap 10 menit (total 1 jam):
        // - moisture turun 6.0 %/jam (Falling)
        // - pH turun 0.30 unit/jam (Falling)
        // - EC naik 0.60 mS/cm/jam (Rising)
        // - suhu konstan 0.0 C/jam (Stable)
        let readings = (0..=6)
            .map(|i| {
                let frac = i as f32 / 6.0;
                SoilReading {
                    device_id: dev,
                    plot_id: plot,
                    ts: start + Duration::minutes(10 * i),
                    moisture_pct: 60.0 - 6.0 * frac,
                    temperature_c: 27.0,
                    npk_pct: 50.0,
                    npk_category: soil_contracts::reading::NutrientCategory::Ideal,
                    ph: 4.5 - 0.30 * frac,
                    ec_ms_cm: 0.5 + 0.60 * frac,
                    quality: QualityFlag::Good,
                }
            })
            .collect();
        let window = ReadingWindow {
            plot_id: plot,
            from: start,
            to: start + Duration::hours(1),
            readings,
        };

        let params = [
            Parameter::Moisture,
            Parameter::Ph,
            Parameter::Ec,
            Parameter::Temperature,
        ];
        let trends = evaluate_multi_parameter_trends(&window, &params, Confidence::new(0.8));
        assert_eq!(trends.len(), 4);

        let by_param = |p: Parameter| {
            trends
                .iter()
                .find(|t| t.parameter == p)
                .expect("tren harus ada")
        };

        assert_eq!(
            by_param(Parameter::Moisture).direction,
            TrendDirection::Falling
        );
        assert!(approx_eq(
            by_param(Parameter::Moisture).slope_per_hour,
            -6.0
        ));

        assert_eq!(by_param(Parameter::Ph).direction, TrendDirection::Falling);
        assert!(approx_eq(by_param(Parameter::Ph).slope_per_hour, -0.30));

        assert_eq!(by_param(Parameter::Ec).direction, TrendDirection::Rising);
        assert!(approx_eq(by_param(Parameter::Ec).slope_per_hour, 0.60));

        assert_eq!(
            by_param(Parameter::Temperature).direction,
            TrendDirection::Stable
        );
        assert!(approx_eq(
            by_param(Parameter::Temperature).slope_per_hour,
            0.0
        ));
    }
}
