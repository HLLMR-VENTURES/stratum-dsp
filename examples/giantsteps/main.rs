//! GiantSteps benchmark: key accuracy (GiantSteps Key) and tempo accuracy (GiantSteps Tempo)
//! for `analyze_key` and `analyze_bpm`. See `benchmarks/giantsteps/README.md`.
//!
//! ```text
//! cargo run --release --example giantsteps -- [--data DIR] [--dataset key|tempo|mtg-key|mtg-tempo|all]
//!                                             [--limit N] [--jobs N] [--out DIR]
//! ```
//!
//! Get the data first with `scripts/fetch_giantsteps.ps1`. A full run (`--dataset all`, no
//! `--limit`) writes `benchmarks/giantsteps/results.json` and `RESULTS.md`; partial runs only
//! print, unless `--out` is given.

mod scoring;

use rayon::prelude::*;
use scoring::{key_relation, parse_key, tempo_accuracy, tempo_class, KeyRelation, TempoClass};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;
use stratum_dsp::{analyze_bpm, analyze_key, AnalysisConfig, Key};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

struct Args {
    data: PathBuf,
    key: bool,
    tempo: bool,
    mtg_key: bool,
    mtg_tempo: bool,
    limit: Option<usize>,
    jobs: usize,
    out: Option<PathBuf>,
    experiment: Option<String>,
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        data: repo_root().join(".bench-data"),
        key: true,
        tempo: true,
        mtg_key: false,
        mtg_tempo: false,
        limit: None,
        jobs: std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1).max(1))
            .unwrap_or(1),
        out: None,
        experiment: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--data" => args.data = PathBuf::from(value("--data")?),
            "--dataset" => match value("--dataset")?.as_str() {
                "key" => args.tempo = false,
                "tempo" => args.key = false,
                "mtg-key" => {
                    args.key = false;
                    args.tempo = false;
                    args.mtg_key = true;
                }
                "mtg-tempo" => {
                    args.key = false;
                    args.tempo = false;
                    args.mtg_tempo = true;
                }
                "all" => {}
                other => {
                    return Err(format!(
                        "unknown dataset {other:?} (key, tempo, mtg-key, mtg-tempo or all)"
                    ))
                }
            },
            "--limit" => {
                args.limit = Some(
                    value("--limit")?
                        .parse()
                        .map_err(|e| format!("--limit: {e}"))?,
                )
            }
            "--jobs" => {
                args.jobs = value("--jobs")?
                    .parse()
                    .map_err(|e| format!("--jobs: {e}"))?
            }
            "--out" => args.out = Some(PathBuf::from(value("--out")?)),
            "--experiment" => args.experiment = Some(value("--experiment")?),
            "-h" | "--help" => {
                println!("{}", include_str!("usage.txt"));
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other:?}; see --help")),
        }
    }
    Ok(args)
}

/// The default config with one off-by-default switch turned on (phase 6, task 1).
fn experiment_config(name: Option<&str>) -> Result<AnalysisConfig, String> {
    let mut c = AnalysisConfig::default();
    match name {
        None => {}
        Some("hpss_onsets") => c.enable_hpss_onsets = true,
        Some("force_legacy") => c.force_legacy_bpm = true,
        Some("bpm_fusion") => c.enable_bpm_fusion = true,
        Some("human_prior") => c.tempogram_multi_res_use_human_prior = true,
        Some("percussive_fallback") => c.enable_tempogram_percussive_fallback = true,
        Some("key_frame_weighting") => c.enable_key_frame_weighting = true,
        Some("key_hpss_harmonic") => c.enable_key_hpss_harmonic = true,
        Some("key_log_frequency") => c.enable_key_log_frequency = true,
        Some("key_beat_synchronous") => c.enable_key_beat_synchronous = true,
        Some("key_multi_scale") => c.enable_key_multi_scale = true,
        Some("key_ensemble") => c.enable_key_ensemble = true,
        Some("key_tuning_compensation") => c.enable_key_tuning_compensation = true,
        Some("key_edge_trim") => c.enable_key_edge_trim = true,
        Some("key_segment_voting") => c.enable_key_segment_voting = true,
        Some("key_mode_heuristic") => c.enable_key_mode_heuristic = true,
        Some("key_hpcp_whitening") => c.enable_key_hpcp_whitening = true,
        Some("key_hpcp_bass_blend") => c.enable_key_hpcp_bass_blend = true,
        Some("key_minor_harmonic_bonus") => c.enable_key_minor_harmonic_bonus = true,
        Some(other) => return Err(format!("unknown experiment {other:?}")),
    }
    Ok(c)
}

/// Decodes an audio file to mono f32 (channels averaged).
fn decode_mono(path: &Path) -> Result<(Vec<f32>, u32), String> {
    let file = fs::File::open(path).map_err(|e| format!("open: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("probe: {e}"))?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("no audio track")?;
    let track_id = track.id;
    let mut sample_rate = track.codec_params.sample_rate;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("codec: {e}"))?;

    let mut mono = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("read: {e}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymError::DecodeError(_)) => continue, // skip a corrupt frame, as players do
            Err(e) => return Err(format!("decode: {e}")),
        };
        let spec = *decoded.spec();
        sample_rate.get_or_insert(spec.rate);
        let channels = spec.channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        mono.extend(
            buf.samples()
                .chunks(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32),
        );
    }
    let sample_rate = sample_rate.ok_or("unknown sample rate")?;
    Ok((mono, sample_rate))
}

/// Track id from a dataset file name: `1004923.LOFI.key` -> `1004923`.
fn track_id(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    name.split('.').next().unwrap_or_default().to_string()
}

/// Files in `dir` with the given extension, sorted by name.
fn list(dir: &Path, ext: &str) -> Result<Vec<PathBuf>, String> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| {
            format!(
                "{}: {e}. Fetch the data first: scripts/fetch_giantsteps.ps1",
                dir.display()
            )
        })?
        // An unreadable entry is an error, not a silently smaller dataset (1.3.0 review
        // finding 19).
        .map(|e| {
            e.map(|e| e.path())
                .map_err(|e| format!("{}: {e}", dir.display()))
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|p| p.extension().is_some_and(|x| x == ext))
        .collect();
    files.sort();
    Ok(files)
}

fn audio_path(ds_dir: &Path, id: &str) -> PathBuf {
    ds_dir.join("audio").join(format!("{id}.LOFI.mp3"))
}

fn read_number(path: &Path) -> Option<f64> {
    parse_number(&fs::read_to_string(path).ok()?)
}

/// A finite number, or `None`. (`"inf"` parses as an f64 and used to score as a tempo hit;
/// 1.3.0 review finding 19.)
fn parse_number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Track counts of the full GiantSteps Key and Tempo datasets.
const FULL_KEY_TRACKS: usize = 604;
const FULL_TEMPO_TRACKS: usize = 664;

/// A run may overwrite the published results only if it covered both full datasets
/// (1.3.0 review finding 19: a half-fetched dataset overwrote them silently).
fn is_complete_run(key_tracks: usize, tempo_tracks: usize) -> bool {
    key_tracks == FULL_KEY_TRACKS && tempo_tracks == FULL_TEMPO_TRACKS
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn pct(n: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        round3(100.0 * n as f64 / total as f64)
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Per-track timing: (decode seconds, analysis seconds).
type Timing = (f64, f64);

struct Timed<T> {
    value: Result<T, String>,
    timing: Timing,
}

fn timed<T>(path: &Path, analyze: impl Fn(&[f32], u32) -> Result<T, String>) -> Timed<T> {
    let t0 = Instant::now();
    let decoded = decode_mono(path);
    let decode_s = t0.elapsed().as_secs_f64();
    match decoded {
        Err(e) => Timed {
            value: Err(format!("decode: {e}")),
            timing: (decode_s, 0.0),
        },
        Ok((samples, sr)) => {
            let t1 = Instant::now();
            let value = analyze(&samples, sr);
            Timed {
                value,
                timing: (decode_s, t1.elapsed().as_secs_f64()),
            }
        }
    }
}

fn relation_name(r: KeyRelation) -> &'static str {
    match r {
        KeyRelation::Same => "same",
        KeyRelation::FifthAbove => "fifth_above",
        KeyRelation::FifthBelow => "fifth_below",
        KeyRelation::Relative => "relative",
        KeyRelation::Parallel => "parallel",
        KeyRelation::Other => "other",
    }
}

fn class_name(c: TempoClass) -> &'static str {
    match c {
        TempoClass::Correct => "correct",
        TempoClass::Double => "double",
        TempoClass::Half => "half",
        TempoClass::Triple => "triple",
        TempoClass::Third => "third",
        TempoClass::Other => "other",
    }
}

/// GiantSteps Key: one `<id>.LOFI.key` file per track.
fn key_entries(dir: &Path) -> Result<Vec<(String, String)>, String> {
    Ok(list(&dir.join("annotations/key"), "key")?
        .iter()
        .map(|ann| {
            let label = fs::read_to_string(ann).unwrap_or_default();
            (track_id(ann), label.trim().to_string())
        })
        .collect())
}

/// GiantSteps MTG Key: `annotations/annotations.txt`, tab-separated `ID, MANUAL KEY, C`.
/// Keeps the tracks with a single key and annotator confidence `C` = 2, as Korzeniowski &
/// Widmer (2017) did. Ambiguous (`-`) and multi-key (`C minor / F# minor`) labels are dropped.
fn mtg_key_entries(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let path = dir.join("annotations/annotations.txt");
    let text = fs::read_to_string(&path).map_err(|e| {
        format!(
            "{}: {e}. Fetch the data first: scripts/fetch_giantsteps.ps1 -Datasets mtg-key",
            path.display()
        )
    })?;
    let mut entries: Vec<(String, String)> = text
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut cols = line.split('\t');
            let (id, label, conf) = (cols.next()?, cols.next()?.trim(), cols.next()?);
            (conf.trim() == "2" && parse_key(label).is_some())
                .then(|| (id.trim().to_string(), label.to_string()))
        })
        .collect();
    entries.sort();
    Ok(entries)
}

/// Per-track key outcome: relation to the reference, whether reference and estimate are minor,
/// and `key_confidence`.
type KeyOutcome = (KeyRelation, bool, bool, f64);

/// `key_confidence` bins for the reliability table: [lower, upper).
const CONFIDENCE_BINS: [(f64, f64); 5] =
    [(0.0, 0.2), (0.2, 0.4), (0.4, 0.6), (0.6, 0.8), (0.8, 1.01)];

fn run_key(
    dir: &Path,
    mut entries: Vec<(String, String)>,
    limit: Option<usize>,
    config: &AnalysisConfig,
    timings: &mut Vec<Timing>,
) -> Result<Value, String> {
    if let Some(n) = limit {
        entries.truncate(n);
    }
    let rows: Vec<(Value, Option<KeyOutcome>, Timing)> = entries
        .par_iter()
        .map(|(id, label)| {
            let (id, label) = (id.clone(), label.clone());
            let Some(reference) = parse_key(&label) else {
                let row = json!({"id": id, "reference": label, "error": "unparseable reference"});
                return (row, None, (0.0, 0.0));
            };
            let t = timed(&audio_path(dir, &id), |s, sr| {
                analyze_key(s, sr, config.clone()).map_err(|e| e.to_string())
            });
            match t.value {
                Ok(k) => {
                    let rel = key_relation(reference, k.key);
                    let row = json!({
                        "id": id,
                        "reference": label,
                        "estimate": k.key.name(),
                        "confidence": round3(k.key_confidence as f64),
                        "relation": relation_name(rel),
                    });
                    let minor = |k: Key| matches!(k, Key::Minor(_));
                    let outcome = (rel, minor(reference), minor(k.key), k.key_confidence as f64);
                    (row, Some(outcome), t.timing)
                }
                Err(e) => (
                    json!({"id": id, "reference": label, "error": e}),
                    None,
                    t.timing,
                ),
            }
        })
        .collect();

    let n = rows.len();
    let errors = rows.iter().filter(|r| r.1.is_none()).count();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in [
        "same",
        "fifth_above",
        "fifth_below",
        "relative",
        "parallel",
        "other",
    ] {
        counts.insert(r, 0);
    }
    let (mut mirex, mut desc) = (0.0, 0.0);
    // Per reference mode (0 = major, 1 = minor): tracks, MIREX sum, exact matches.
    let mut by_mode = [(0usize, 0.0f64, 0usize); 2];
    let mut estimated_minor = 0;
    // Per confidence bin: tracks, sum of confidence, exact matches.
    let mut bins = [(0usize, 0.0f64, 0usize); CONFIDENCE_BINS.len()];
    for (_, outcome, _) in &rows {
        if let Some((rel, ref_minor, est_minor, conf)) = outcome {
            if let Some(b) = CONFIDENCE_BINS
                .iter()
                .position(|&(lo, hi)| *conf >= lo && *conf < hi)
            {
                bins[b].0 += 1;
                bins[b].1 += conf;
                bins[b].2 += (*rel == KeyRelation::Same) as usize;
            }
            *counts.get_mut(relation_name(*rel)).unwrap() += 1;
            mirex += rel.mirex_score();
            desc += rel.score_allow_descending_fifths();
            let m = &mut by_mode[*ref_minor as usize];
            m.0 += 1;
            m.1 += rel.mirex_score();
            m.2 += (*rel == KeyRelation::Same) as usize;
            estimated_minor += *est_minor as usize;
        }
    }
    let mode_summary = |(tracks, score, exact): (usize, f64, usize)| {
        json!({
            "tracks": tracks,
            "mirex_weighted_score": round3(100.0 * score / tracks.max(1) as f64),
            "exact_percent": pct(exact, tracks),
        })
    };
    timings.extend(rows.iter().map(|r| r.2));
    let relations: BTreeMap<&str, Value> = counts
        .iter()
        .map(|(k, &c)| (*k, json!({"count": c, "percent": pct(c, n)})))
        .collect();
    Ok(json!({
        "summary": {
            "tracks": n,
            "errors": errors,
            "mirex_weighted_score": round3(100.0 * mirex / n.max(1) as f64),
            "weighted_score_with_descending_fifths": round3(100.0 * desc / n.max(1) as f64),
            "exact_percent": pct(counts["same"], n),
            "relations": relations,
            "reference_major": mode_summary(by_mode[0]),
            "reference_minor": mode_summary(by_mode[1]),
            "estimated_minor_percent": pct(estimated_minor, n - errors),
            "confidence_reliability": CONFIDENCE_BINS
                .iter()
                .zip(bins.iter())
                .map(|(&(lo, hi), &(tracks, sum, exact))| json!({
                    "from": lo,
                    "to": hi.min(1.0),
                    "tracks": tracks,
                    "mean_confidence": round3(sum / tracks.max(1) as f64),
                    "exact_percent": pct(exact, tracks),
                }))
                .collect::<Vec<_>>(),
        },
        "tracks": rows.into_iter().map(|r| r.0).collect::<Vec<_>>(),
    }))
}

struct TempoRow {
    json: Value,
    estimate: Option<f64>,
    v2: Option<f64>,
    v1: Option<f64>,
    timing: Timing,
}

/// One tempo track: id, primary reference and (GiantSteps only) the v1 reference.
type TempoEntry = (String, Option<f64>, Option<f64>);

/// GiantSteps Tempo: `annotations_v2/tempo/<id>.LOFI.bpm` (primary) and
/// `annotations/tempo/<id>.LOFI.bpm` (v1).
fn tempo_entries(dir: &Path) -> Result<Vec<TempoEntry>, String> {
    Ok(list(&dir.join("annotations_v2/tempo"), "bpm")?
        .iter()
        .map(|ann| {
            let id = track_id(ann);
            let v2 = read_number(ann).filter(|&b| b > 0.0);
            let v1 = read_number(&dir.join(format!("annotations/tempo/{id}.LOFI.bpm")))
                .filter(|&b| b > 0.0);
            (id, v2, v1)
        })
        .collect())
}

/// GiantSteps MTG Tempo (Schreiber & Müller 2018): tapped tempos for 1,159 MTG Key tracks, in
/// `mtg-tempo/giantsteps_mtg_tempo.tsv` as `id, bpm, key, genre`. The audio is MTG Key's.
/// Two tracks have tempo 0 and are kept without a reference, like GiantSteps tracks without a
/// v2 tempo.
fn mtg_tempo_entries(data: &Path) -> Result<Vec<TempoEntry>, String> {
    let path = data.join("mtg-tempo/giantsteps_mtg_tempo.tsv");
    let text = fs::read_to_string(&path).map_err(|e| {
        format!(
            "{}: {e}. Fetch the data first: scripts/fetch_giantsteps.ps1 -Datasets mtg-key,mtg-tempo",
            path.display()
        )
    })?;
    let mut entries = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let mut cols = line.split('\t');
            let id = cols.next().unwrap_or_default().trim().to_string();
            let bpm = cols.next().and_then(parse_number);
            match (id.is_empty(), bpm) {
                (false, Some(b)) => Ok((id, Some(b).filter(|&b| b > 0.0), None)),
                _ => Err(format!("{}: bad line {line:?}", path.display())),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

fn run_tempo(
    dir: &Path,
    mut entries: Vec<TempoEntry>,
    limit: Option<usize>,
    config: &AnalysisConfig,
    timings: &mut Vec<Timing>,
) -> Result<Value, String> {
    if let Some(n) = limit {
        entries.truncate(n);
    }
    let rows: Vec<TempoRow> = entries
        .par_iter()
        .map(|(id, v2, v1)| {
            let (id, v2, v1) = (id.clone(), *v2, *v1);
            let t = timed(&audio_path(dir, &id), |s, sr| {
                analyze_bpm(s, sr, config.clone()).map_err(|e| e.to_string())
            });
            match t.value {
                Ok(r) => {
                    let est = r.bpm as f64;
                    let mut row = json!({
                        "id": id,
                        "reference_v2": v2,
                        "reference_v1": v1,
                        "estimate": round3(est),
                        "confidence": round3(r.bpm_confidence as f64),
                    });
                    if let Some(v2) = v2 {
                        let hit = tempo_accuracy(v2, est);
                        row["acc1_v2"] = json!(hit.acc1);
                        row["acc2_v2"] = json!(hit.acc2);
                        row["class_v2"] = json!(class_name(tempo_class(v2, est)));
                    }
                    TempoRow {
                        json: row,
                        estimate: Some(est),
                        v2,
                        v1,
                        timing: t.timing,
                    }
                }
                Err(e) => TempoRow {
                    json: json!({"id": id, "reference_v2": v2, "reference_v1": v1, "error": e}),
                    estimate: None,
                    v2,
                    v1,
                    timing: t.timing,
                },
            }
        })
        .collect();

    let summarize = |pick: fn(&TempoRow) -> Option<f64>| {
        let (mut n, mut errors, mut a1, mut a2) = (0, 0, 0, 0);
        let mut classes: BTreeMap<&str, usize> = BTreeMap::new();
        for row in &rows {
            let Some(reference) = pick(row) else { continue };
            n += 1;
            match row.estimate {
                None => errors += 1,
                Some(est) => {
                    let hit = tempo_accuracy(reference, est);
                    a1 += hit.acc1 as usize;
                    a2 += hit.acc2 as usize;
                    *classes
                        .entry(class_name(tempo_class(reference, est)))
                        .or_default() += 1;
                }
            }
        }
        json!({
            "tracks": n,
            "errors": errors,
            "accuracy1_percent": pct(a1, n),
            "accuracy2_percent": pct(a2, n),
            "classes": classes,
        })
    };
    let v2 = summarize(|r| r.v2);
    let v1 = summarize(|r| r.v1);
    let skipped_v2 = rows.iter().filter(|r| r.v2.is_none()).count();
    timings.extend(rows.iter().map(|r| r.timing));
    Ok(json!({
        "summary": {
            "annotations_v2": v2,
            "annotations_v1": v1,
            "tracks_without_v2_tempo": skipped_v2,
        },
        "tracks": rows.into_iter().map(|r| r.json).collect::<Vec<_>>(),
    }))
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn repo_commit() -> String {
    let root = repo_root();
    match git(&root, &["rev-parse", "--short", "HEAD"]) {
        None => "unknown".into(),
        Some(c) => {
            // Only library and runner changes matter; generated results are always "dirty" mid-run.
            let dirty = git(
                &root,
                &[
                    "status",
                    "--porcelain",
                    "--",
                    "src",
                    "examples",
                    "Cargo.toml",
                ],
            )
            .is_some_and(|s| !s.is_empty());
            if dirty {
                format!("{c}-dirty")
            } else {
                c
            }
        }
    }
}

/// UTC date as YYYY-MM-DD (civil-from-days, no date crate needed).
fn utc_date() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn render_key(s: &mut String, key: &Value, title: &str) {
    if key.is_null() {
        return;
    }
    let _ = writeln!(s, "## {title}\n");
    let _ = writeln!(s, "| Metric | Value |\n|---|---|");
    let _ = writeln!(s, "| Tracks | {} |", key["tracks"]);
    let _ = writeln!(
        s,
        "| Weighted score, mir_eval default (fifth below scores 0) | **{:.1} %** |",
        key["mirex_weighted_score"].as_f64().unwrap_or(0.0)
    );
    let _ = writeln!(
        s,
        "| Exact key | {:.1} % |",
        key["exact_percent"].as_f64().unwrap_or(0.0)
    );
    let _ = writeln!(
        s,
        "| Weighted score, MIREX since 2017 (fifths in both directions) | {:.1} % |",
        key["weighted_score_with_descending_fifths"]
            .as_f64()
            .unwrap_or(0.0)
    );
    let _ = writeln!(s, "| Errors (not analyzed) | {} |\n", key["errors"]);
    let _ = writeln!(s, "| Estimate vs reference | Tracks | % |\n|---|---|---|");
    for (name, label) in [
        ("same", "Same key"),
        ("fifth_above", "Fifth above (0.5)"),
        ("fifth_below", "Fifth below (0 by default, 0.5 in MIREX)"),
        ("relative", "Relative major/minor (0.3)"),
        ("parallel", "Parallel major/minor (0.2)"),
        ("other", "Other (0)"),
    ] {
        let r = &key["relations"][name];
        let _ = writeln!(
            s,
            "| {label} | {} | {:.1} |",
            r["count"],
            r["percent"].as_f64().unwrap_or(0.0)
        );
    }
    let _ = writeln!(
        s,
        "\n| Reference mode | Tracks | Weighted (default) | Exact |\n|---|---|---|---|"
    );
    for (name, label) in [("reference_major", "Major"), ("reference_minor", "Minor")] {
        let m = &key[name];
        let _ = writeln!(
            s,
            "| {label} | {} | {:.1} % | {:.1} % |",
            m["tracks"],
            m["mirex_weighted_score"].as_f64().unwrap_or(0.0),
            m["exact_percent"].as_f64().unwrap_or(0.0)
        );
    }
    let _ = writeln!(
        s,
        "\nEstimates in a minor key: {:.1} %.\n",
        key["estimated_minor_percent"].as_f64().unwrap_or(0.0)
    );
    if let Some(bins) = key["confidence_reliability"].as_array() {
        let _ = writeln!(
            s,
            "`key_confidence` reliability: how often the key is exactly right, per confidence range.\n\n\
             | `key_confidence` | Tracks | Mean confidence | Exact key |\n|---|---|---|---|"
        );
        for b in bins {
            let _ = writeln!(
                s,
                "| {:.1}–{:.1} | {} | {:.2} | {:.1} % |",
                b["from"].as_f64().unwrap_or(0.0),
                b["to"].as_f64().unwrap_or(0.0),
                b["tracks"],
                b["mean_confidence"].as_f64().unwrap_or(0.0),
                b["exact_percent"].as_f64().unwrap_or(0.0)
            );
        }
        s.push('\n');
    }
}

/// A tempo section: one accuracy row per reference in `rows` (JSON key, label), then where the
/// estimates landed against the first.
fn render_tempo(s: &mut String, tempo: &Value, title: &str, rows: &[(&str, &str)], missing: &str) {
    if tempo.is_null() {
        return;
    }
    let _ = writeln!(s, "## {title}\n");
    let _ = writeln!(s, "| Annotations | Tracks | Accuracy1 (±4 %) | Accuracy2 (±4 %, ×2 ×3 ×½ ×⅓) | Errors |\n|---|---|---|---|---|");
    for (name, label) in rows {
        let t = &tempo[name];
        let _ = writeln!(
            s,
            "| {label} | {} | **{:.1} %** | {:.1} % | {} |",
            t["tracks"],
            t["accuracy1_percent"].as_f64().unwrap_or(0.0),
            t["accuracy2_percent"].as_f64().unwrap_or(0.0),
            t["errors"],
        );
    }
    let _ = writeln!(
        s,
        "\n{} tracks {missing}.\n",
        tempo["tracks_without_v2_tempo"]
    );
    let (primary, label) = rows[0];
    let label = label.split(" (").next().unwrap_or(label);
    let _ = writeln!(
        s,
        "Where the estimate landed, against the {label} reference:\n\n| Estimate vs reference | Tracks |\n|---|---|"
    );
    let classes = &tempo[primary]["classes"];
    for (name, label) in [
        ("correct", "Correct (±4 %)"),
        ("half", "Half"),
        ("double", "Double"),
        ("third", "Third"),
        ("triple", "Triple"),
        ("other", "Other"),
    ] {
        let _ = writeln!(s, "| {label} | {} |", classes[name].as_u64().unwrap_or(0));
    }
    s.push('\n');
}

fn render_markdown(results: &Value) -> String {
    let m = &results["meta"];
    let mut s = String::new();
    let _ = writeln!(s, "# GiantSteps benchmark results\n");
    let _ = writeln!(
        s,
        "Generated by `cargo run --release --example giantsteps` on {} (stratum-dsp {}, commit `{}`, {} {}, {} worker threads). \
         Do not edit by hand; see [README.md](README.md) for the method.\n",
        m["date"].as_str().unwrap_or("?"),
        m["crate_version"].as_str().unwrap_or("?"),
        m["commit"].as_str().unwrap_or("?"),
        m["os"].as_str().unwrap_or("?"),
        m["arch"].as_str().unwrap_or("?"),
        m["jobs"],
    );
    render_key(
        &mut s,
        &results["key"]["summary"],
        "Key: GiantSteps Key (`analyze_key`)",
    );
    render_key(
        &mut s,
        &results["mtg_key"]["summary"],
        "Key, development set: GiantSteps MTG Key (`analyze_key`)",
    );
    render_tempo(
        &mut s,
        &results["tempo"]["summary"],
        "Tempo: GiantSteps Tempo (`analyze_bpm`)",
        &[
            ("annotations_v2", "v2 (Schreiber & Müller 2018), primary"),
            ("annotations_v1", "v1 (Knees et al. 2015)"),
        ],
        "have no v2 tempo and are left out of the v2 row",
    );
    // MTG Tempo has one reference, stored under the primary-reference key.
    render_tempo(
        &mut s,
        &results["mtg_tempo"]["summary"],
        "Tempo, development set: GiantSteps MTG Tempo (`analyze_bpm`)",
        &[("annotations_v2", "tapped (Schreiber & Müller 2018)")],
        "have tempo 0 in the annotations and are left out",
    );
    let t = &results["timing"];
    let _ = writeln!(s, "## Speed\n");
    let _ = writeln!(s, "| Metric | Value |\n|---|---|");
    let _ = writeln!(s, "| Tracks (about 2 min each) | {} |", t["tracks"]);
    let _ = writeln!(
        s,
        "| Median analysis time per track | {:.0} ms |",
        t["median_analysis_ms"].as_f64().unwrap_or(0.0)
    );
    let _ = writeln!(
        s,
        "| Median MP3 decode time per track | {:.0} ms |",
        t["median_decode_ms"].as_f64().unwrap_or(0.0)
    );
    let _ = writeln!(
        s,
        "| Wall time, all tracks | {:.1} s |",
        t["wall_seconds"].as_f64().unwrap_or(0.0)
    );
    s
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    let config = match experiment_config(args.experiment.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    rayon::ThreadPoolBuilder::new()
        .num_threads(args.jobs)
        .build_global()
        .expect("thread pool");

    let start = Instant::now();
    let mut timings: Vec<Timing> = Vec::new();
    let mut results = json!({
        "meta": {
            "crate_version": env!("CARGO_PKG_VERSION"),
            "commit": repo_commit(),
            "date": utc_date(),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "jobs": args.jobs,
            "config": match &args.experiment {
                None => "AnalysisConfig::default()".to_string(),
                Some(n) => format!("AnalysisConfig::default() + {n}"),
            },
        }
    });
    let mut datasets = Vec::new();
    if args.key {
        datasets.push("key");
    }
    if args.tempo {
        datasets.push("tempo");
    }
    if args.mtg_key {
        datasets.push("mtg-key");
    }
    if args.mtg_tempo {
        datasets.push("mtg-tempo");
    }
    for ds in datasets {
        // MTG Tempo annotates MTG Key's audio.
        let dir = args
            .data
            .join(if ds == "mtg-tempo" { "mtg-key" } else { ds });
        eprintln!("running {ds} ...");
        let out = match ds {
            "key" => {
                key_entries(&dir).and_then(|e| run_key(&dir, e, args.limit, &config, &mut timings))
            }
            "mtg-key" => mtg_key_entries(&dir)
                .and_then(|e| run_key(&dir, e, args.limit, &config, &mut timings)),
            "mtg-tempo" => mtg_tempo_entries(&args.data)
                .and_then(|e| run_tempo(&dir, e, args.limit, &config, &mut timings)),
            _ => tempo_entries(&dir)
                .and_then(|e| run_tempo(&dir, e, args.limit, &config, &mut timings)),
        };
        let name = ds.replace('-', "_");
        match out {
            Ok(v) => {
                results[&name] = v;
                // MTG Tempo is a single file fetched at a pinned commit, recorded in COMMIT.
                let commit = if ds == "mtg-tempo" {
                    fs::read_to_string(args.data.join("mtg-tempo/COMMIT"))
                        .ok()
                        .map(|c| c.trim().chars().take(7).collect())
                } else {
                    git(&dir, &["rev-parse", "--short", "HEAD"])
                };
                results["meta"][format!("{name}_dataset_commit")] =
                    json!(commit.unwrap_or_else(|| "unknown".into()));
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        }
    }
    let ran: Vec<&Timing> = timings.iter().filter(|t| t.1 > 0.0).collect();
    results["timing"] = json!({
        "tracks": timings.len(),
        "wall_seconds": round3(start.elapsed().as_secs_f64()),
        "median_analysis_ms": round3(1000.0 * median(ran.iter().map(|t| t.1).collect())),
        "median_decode_ms": round3(1000.0 * median(timings.iter().map(|t| t.0).collect())),
    });

    let markdown = render_markdown(&results);
    println!("{markdown}");

    let full_run = args.key && args.tempo && args.limit.is_none();
    let out_dir = match (&args.out, full_run) {
        (Some(dir), _) => Some(dir.clone()),
        (None, true) => Some(repo_root().join("benchmarks/giantsteps")),
        (None, false) => None,
    };
    if args.out.is_none() && full_run {
        let count = |name: &str| results[name]["tracks"].as_array().map_or(0, |t| t.len());
        let (k, t) = (count("key"), count("tempo"));
        if !is_complete_run(k, t) {
            eprintln!(
                "error: found {k} key and {t} tempo tracks, expected {FULL_KEY_TRACKS} and \
                 {FULL_TEMPO_TRACKS}; not overwriting benchmarks/giantsteps. Re-run \
                 scripts/fetch_giantsteps.ps1, or pass --out DIR to write elsewhere."
            );
            std::process::exit(1);
        }
    }
    match out_dir {
        None => eprintln!("partial run: results not written (pass --out DIR to write them)"),
        Some(dir) => {
            fs::create_dir_all(&dir).expect("create output dir");
            let json_text = serde_json::to_string_pretty(&results).expect("serialize") + "\n";
            fs::write(dir.join("results.json"), json_text).expect("write results.json");
            fs::write(dir.join("RESULTS.md"), markdown).expect("write RESULTS.md");
            eprintln!("wrote {}", dir.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn experiment_names_map_to_configs() {
        assert!(experiment_config(None).is_ok());
        assert!(
            experiment_config(Some("key_ensemble"))
                .unwrap()
                .enable_key_ensemble
        );
        assert!(experiment_config(Some("nope")).is_err());
    }

    #[test]
    fn non_finite_annotations_are_rejected() {
        assert_eq!(parse_number("128.0\n"), Some(128.0));
        assert_eq!(parse_number("inf"), None);
        assert_eq!(parse_number("NaN"), None);
        assert_eq!(parse_number("x"), None);
    }

    #[test]
    fn only_a_full_run_overwrites_published_results() {
        assert!(is_complete_run(604, 664));
        assert!(!is_complete_run(604, 600));
        assert!(!is_complete_run(0, 664));
    }

    /// Writes `tsv` as an MTG Tempo annotation file in a fresh data folder.
    fn mtg_tempo_data(name: &str, tsv: &str) -> PathBuf {
        let data =
            std::env::temp_dir().join(format!("stratum-giantsteps-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(data.join("mtg-tempo")).unwrap();
        fs::write(data.join("mtg-tempo/giantsteps_mtg_tempo.tsv"), tsv).unwrap();
        data
    }

    #[test]
    fn mtg_tempo_annotations_are_parsed_and_sorted() {
        let data = mtg_tempo_data(
            "ok",
            "7217\t128\tFm\tProgressive House\r\n5061\t132.5\tEbm\tTrance\n\n9\t0\tC\tTechno\n",
        );
        let entries = mtg_tempo_entries(&data).unwrap();
        let _ = fs::remove_dir_all(&data);
        assert_eq!(
            entries,
            vec![
                ("5061".to_string(), Some(132.5), None),
                ("7217".to_string(), Some(128.0), None),
                // Tempo 0: kept, without a reference.
                ("9".to_string(), None, None),
            ]
        );
    }

    #[test]
    fn a_bad_mtg_tempo_line_is_an_error() {
        let data = mtg_tempo_data("bad", "5061\t132\tEbm\tTrance\n7217\tfast\tFm\tHouse\n");
        let result = mtg_tempo_entries(&data);
        let _ = fs::remove_dir_all(&data);
        assert!(result.unwrap_err().contains("bad line"));
    }
}
