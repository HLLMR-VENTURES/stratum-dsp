//! Beat-tracking benchmark on Ballroom (development) and GTZAN (test).
//!
//! Scores `analyze_bpm`'s beat grid against human beat and downbeat annotations, with
//! mir_eval-style metrics (`scoring.rs`). The annotation repositories declare no licence, so
//! per-track results are written only where `--out` points, never into the repository by
//! default. Run with `--help` for usage.

mod scoring;

use rayon::prelude::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;
use stratum_dsp::{analyze_bpm, AnalysisConfig};
use symphonia05::core::audio::SampleBuffer;
use symphonia05::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia05::core::errors::Error as SymError;
use symphonia05::core::formats::FormatOptions;
use symphonia05::core::io::MediaSourceStream;
use symphonia05::core::meta::MetadataOptions;
use symphonia05::core::probe::Hint;

#[derive(Clone, Copy, PartialEq)]
enum Dataset {
    Ballroom,
    Gtzan,
}

impl Dataset {
    fn name(self) -> &'static str {
        match self {
            Dataset::Ballroom => "ballroom",
            Dataset::Gtzan => "gtzan",
        }
    }
}

struct Args {
    data: PathBuf,
    datasets: Vec<Dataset>,
    limit: Option<usize>,
    jobs: usize,
    out: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        data: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".bench-data"),
        datasets: vec![Dataset::Ballroom],
        limit: None,
        jobs: std::thread::available_parallelism()
            .map(|n| n.get().saturating_sub(1).max(1))
            .unwrap_or(1),
        out: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--data" => args.data = PathBuf::from(value("--data")?),
            "--dataset" => {
                args.datasets = match value("--dataset")?.as_str() {
                    "ballroom" => vec![Dataset::Ballroom],
                    "gtzan" => vec![Dataset::Gtzan],
                    "all" => vec![Dataset::Ballroom, Dataset::Gtzan],
                    other => {
                        return Err(format!(
                            "unknown dataset {other:?} (ballroom, gtzan or all)"
                        ))
                    }
                }
            }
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
            "-h" | "--help" => {
                println!("{}", include_str!("usage.txt"));
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other:?}; see --help")),
        }
    }
    Ok(args)
}

/// Decodes a WAV file (or anything else Symphonia reads) to mono f32.
fn decode(path: &Path) -> Result<(Vec<f32>, u32), String> {
    let file = fs::File::open(path).map_err(|e| format!("open: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia05::default::get_probe()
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
    let mut decoder = symphonia05::default::get_codecs()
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
            // A skipped packet would shift every later sample earlier and misplace the beats
            // against the annotations, so fail the track instead.
            Err(SymError::DecodeError(e)) => return Err(format!("decode error in a packet: {e}")),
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
    Ok((mono, sample_rate.ok_or("unknown sample rate")?))
}

/// All files under `dir` (recursively) with extension `ext`.
fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk(&p, ext, out)?;
        } else if p.extension().is_some_and(|x| x == ext) {
            out.push(p);
        }
    }
    Ok(())
}

struct Entry {
    id: String,
    genre: String,
    audio: PathBuf,
    annotation: PathBuf,
}

fn stem(p: &Path) -> String {
    p.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn entries(data: &Path, ds: Dataset) -> Result<Vec<Entry>, String> {
    let root = data.join(ds.name());
    let fetch_hint = format!(
        "fetch it first: scripts\\fetch_beats.ps1 -Datasets {}",
        ds.name()
    );
    let mut audio = Vec::new();
    let ext = match ds {
        Dataset::Ballroom => "wav",
        Dataset::Gtzan => "wav",
    };
    walk(&root.join("audio"), ext, &mut audio).map_err(|e| format!("{e}; {fetch_hint}"))?;
    audio.sort();
    let mut out = Vec::new();
    let mut missing = 0;
    for a in audio {
        let s = stem(&a);
        let genre = a
            .parent()
            .and_then(|p| p.file_name())
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let annotation = match ds {
            // Albums-AnaBelen_Veneo-01.wav -> Albums-AnaBelen_Veneo-01.beats
            Dataset::Ballroom => root.join("annotations").join(format!("{s}.beats")),
            // blues.00000.wav -> beats/gtzan_blues_00000.beats
            Dataset::Gtzan => root
                .join("annotations")
                .join("beats")
                .join(format!("gtzan_{}.beats", s.replace('.', "_"))),
        };
        if annotation.exists() {
            out.push(Entry {
                id: s,
                genre,
                audio: a,
                annotation,
            });
        } else {
            missing += 1;
        }
    }
    if missing > 0 {
        eprintln!(
            "{}: {missing} audio files have no annotation, skipped",
            ds.name()
        );
    }
    Ok(out)
}

struct Row {
    id: String,
    genre: String,
    error: Option<String>,
    f: f64,
    cont: scoring::Continuity,
    downbeat_f: Option<f64>,
    bpm: f64,
    beats: Vec<f64>,
    downbeats: Vec<f64>,
    analysis_s: f64,
}

fn score(e: &Entry) -> Row {
    let fail = |error: String| Row {
        id: e.id.clone(),
        genre: e.genre.clone(),
        error: Some(error),
        f: 0.0,
        cont: scoring::continuity(&[], &[]),
        downbeat_f: None,
        bpm: 0.0,
        beats: vec![],
        downbeats: vec![],
        analysis_s: 0.0,
    };
    let text = match fs::read_to_string(&e.annotation) {
        Ok(t) => t,
        Err(err) => return fail(format!("annotation: {err}")),
    };
    let (ref_beats, ref_downbeats) = match scoring::parse_annotation(&text) {
        Ok(r) => r,
        Err(err) => return fail(format!("annotation: {err}")),
    };
    let (samples, sr) = match decode(&e.audio) {
        Ok(d) => d,
        Err(err) => return fail(format!("decode: {err}")),
    };
    let t0 = Instant::now();
    let result = analyze_bpm(&samples, sr, &AnalysisConfig::default());
    let analysis_s = t0.elapsed().as_secs_f64();
    // A failed analysis scores 0, like an empty grid: it is the library's result on this track.
    let (est_beats, est_downbeats, bpm) = match result {
        Ok(r) => (
            r.beat_grid
                .beats
                .iter()
                .map(|&b| b as f64)
                .collect::<Vec<_>>(),
            r.beat_grid
                .downbeats
                .iter()
                .map(|&b| b as f64)
                .collect::<Vec<_>>(),
            r.bpm as f64,
        ),
        Err(_) => (vec![], vec![], 0.0),
    };
    let rb = scoring::trim(&ref_beats);
    let eb = scoring::trim(&est_beats);
    let downbeat_f = (!ref_downbeats.is_empty()).then(|| {
        scoring::f_measure(
            &scoring::trim(&ref_downbeats),
            &scoring::trim(&est_downbeats),
            scoring::F_MEASURE_WINDOW,
        )
    });
    Row {
        id: e.id.clone(),
        genre: e.genre.clone(),
        error: None,
        f: scoring::f_measure(&rb, &eb, scoring::F_MEASURE_WINDOW),
        cont: scoring::continuity(&rb, &eb),
        downbeat_f,
        bpm,
        beats: est_beats
            .iter()
            .map(|b| (b * 1000.0).round() / 1000.0)
            .collect(),
        downbeats: est_downbeats
            .iter()
            .map(|b| (b * 1000.0).round() / 1000.0)
            .collect(),
        analysis_s,
    }
}

fn mean(v: impl Iterator<Item = f64>) -> f64 {
    let (s, n) = v.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    if n == 0 {
        0.0
    } else {
        s / n as f64
    }
}

fn pct3(x: f64) -> f64 {
    (x * 100_000.0).round() / 1000.0
}

fn summarize(rows: &[&Row]) -> Value {
    let ok: Vec<&&Row> = rows.iter().filter(|r| r.error.is_none()).collect();
    let db: Vec<f64> = ok.iter().filter_map(|r| r.downbeat_f).collect();
    json!({
        "tracks": ok.len(),
        "f_measure": pct3(mean(ok.iter().map(|r| r.f))),
        "cml_c": pct3(mean(ok.iter().map(|r| r.cont.cml_c))),
        "cml_t": pct3(mean(ok.iter().map(|r| r.cont.cml_t))),
        "aml_c": pct3(mean(ok.iter().map(|r| r.cont.aml_c))),
        "aml_t": pct3(mean(ok.iter().map(|r| r.cont.aml_t))),
        "downbeat_f_measure": pct3(mean(db.iter().copied())),
    })
}

fn run(args: &Args, ds: Dataset) -> Result<Value, String> {
    let mut list = entries(&args.data, ds)?;
    if let Some(n) = args.limit {
        list.truncate(n);
    }
    eprintln!("{}: {} tracks", ds.name(), list.len());
    let t0 = Instant::now();
    let rows: Vec<Row> = list.par_iter().map(score).collect();
    let wall = t0.elapsed().as_secs_f64();
    let errors: Vec<Value> = rows
        .iter()
        .filter_map(|r| r.error.as_ref().map(|e| json!({"id": r.id, "error": e})))
        .collect();
    let mut by_genre: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for r in &rows {
        by_genre.entry(r.genre.as_str()).or_default().push(r);
    }
    let all: Vec<&Row> = rows.iter().collect();
    let mut times: Vec<f64> = rows
        .iter()
        .filter(|r| r.error.is_none())
        .map(|r| r.analysis_s)
        .collect();
    times.sort_by(f64::total_cmp);
    let median_ms = times
        .get(times.len() / 2)
        .map_or(0.0, |t| (t * 1000.0).round());
    Ok(json!({
        "summary": summarize(&all),
        "by_genre": by_genre.iter().map(|(g, r)| (g.to_string(), summarize(r))).collect::<BTreeMap<_, _>>(),
        "errors": errors,
        "median_analysis_ms": median_ms,
        "wall_seconds": (wall * 10.0).round() / 10.0,
        "tracks": rows.iter().map(|r| json!({
            "id": r.id, "genre": r.genre, "bpm": (r.bpm * 100.0).round() / 100.0,
            "f": (r.f * 1000.0).round() / 1000.0,
            "cml_t": (r.cont.cml_t * 1000.0).round() / 1000.0,
            "aml_t": (r.cont.aml_t * 1000.0).round() / 1000.0,
            "downbeat_f": r.downbeat_f.map(|x| (x * 1000.0).round() / 1000.0),
            "beats": r.beats,
            "downbeats": r.downbeats,
        })).collect::<Vec<_>>(),
    }))
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    rayon::ThreadPoolBuilder::new()
        .num_threads(args.jobs)
        .build_global()
        .expect("thread pool");
    let mut results = serde_json::Map::new();
    for &ds in &args.datasets {
        match run(&args, ds) {
            Ok(v) => {
                println!("{}: {}", ds.name(), v["summary"]);
                for (g, s) in v["by_genre"].as_object().into_iter().flatten() {
                    println!(
                        "  {g:<16} F {:>6}  AMLt {:>6}  tracks {}",
                        s["f_measure"], s["aml_t"], s["tracks"]
                    );
                }
                let n_err = v["errors"].as_array().map_or(0, |e| e.len());
                if n_err > 0 {
                    println!("  {n_err} tracks could not be scored: {}", v["errors"]);
                }
                println!(
                    "  median analysis {} ms, wall {} s",
                    v["median_analysis_ms"], v["wall_seconds"]
                );
                results.insert(ds.name().to_string(), v);
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(dir) = &args.out {
        let doc = json!({
            "stratum_dsp_version": env!("CARGO_PKG_VERSION"),
            "results": Value::Object(results),
        });
        fs::create_dir_all(dir).expect("create --out directory");
        let path = dir.join("beats.json");
        fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).expect("write results");
        eprintln!("wrote {}", path.display());
    }
}
