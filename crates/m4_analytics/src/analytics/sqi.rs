//! Indeks Kualitas Tanah (Soil Quality Index - SQI) berbasis komputasi fungsional murni.
//!
//! Menghitung skor komposit 0–100 dari tiga parameter utama tanah (kelembapan, pH, dan EC)
//! beserta klasifikasi mutunya (`Excellent`, `Good`, `Moderate`, `Critical`).
//! Seluruh fungsi bersifat deterministik, tanpa mutasi input, dan tanpa efek samping.

use crate::error::{Result, SoilError};

/// Klasifikasi mutu kualitas tanah berdasarkan skor komposit SQI (0–100).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SqiCategory {
    Critical,
    Moderate,
    Good,
    Excellent,
}

/// Rincian sub-skor masing-masing parameter pembentuk SQI (0.0–100.0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SqiSubScores {
    pub moisture_score: f64,
    pub ph_score: f64,
    pub ec_score: f64,
}

/// Hasil evaluasi Indeks Kualitas Tanah komposit (0.0–100.0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoilQualityIndex {
    pub score: f64,
    pub category: SqiCategory,
    pub sub_scores: SqiSubScores,
}

/// Bobot pembentuk skor komposit SQI. Total bobot harus sama dengan `1.0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SqiWeights {
    pub moisture: f64,
    pub ph: f64,
    pub ec: f64,
}

impl Default for SqiWeights {
    fn default() -> Self {
        Self {
            moisture: 0.40,
            ph: 0.35,
            ec: 0.25,
        }
    }
}

/// Konfigurasi rentang ideal dan bobot untuk kalkulasi SQI.
///
/// Nilai bawaan disesuaikan dengan baseline lahan gambut pada `RiskConfig`
/// (`anomaly.rs`) dan dapat diganti sesuai komoditas atau jenis tanah.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SqiConfig {
    /// Batas bawah kelembapan ideal (%).
    pub moisture_ideal_min: f64,
    /// Batas atas kelembapan ideal (%).
    pub moisture_ideal_max: f64,
    /// Deviasi kelembapan (%) di luar rentang ideal yang menurunkan skor ke 0.
    pub moisture_tolerance: f64,
    /// Batas bawah pH ideal.
    pub ph_ideal_min: f64,
    /// Batas atas pH ideal.
    pub ph_ideal_max: f64,
    /// Deviasi pH di luar rentang ideal yang menurunkan skor ke 0.
    pub ph_tolerance: f64,
    /// Batas atas EC ideal (mS/cm).
    pub ec_ideal_max: f64,
    /// Kelebihan EC (mS/cm) di atas batas ideal yang menurunkan skor ke 0.
    pub ec_tolerance: f64,
    /// Bobot komposit masing-masing parameter.
    pub weights: SqiWeights,
}

impl Default for SqiConfig {
    fn default() -> Self {
        Self {
            moisture_ideal_min: 45.0,
            moisture_ideal_max: 75.0,
            moisture_tolerance: 30.0,
            ph_ideal_min: 3.5,
            ph_ideal_max: 5.5,
            ph_tolerance: 2.0,
            ec_ideal_max: 1.0,
            ec_tolerance: 2.0,
            weights: SqiWeights::default(),
        }
    }
}

const WEIGHT_SUM_EPSILON: f64 = 1e-6;

/// Validasi rentang fisik parameter tanah (kelembapan 0–100%, pH 0–14, EC >= 0).
fn validate_inputs(moisture_pct: f64, ph: f64, ec_ms_cm: f64) -> Result<()> {
    if !moisture_pct.is_finite() || !(0.0..=100.0).contains(&moisture_pct) {
        return Err(SoilError::InvalidPhysicalRange(format!(
            "kelembapan {moisture_pct} di luar rentang 0-100%"
        )));
    }
    if !ph.is_finite() || !(0.0..=14.0).contains(&ph) {
        return Err(SoilError::InvalidPhysicalRange(format!(
            "pH {ph} di luar rentang 0-14"
        )));
    }
    if !ec_ms_cm.is_finite() || ec_ms_cm < 0.0 {
        return Err(SoilError::InvalidPhysicalRange(format!(
            "EC {ec_ms_cm} harus finite dan >= 0 mS/cm"
        )));
    }
    Ok(())
}

/// Validasi konfigurasi ambang dan bobot SQI.
fn validate_config(cfg: &SqiConfig) -> Result<()> {
    let ranges_ok = cfg.moisture_ideal_min.is_finite()
        && cfg.moisture_ideal_max.is_finite()
        && cfg.moisture_ideal_min >= 0.0
        && cfg.moisture_ideal_max <= 100.0
        && cfg.moisture_ideal_min <= cfg.moisture_ideal_max
        && cfg.ph_ideal_min.is_finite()
        && cfg.ph_ideal_max.is_finite()
        && cfg.ph_ideal_min >= 0.0
        && cfg.ph_ideal_max <= 14.0
        && cfg.ph_ideal_min <= cfg.ph_ideal_max
        && cfg.ec_ideal_max.is_finite()
        && cfg.ec_ideal_max >= 0.0;

    if !ranges_ok {
        return Err(SoilError::ComputationError(
            "rentang ideal SQI tidak valid".into(),
        ));
    }

    let tolerances_ok = cfg.moisture_tolerance.is_finite()
        && cfg.moisture_tolerance > 0.0
        && cfg.ph_tolerance.is_finite()
        && cfg.ph_tolerance > 0.0
        && cfg.ec_tolerance.is_finite()
        && cfg.ec_tolerance > 0.0;

    if !tolerances_ok {
        return Err(SoilError::ComputationError(
            "toleransi deviasi SQI harus finite dan > 0".into(),
        ));
    }

    let weights = [cfg.weights.moisture, cfg.weights.ph, cfg.weights.ec];
    if weights.iter().any(|w| !w.is_finite() || *w < 0.0) {
        return Err(SoilError::ComputationError(
            "bobot SQI harus finite dan non-negatif".into(),
        ));
    }

    let total_weight = weights.iter().fold(0.0, |acc, w| acc + w);
    if (total_weight - 1.0).abs() > WEIGHT_SUM_EPSILON {
        return Err(SoilError::ComputationError(format!(
            "total bobot SQI harus 1.0, ditemukan {total_weight:.4}"
        )));
    }

    Ok(())
}

/// Menghitung sub-skor kelembapan tanah (0.0–100.0) berdasarkan deviasi dari rentang ideal.
pub fn calculate_moisture_subscore(moisture_pct: f64, cfg: &SqiConfig) -> f64 {
    let deviation = (cfg.moisture_ideal_min - moisture_pct)
        .max(moisture_pct - cfg.moisture_ideal_max)
        .max(0.0);
    ((1.0 - deviation / cfg.moisture_tolerance) * 100.0).clamp(0.0, 100.0)
}

/// Menghitung sub-skor pH tanah (0.0–100.0) berdasarkan deviasi dari rentang ideal.
pub fn calculate_ph_subscore(ph: f64, cfg: &SqiConfig) -> f64 {
    let deviation = (cfg.ph_ideal_min - ph)
        .max(ph - cfg.ph_ideal_max)
        .max(0.0);
    ((1.0 - deviation / cfg.ph_tolerance) * 100.0).clamp(0.0, 100.0)
}

/// Menghitung sub-skor salinitas/EC tanah (0.0–100.0) berdasarkan kelebihan di atas batas ideal.
pub fn calculate_ec_subscore(ec_ms_cm: f64, cfg: &SqiConfig) -> f64 {
    let excess = (ec_ms_cm - cfg.ec_ideal_max).max(0.0);
    ((1.0 - excess / cfg.ec_tolerance) * 100.0).clamp(0.0, 100.0)
}

/// Mengklasifikasikan skor SQI (0–100) ke dalam kategori mutu tanah.
///
/// - `80.0..=100.0` => [`SqiCategory::Excellent`]
/// - `60.0..80.0`   => [`SqiCategory::Good`]
/// - `40.0..60.0`   => [`SqiCategory::Moderate`]
/// - `< 40.0`       => [`SqiCategory::Critical`]
pub fn classify_sqi(score: f64) -> SqiCategory {
    match score {
        s if s >= 80.0 => SqiCategory::Excellent,
        s if s >= 60.0 => SqiCategory::Good,
        s if s >= 40.0 => SqiCategory::Moderate,
        _ => SqiCategory::Critical,
    }
}

/// Menghitung Indeks Kualitas Tanah (SQI 0–100) komposit menggunakan konfigurasi kustom.
pub fn calculate_sqi_with(
    moisture_pct: f64,
    ph: f64,
    ec_ms_cm: f64,
    cfg: &SqiConfig,
) -> Result<SoilQualityIndex> {
    validate_inputs(moisture_pct, ph, ec_ms_cm)?;
    validate_config(cfg)?;

    let sub_scores = SqiSubScores {
        moisture_score: calculate_moisture_subscore(moisture_pct, cfg),
        ph_score: calculate_ph_subscore(ph, cfg),
        ec_score: calculate_ec_subscore(ec_ms_cm, cfg),
    };

    let weighted_components = [
        (cfg.weights.moisture, sub_scores.moisture_score),
        (cfg.weights.ph, sub_scores.ph_score),
        (cfg.weights.ec, sub_scores.ec_score),
    ];

    let score = weighted_components
        .iter()
        .fold(0.0, |acc, (weight, sub)| acc + weight * sub)
        .clamp(0.0, 100.0);

    Ok(SoilQualityIndex {
        score,
        category: classify_sqi(score),
        sub_scores,
    })
}

/// Menghitung Indeks Kualitas Tanah (SQI 0–100) komposit dari kelembapan, pH, dan EC
/// menggunakan konfigurasi bawaan lahan gambut.
pub fn calculate_sqi(moisture_pct: f64, ph: f64, ec_ms_cm: f64) -> Result<SoilQualityIndex> {
    calculate_sqi_with(moisture_pct, ph, ec_ms_cm, &SqiConfig::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn ideal_peat_conditions_yield_perfect_excellent_sqi() {
        let sqi = calculate_sqi(60.0, 4.5, 0.5).expect("input valid");
        assert!(approx_eq(sqi.score, 100.0));
        assert_eq!(sqi.category, SqiCategory::Excellent);
        assert!(approx_eq(sqi.sub_scores.moisture_score, 100.0));
        assert!(approx_eq(sqi.sub_scores.ph_score, 100.0));
        assert!(approx_eq(sqi.sub_scores.ec_score, 100.0));
    }

    #[test]
    fn boundary_values_inside_ideal_bands_score_100() {
        let low_edge = calculate_sqi(45.0, 3.5, 0.0).expect("input valid");
        let high_edge = calculate_sqi(75.0, 5.5, 1.0).expect("input valid");
        assert!(approx_eq(low_edge.score, 100.0));
        assert!(approx_eq(high_edge.score, 100.0));
        assert_eq!(low_edge.category, SqiCategory::Excellent);
        assert_eq!(high_edge.category, SqiCategory::Excellent);
    }

    #[test]
    fn classifies_all_four_sqi_categories_accurately() {
        // Excellent: semua ideal -> 100.0
        let excellent = calculate_sqi(60.0, 4.0, 0.5).unwrap();
        assert_eq!(excellent.category, SqiCategory::Excellent);

        // Good: kelembapan 30% (sub=50), pH 3.0 (sub=75), EC 0.5 (sub=100)
        // score = 0.4*50 + 0.35*75 + 0.25*100 = 20 + 26.25 + 25 = 71.25
        let good = calculate_sqi(30.0, 3.0, 0.5).unwrap();
        assert!(approx_eq(good.score, 71.25));
        assert_eq!(good.category, SqiCategory::Good);

        // Moderate: kelembapan 20% (sub=16.6667), pH 2.5 (sub=50), EC 1.5 (sub=75)
        // score = 0.4*(50/3) + 0.35*50 + 0.25*75 = 6.6667 + 17.5 + 18.75 = 42.9167
        let moderate = calculate_sqi(20.0, 2.5, 1.5).unwrap();
        assert!((moderate.score - 42.916_666_666_666_664).abs() < 1e-6);
        assert_eq!(moderate.category, SqiCategory::Moderate);

        // Critical: kelembapan 10% (sub=0), pH 1.5 (sub=0), EC 3.5 (sub=0) -> 0.0
        let critical = calculate_sqi(10.0, 1.5, 3.5).unwrap();
        assert!(approx_eq(critical.score, 0.0));
        assert_eq!(critical.category, SqiCategory::Critical);
    }

    #[test]
    fn classify_sqi_handles_exact_category_thresholds() {
        assert_eq!(classify_sqi(100.0), SqiCategory::Excellent);
        assert_eq!(classify_sqi(80.0), SqiCategory::Excellent);
        assert_eq!(classify_sqi(79.99), SqiCategory::Good);
        assert_eq!(classify_sqi(60.0), SqiCategory::Good);
        assert_eq!(classify_sqi(59.99), SqiCategory::Moderate);
        assert_eq!(classify_sqi(40.0), SqiCategory::Moderate);
        assert_eq!(classify_sqi(39.99), SqiCategory::Critical);
        assert_eq!(classify_sqi(0.0), SqiCategory::Critical);
    }

    #[test]
    fn waterlogging_and_alkaline_conditions_reduce_score() {
        let cfg = SqiConfig::default();
        // Kelembapan 90% => deviasi 15 dari 75 => sub-skor 50
        assert!(approx_eq(calculate_moisture_subscore(90.0, &cfg), 50.0));
        // pH 6.5 => deviasi 1.0 dari 5.5 => sub-skor 50
        assert!(approx_eq(calculate_ph_subscore(6.5, &cfg), 50.0));
        // EC 2.0 => kelebihan 1.0 dari 1.0 => sub-skor 50
        assert!(approx_eq(calculate_ec_subscore(2.0, &cfg), 50.0));

        let sqi = calculate_sqi(90.0, 6.5, 2.0).unwrap();
        assert!(approx_eq(sqi.score, 50.0));
        assert_eq!(sqi.category, SqiCategory::Moderate);
    }

    #[test]
    fn custom_config_and_weights_affect_result() {
        let cfg = SqiConfig {
            ph_ideal_min: 6.0,
            ph_ideal_max: 6.8,
            weights: SqiWeights {
                moisture: 0.50,
                ph: 0.30,
                ec: 0.20,
            },
            ..SqiConfig::default()
        };
        let sqi = calculate_sqi_with(60.0, 6.4, 0.5, &cfg).unwrap();
        assert!(approx_eq(sqi.score, 100.0));
        assert_eq!(sqi.category, SqiCategory::Excellent);
    }

    #[test]
    fn rejects_physically_invalid_inputs() {
        assert!(matches!(
            calculate_sqi(-1.0, 4.5, 0.5),
            Err(SoilError::InvalidPhysicalRange(_))
        ));
        assert!(matches!(
            calculate_sqi(101.0, 4.5, 0.5),
            Err(SoilError::InvalidPhysicalRange(_))
        ));
        assert!(matches!(
            calculate_sqi(60.0, -0.1, 0.5),
            Err(SoilError::InvalidPhysicalRange(_))
        ));
        assert!(matches!(
            calculate_sqi(60.0, 14.5, 0.5),
            Err(SoilError::InvalidPhysicalRange(_))
        ));
        assert!(matches!(
            calculate_sqi(60.0, 4.5, -0.2),
            Err(SoilError::InvalidPhysicalRange(_))
        ));
        assert!(matches!(
            calculate_sqi(f64::NAN, 4.5, 0.5),
            Err(SoilError::InvalidPhysicalRange(_))
        ));
        assert!(matches!(
            calculate_sqi(60.0, f64::INFINITY, 0.5),
            Err(SoilError::InvalidPhysicalRange(_))
        ));
    }

    #[test]
    fn rejects_invalid_weights_and_config() {
        let bad_sum = SqiConfig {
            weights: SqiWeights {
                moisture: 0.5,
                ph: 0.5,
                ec: 0.5,
            },
            ..SqiConfig::default()
        };
        assert!(matches!(
            calculate_sqi_with(60.0, 4.5, 0.5, &bad_sum),
            Err(SoilError::ComputationError(_))
        ));

        let negative_weight = SqiConfig {
            weights: SqiWeights {
                moisture: 1.2,
                ph: -0.2,
                ec: 0.0,
            },
            ..SqiConfig::default()
        };
        assert!(matches!(
            calculate_sqi_with(60.0, 4.5, 0.5, &negative_weight),
            Err(SoilError::ComputationError(_))
        ));

        let zero_tolerance = SqiConfig {
            ph_tolerance: 0.0,
            ..SqiConfig::default()
        };
        assert!(matches!(
            calculate_sqi_with(60.0, 4.5, 0.5, &zero_tolerance),
            Err(SoilError::ComputationError(_))
        ));
    }

    #[test]
    fn calculate_sqi_is_deterministic() {
        let first = calculate_sqi(52.5, 4.2, 0.8).unwrap();
        let second = calculate_sqi(52.5, 4.2, 0.8).unwrap();
        assert_eq!(first, second);
    }
}
