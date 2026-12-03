//! Anggota 3: Presentasi CLI/ASCII untuk hasil M4 dan DSS.
//!
//! # Kontrak UI
//!
//! `render_dashboard` adalah fungsi murni: `(DashboardView, RenderOptions) -> String`.
//!
//! * Masukan datanya hanya `AnalysisResult` (risiko, anomali, tren, asal-usul) dan
//!   `Prescription` (rekomendasi DSS). `ReadingWindow` dipakai semata untuk titik-titik
//!   kurva, karena `AnalysisResult` hanya menyimpan ringkasan, bukan deret waktunya.
//! * Tidak ada angka, status, atau teks hasil analisis yang tertanam di fungsi render.
//!   Semua yang tampil berasal dari masukan atau dihitung darinya.
//! * Tanpa jam sistem, angka acak, atau keadaan tersembunyi: masukan yang sama selalu
//!   menghasilkan keluaran yang sama (dijaga oleh tes di bagian bawah file ini).
//! * Hanya karakter ASCII (+ warna ANSI opsional) agar aman di terminal mana pun.

use std::fmt::Write;

use soil_contracts::{
    AnalysisResult, Parameter, ReadingWindow, RiskKind, RiskLevel, TrendDirection,
};

use crate::decision::{AmendmentAction, Prescription};

/// Semua yang dibutuhkan untuk menggambar satu layar dashboard.
pub struct DashboardView<'a> {
    pub window: &'a ReadingWindow,
    pub analysis: &'a AnalysisResult,
    pub prescription: &'a Prescription,
    /// Skor SQI 0-100 bila modul SQI sudah tersedia; `None` menampilkan placeholder.
    pub sqi: Option<f32>,
}

#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub color: bool,
    pub chart_width: usize,
    pub chart_height: usize,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            color: true,
            chart_width: 60,
            chart_height: 8,
        }
    }
}

const RULE: &str = "============================================================================";
const THIN: &str = "----------------------------------------------------------------------------";

/// Batang proporsi, mis. `[#####-----]`. `fraction` dipotong ke 0..=1.
pub fn bar(fraction: f32, width: usize) -> String {
    let f = if fraction.is_nan() {
        0.0
    } else {
        fraction.clamp(0.0, 1.0)
    };
    let filled = (f * width as f32).round() as usize;
    format!("[{}{}]", "#".repeat(filled), "-".repeat(width - filled))
}

/// Grafik garis ASCII. `reference` (mis. target kelembapan) digambar sebagai garis titik-titik.
pub fn ascii_chart(values: &[f32], width: usize, height: usize, reference: Option<f32>) -> String {
    ascii_chart_with_span(values, width, height, reference, 0.0)
}

/// Seperti [`ascii_chart`], tetapi sumbu-y dilebarkan minimal `min_span` supaya goyangan
/// noise sensor yang sangat kecil tidak tampak seperti perubahan besar.
pub fn ascii_chart_with_span(
    values: &[f32],
    width: usize,
    height: usize,
    reference: Option<f32>,
    min_span: f32,
) -> String {
    let finite: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() || width == 0 || height < 2 {
        return "(tidak ada data untuk digambar)\n".to_string();
    }

    let cols = width.min(finite.len());
    let sampled: Vec<f32> = (0..cols)
        .map(|i| {
            let idx = if cols == 1 {
                0
            } else {
                i * (finite.len() - 1) / (cols - 1)
            };
            finite[idx]
        })
        .collect();

    let mut lo = sampled.iter().copied().fold(f32::INFINITY, f32::min);
    let mut hi = sampled.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if let Some(r) = reference.filter(|r| r.is_finite()) {
        lo = lo.min(r);
        hi = hi.max(r);
    }
    if (hi - lo) < min_span {
        let non_negative = lo >= 0.0;
        let center = (hi + lo) / 2.0;
        lo = center - min_span / 2.0;
        hi = center + min_span / 2.0;
        if non_negative && lo < 0.0 {
            hi -= lo;
            lo = 0.0;
        }
    }
    if (hi - lo).abs() < 1e-6 {
        lo -= 1.0;
        hi += 1.0;
    }
    let decimals = if hi - lo < 1.0 { 2 } else { 1 };

    let row_of = |v: f32| -> usize {
        let r = ((v - lo) / (hi - lo) * (height - 1) as f32).round() as usize;
        (height - 1) - r.min(height - 1)
    };

    let mut grid = vec![vec![' '; cols]; height];
    if let Some(r) = reference.filter(|r| r.is_finite()) {
        let row = row_of(r);
        for cell in grid[row].iter_mut() {
            *cell = '.';
        }
    }
    for (x, v) in sampled.iter().enumerate() {
        grid[row_of(*v)][x] = '*';
    }

    let mut out = String::new();
    for (y, row) in grid.iter().enumerate() {
        let label = if y == 0 {
            format!("{hi:>7.decimals$}")
        } else if y == height - 1 {
            format!("{lo:>7.decimals$}")
        } else {
            " ".repeat(7)
        };
        let _ = writeln!(out, "{label} |{}", row.iter().collect::<String>());
    }
    let _ = writeln!(out, "{} +{}", " ".repeat(7), "-".repeat(cols));
    out
}

fn level_label(level: RiskLevel) -> &'static str {
    match level {
        RiskLevel::Low => "AMAN",
        RiskLevel::Medium => "WASPADA",
        RiskLevel::High => "TINGGI",
        RiskLevel::Critical => "KRITIS",
    }
}

fn level_color(level: RiskLevel) -> &'static str {
    match level {
        RiskLevel::Low => "32",
        RiskLevel::Medium => "33",
        RiskLevel::High => "31",
        RiskLevel::Critical => "1;31",
    }
}

fn paint(text: &str, code: &str, color: bool) -> String {
    if color {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

fn risk_name(kind: RiskKind) -> &'static str {
    match kind {
        RiskKind::Waterlogging => "Genangan (waterlogging)",
        RiskKind::Dryness => "Kekeringan (dryness)",
        RiskKind::PhShift => "Pergeseran pH",
        RiskKind::EcAnomaly => "Anomali EC/salinitas",
    }
}

fn param_name(p: Parameter) -> &'static str {
    match p {
        Parameter::Moisture => "Kelembapan",
        Parameter::Temperature => "Suhu",
        Parameter::Npk => "NPK",
        Parameter::Ph => "pH",
        Parameter::Ec => "EC",
    }
}

fn param_unit(p: Parameter) -> &'static str {
    match p {
        Parameter::Moisture | Parameter::Npk => "%",
        Parameter::Temperature => "C",
        Parameter::Ph => "",
        Parameter::Ec => "mS/cm",
    }
}

fn direction_name(d: TrendDirection) -> &'static str {
    match d {
        TrendDirection::Rising => "naik",
        TrendDirection::Falling => "turun",
        TrendDirection::Stable => "stabil",
    }
}

/// Satu panel parameter: ringkasan angka, tren, status risiko, dan kurva.
struct Panel<'a> {
    title: &'a str,
    unit: &'a str,
    param: Parameter,
    /// Jenis risiko yang menentukan status panel (diambil yang skornya tertinggi).
    kinds: &'a [RiskKind],
    /// Garis acuan pada grafik (target irigasi, target pH, dst.), bila ada.
    reference: Option<f32>,
    reference_note: &'a str,
    height: usize,
    /// Rentang minimal sumbu-y (satuan parameter) agar noise kecil tampak datar.
    min_span: f32,
}

fn mean_of(values: &[f32]) -> f32 {
    values.iter().sum::<f32>() / values.len() as f32
}

fn render_panel(o: &mut String, view: &DashboardView<'_>, opts: &RenderOptions, panel: &Panel<'_>) {
    let a = view.analysis;
    let series = view.window.series(panel.param);

    let unit_suffix = if panel.unit.is_empty() {
        String::new()
    } else {
        format!(" ({})", panel.unit)
    };
    let note = if panel.reference.is_some() {
        format!("   . = {}", panel.reference_note)
    } else {
        String::new()
    };
    let _ = writeln!(
        o,
        "\n{THIN}\n {}{}{}\n{THIN}",
        panel.title, unit_suffix, note
    );

    if series.is_empty() {
        let _ = writeln!(o, " (parameter ini tidak ada di data)");
        return;
    }

    let values: Vec<f32> = series.iter().map(|(_, v)| *v).collect();
    let last = series
        .iter()
        .max_by_key(|(ts, _)| *ts)
        .map(|(_, v)| *v)
        .unwrap_or(values[0]);
    let lo = values.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let _ = writeln!(
        o,
        " Terakhir {last:.2} | Rata-rata {:.2} | Min {lo:.2} | Maks {hi:.2}",
        mean_of(&values)
    );

    match a.trends.iter().find(|t| t.parameter == panel.param) {
        Some(t) => {
            let rate_unit = if panel.unit.is_empty() {
                "/jam".to_string()
            } else {
                format!(" {}/jam", panel.unit)
            };
            let _ = writeln!(
                o,
                " Tren    : {} ({:+.2}{})",
                direction_name(t.direction),
                t.slope_per_hour,
                rate_unit
            );
        }
        None => {
            let _ = writeln!(o, " Tren    : belum cukup data");
        }
    }

    let worst = a
        .risks
        .iter()
        .filter(|r| panel.kinds.contains(&r.kind))
        .max_by(|x, y| x.score.total_cmp(&y.score));
    match worst {
        Some(r) => {
            let tag = paint(
                &format!("{:<8}", level_label(r.level)),
                level_color(r.level),
                opts.color,
            );
            if r.level == RiskLevel::Low {
                let _ = writeln!(
                    o,
                    " Status  : {} (skor risiko tertinggi {:.2})",
                    tag, r.score
                );
            } else {
                let _ = writeln!(
                    o,
                    " Status  : {} {} (skor {:.2})",
                    tag,
                    risk_name(r.kind),
                    r.score
                );
            }
        }
        None => {
            let _ = writeln!(o, " Status  : tidak ada penilaian risiko");
        }
    }

    o.push_str(&ascii_chart_with_span(
        &values,
        opts.chart_width,
        panel.height,
        panel.reference,
        panel.min_span,
    ));
}

/// Gambar satu layar dashboard lengkap sebagai teks.
pub fn render_dashboard(view: &DashboardView<'_>, opts: &RenderOptions) -> String {
    let (a, p) = (view.analysis, view.prescription);
    let mut o = String::new();

    let _ = writeln!(o, "{RULE}");
    let _ = writeln!(o, " SMART SOIL IoT - DASHBOARD ANALITIK & KEPUTUSAN (M4)");
    let _ = writeln!(o, "{RULE}");
    let _ = writeln!(o, " Petak    : {}", a.plot_id);
    let _ = writeln!(
        o,
        " Rentang  : {} s/d {}",
        a.window_from.format("%Y-%m-%d %H:%M"),
        a.window_to.format("%Y-%m-%d %H:%M")
    );
    let _ = writeln!(
        o,
        " Sampel   : {} dipakai analitik dari {} pembacaan",
        a.sample_count,
        view.window.readings.len()
    );
    let _ = writeln!(
        o,
        " Terakhir : kelembapan {:.1} %   |   pH rata-rata {:.2}",
        p.current_moisture_pct, p.mean_ph
    );
    match view.sqi {
        Some(s) => {
            let _ = writeln!(o, " SQI      : {:>5.1}/100 {}", s, bar(s / 100.0, 20));
        }
        None => {
            let _ = writeln!(o, " SQI      : belum tersedia (menunggu modul SQI)");
        }
    }

    // ---- panel multi-parameter: kelembapan, pH, EC ----
    let side_height = opts.chart_height.saturating_sub(3).max(4);
    let moisture_target = p
        .irrigation
        .as_ref()
        .map(|r| p.current_moisture_pct + r.moisture_deficit_pct);
    let ph_target = p.amendment.as_ref().map(|act| act.target_ph());

    render_panel(
        &mut o,
        view,
        opts,
        &Panel {
            title: "KELEMBAPAN",
            unit: "%",
            param: Parameter::Moisture,
            kinds: &[RiskKind::Waterlogging, RiskKind::Dryness],
            reference: moisture_target,
            reference_note: "target irigasi",
            height: opts.chart_height,
            min_span: 10.0,
        },
    );
    render_panel(
        &mut o,
        view,
        opts,
        &Panel {
            title: "pH",
            unit: "",
            param: Parameter::Ph,
            kinds: &[RiskKind::PhShift],
            reference: ph_target,
            reference_note: "target pH ameliorasi",
            height: side_height,
            min_span: 1.0,
        },
    );
    render_panel(
        &mut o,
        view,
        opts,
        &Panel {
            title: "EC",
            unit: "mS/cm",
            param: Parameter::Ec,
            kinds: &[RiskKind::EcAnomaly],
            reference: None,
            reference_note: "",
            height: side_height,
            min_span: 1.0,
        },
    );

    let _ = writeln!(o, "\n{THIN}\n SKOR RISIKO\n{THIN}");
    for r in &a.risks {
        let tag = paint(
            &format!("{:<8}", level_label(r.level)),
            level_color(r.level),
            opts.color,
        );
        let _ = writeln!(
            o,
            " {:<24} {} {:.2} {} (kepercayaan {:.2})",
            risk_name(r.kind),
            bar(r.score, 20),
            r.score,
            tag,
            r.confidence.value()
        );
    }

    // tren parameter lain (mis. suhu) yang tidak punya panel sendiri
    let other: Vec<_> = a
        .trends
        .iter()
        .filter(|t| {
            !matches!(
                t.parameter,
                Parameter::Moisture | Parameter::Ph | Parameter::Ec
            )
        })
        .collect();
    if !other.is_empty() {
        let _ = writeln!(o, "\n{THIN}\n TREN PARAMETER LAIN\n{THIN}");
        for t in other {
            let _ = writeln!(
                o,
                " {:<11}: {} ({:+.2} {}/jam)",
                param_name(t.parameter),
                direction_name(t.direction),
                t.slope_per_hour,
                param_unit(t.parameter)
            );
        }
    }

    let _ = writeln!(
        o,
        "\n{THIN}\n PERINGATAN / ANOMALI ({})\n{THIN}",
        a.anomalies.len()
    );
    if a.anomalies.is_empty() {
        let _ = writeln!(o, " Tidak ada anomali terdeteksi.");
    }
    for an in a.anomalies.iter().take(5) {
        let tag = paint(
            &format!("[{}]", level_label(an.severity)),
            level_color(an.severity),
            opts.color,
        );
        let _ = writeln!(o, " {} {} {}", tag, an.ts.format("%H:%M"), an.description);
    }
    if a.anomalies.len() > 5 {
        let _ = writeln!(o, " ... dan {} anomali lain", a.anomalies.len() - 5);
    }

    let _ = writeln!(o, "\n{THIN}\n REKOMENDASI TINDAKAN\n{THIN}");
    match &p.irrigation {
        Some(r) => {
            let _ = writeln!(
                o,
                " [IRIGASI]    {:.1} L/m2 selama {} menit",
                r.water_volume_liters_per_m2, r.recommended_duration_minutes
            );
            let _ = writeln!(o, "              {}", r.reason);
        }
        None => {
            let _ = writeln!(
                o,
                " [IRIGASI]    Tidak perlu: kelembapan sudah mencapai target."
            );
        }
    }
    match &p.amendment {
        Some(act) => {
            let name = match act {
                AmendmentAction::ApplyAgriculturalLime { .. } => "kapur dolomit",
                AmendmentAction::ApplyElementalSulfur { .. } => "belerang elemental",
            };
            let _ = writeln!(o, " [AMELIORASI] {} {:.0} g/m2", name, act.grams_per_m2());
            let _ = writeln!(o, "              {}", act.rationale());
        }
        None => {
            let _ = writeln!(o, " [AMELIORASI] Tidak perlu: pH dalam rentang optimal.");
        }
    }

    let _ = writeln!(o, "\n{THIN}");
    let _ = writeln!(
        o,
        " Sumber: {} v{} | metode: {}",
        a.provenance.source, a.provenance.version, a.provenance.method
    );
    let _ = writeln!(o, "{RULE}");
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision::{prescribe, DecisionConfig};
    use crate::pipeline::process_soil_pipeline;
    use chrono::{Duration, Utc};
    use soil_contracts::{DeviceId, PlotId, QualityFlag, SoilReading};

    fn window(moisture: f32, ph: f32) -> ReadingWindow {
        let (dev, plot) = (DeviceId::new(), PlotId::new());
        let t0 = Utc::now();
        ReadingWindow {
            plot_id: plot,
            from: t0,
            to: t0 + Duration::minutes(30),
            readings: (0..30)
                .map(|i| SoilReading {
                    device_id: dev,
                    plot_id: plot,
                    ts: t0 + Duration::minutes(i),
                    moisture_pct: moisture,
                    temperature_c: 27.0,
                    npk_pct: 50.0,
                    npk_category: soil_contracts::reading::NutrientCategory::Ideal,
                    ph,
                    ec_ms_cm: 0.5,
                    quality: QualityFlag::Good,
                })
                .collect(),
        }
    }

    fn render(moisture: f32, ph: f32, sqi: Option<f32>, color: bool) -> String {
        let w = window(moisture, ph);
        let a = process_soil_pipeline(&w).unwrap();
        let p = prescribe(&w, &DecisionConfig::default()).unwrap();
        render_dashboard(
            &DashboardView {
                window: &w,
                analysis: &a,
                prescription: &p,
                sqi,
            },
            &RenderOptions {
                color,
                ..Default::default()
            },
        )
    }

    #[test]
    fn bar_has_fixed_width_and_clamps() {
        assert_eq!(bar(0.5, 10), "[#####-----]");
        assert_eq!(bar(-3.0, 4), "[----]");
        assert_eq!(bar(9.0, 4), "[####]");
        assert_eq!(bar(f32::NAN, 4), "[----]");
    }

    #[test]
    fn chart_handles_empty_constant_and_single_point() {
        assert!(ascii_chart(&[], 40, 6, None).contains("tidak ada data"));
        let flat = ascii_chart(&[50.0; 20], 40, 6, None);
        assert_eq!(flat.matches('*').count(), 20);
        let one = ascii_chart(&[42.0], 40, 6, None);
        assert_eq!(one.matches('*').count(), 1);
    }

    #[test]
    fn chart_puts_peak_on_top_row_and_valley_on_bottom() {
        let out = ascii_chart(&[0.0, 10.0, 0.0], 3, 5, None);
        let lines: Vec<&str> = out.lines().collect();
        assert!(lines[0].contains('*')); // puncak
        assert!(lines[4].contains('*')); // lembah
    }

    #[test]
    fn min_span_flattens_tiny_noise_and_keeps_labels_readable() {
        let out = ascii_chart_with_span(&[4.50, 4.53, 4.47, 4.51], 4, 5, None, 1.0);
        let rows_with_points = out.lines().filter(|l| l.contains('*')).count();
        assert_eq!(rows_with_points, 1, "noise 0.06 harus tampak datar:\n{out}");
        // dua label sumbu-y berbeda dan tidak negatif untuk parameter non-negatif
        let labels: Vec<&str> = out.lines().filter_map(|l| l.split('|').next()).collect();
        assert_ne!(labels[0].trim(), labels[4].trim());
        assert!(!out.contains('-') || !labels[4].contains('-'));
    }

    #[test]
    fn chart_draws_reference_line() {
        let out = ascii_chart(&[30.0, 31.0, 32.0], 3, 6, Some(70.0));
        assert!(out.contains("..."));
    }

    #[test]
    fn dry_soil_dashboard_shows_irrigation_and_data_from_pipeline() {
        let s = render(38.0, 6.4, None, false);
        assert!(s.contains("80.0 L/m2 selama 192 menit"));
        assert!(s.contains("belum tersedia"));
        assert!(s.contains("m4.threshold_risk"));
        assert!(!s.contains('\x1b'));
    }

    #[test]
    fn acidic_soil_dashboard_shows_lime() {
        let s = render(75.0, 5.3, Some(64.0), false);
        assert!(s.contains("kapur dolomit 275 g/m2"));
        assert!(s.contains("64.0/100"));
        assert!(s.contains("Tidak perlu: kelembapan"));
    }

    #[test]
    fn color_mode_emits_ansi() {
        let s = render(95.0, 6.4, None, true);
        assert!(s.contains('\x1b'));
    }

    // ---------- kontrak UI: tidak ada data tertanam ----------

    fn probe_inputs() -> (ReadingWindow, AnalysisResult, Prescription) {
        use crate::decision::IrrigationRecommendation;
        use soil_contracts::{Anomaly, Confidence, Provenance, RiskScore, Trend};

        let w = window(38.0, 5.0);
        let c = Confidence::new(0.83);
        let analysis = AnalysisResult {
            plot_id: w.plot_id,
            window_from: w.from,
            window_to: w.to,
            risks: vec![
                RiskScore {
                    kind: RiskKind::Dryness,
                    score: 0.37,
                    level: RiskLevel::Medium,
                    confidence: c,
                },
                RiskScore {
                    kind: RiskKind::PhShift,
                    score: 0.61,
                    level: RiskLevel::High,
                    confidence: c,
                },
                RiskScore {
                    kind: RiskKind::EcAnomaly,
                    score: 0.12,
                    level: RiskLevel::Low,
                    confidence: c,
                },
            ],
            anomalies: vec![Anomaly {
                ts: w.from,
                parameter: Parameter::Ph,
                description: "ANOMALI-UJI-123".into(),
                severity: RiskLevel::Critical,
            }],
            trends: vec![
                Trend {
                    parameter: Parameter::Moisture,
                    direction: TrendDirection::Falling,
                    slope_per_hour: -1.23,
                    confidence: c,
                },
                Trend {
                    parameter: Parameter::Ph,
                    direction: TrendDirection::Rising,
                    slope_per_hour: 0.45,
                    confidence: c,
                },
                Trend {
                    parameter: Parameter::Ec,
                    direction: TrendDirection::Stable,
                    slope_per_hour: 0.07,
                    confidence: c,
                },
                Trend {
                    parameter: Parameter::Temperature,
                    direction: TrendDirection::Rising,
                    slope_per_hour: 0.99,
                    confidence: c,
                },
            ],
            sample_count: 30,
            provenance: Provenance {
                source: "uji.sumber".into(),
                version: "9.9.9".into(),
                method: "metode-uji".into(),
                inputs: vec![],
                generated_at: w.from,
            },
        };
        let prescription = Prescription {
            sample_count: 30,
            current_moisture_pct: 41.5,
            mean_ph: 3.2,
            irrigation: Some(IrrigationRecommendation {
                water_volume_liters_per_m2: 12.3,
                recommended_duration_minutes: 45,
                moisture_deficit_pct: 4.9,
                reason: "ALASAN-IRIGASI-UJI".into(),
            }),
            amendment: Some(AmendmentAction::ApplyAgriculturalLime {
                grams_per_m2: 321.0,
                target_ph: 4.5,
                rationale: "ALASAN-AMELIORASI-UJI".into(),
            }),
        };
        (w, analysis, prescription)
    }

    fn render_inputs(
        w: &ReadingWindow,
        a: &AnalysisResult,
        p: &Prescription,
        sqi: Option<f32>,
    ) -> String {
        render_dashboard(
            &DashboardView {
                window: w,
                analysis: a,
                prescription: p,
                sqi,
            },
            &RenderOptions {
                color: false,
                ..Default::default()
            },
        )
    }

    fn render_probe(sqi: Option<f32>) -> String {
        let (w, a, p) = probe_inputs();
        render_inputs(&w, &a, &p, sqi)
    }

    #[test]
    fn contract_every_displayed_value_comes_from_the_inputs() {
        let s = render_probe(Some(73.5));
        for expected in [
            "0.37",
            "0.61",
            "0.12",
            "0.83", // skor risiko dan kepercayaan
            "-1.23",
            "+0.45",
            "+0.07",
            "+0.99", // tren tiap parameter
            "ANOMALI-UJI-123",
            "uji.sumber",
            "9.9.9",
            "metode-uji",
            "41.5",
            "3.20", // ringkasan Prescription
            "12.3 L/m2 selama 45 menit",
            "ALASAN-IRIGASI-UJI",
            "kapur dolomit 321 g/m2",
            "ALASAN-AMELIORASI-UJI",
            "73.5/100", // SQI yang disuplai pemanggil
        ] {
            assert!(s.contains(expected), "tidak ditemukan di layar: {expected}");
        }
        // nilai bawaan dari pipeline asli tidak boleh muncul pada masukan buatan
        assert!(!s.contains("m4.threshold_risk"));
        assert!(!s.contains("belum tersedia"));
    }

    #[test]
    fn contract_different_inputs_give_different_screens() {
        let a = render_probe(Some(10.0));
        let b = render_probe(Some(90.0));
        assert_ne!(a, b);
    }

    #[test]
    fn contract_same_inputs_give_identical_output() {
        let (w, a, p) = probe_inputs();
        assert_eq!(
            render_inputs(&w, &a, &p, None),
            render_inputs(&w, &a, &p, None)
        );
    }

    #[test]
    fn contract_render_code_has_no_clock_or_random_source() {
        let src = include_str!("presentation.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap();
        for banned in [
            "Utc::now",
            "SystemTime",
            "thread_rng",
            "FakeSensorGenerator",
        ] {
            assert!(!prod.contains(banned), "kode render memakai {banned}");
        }
    }

    // ---------- tampilan multi-parameter ----------

    #[test]
    fn multi_param_view_shows_moisture_ph_and_ec_panels() {
        let s = render_probe(None);
        assert!(s.contains(" KELEMBAPAN (%)"));
        assert!(s.contains(" pH\n") || s.contains(" pH   "));
        assert!(s.contains(" EC (mS/cm)"));
        // status tiap panel mengikuti risiko yang bersangkutan
        assert!(s.contains("TINGGI   pergeseran pH") || s.contains("TINGGI   Pergeseran pH"));
        assert!(s.contains("AMAN     (skor risiko tertinggi 0.12)"));
        // suhu tidak punya panel, trennya tampil di bagian tersendiri
        assert!(s.contains("TREN PARAMETER LAIN"));
        assert!(s.contains("Suhu"));
    }

    #[test]
    fn reference_lines_follow_the_prescription() {
        let s = render_probe(None);
        assert!(s.contains(". = target irigasi"));
        assert!(s.contains(". = target pH ameliorasi"));
    }

    #[test]
    fn empty_window_does_not_panic_and_reports_missing_data() {
        let (mut w, a, p) = probe_inputs();
        w.readings.clear();
        let s = render_dashboard(
            &DashboardView {
                window: &w,
                analysis: &a,
                prescription: &p,
                sqi: None,
            },
            &RenderOptions::default(),
        );
        assert_eq!(s.matches("parameter ini tidak ada di data").count(), 3);
    }
}
