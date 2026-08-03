use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::lmu::LmuDatabase;
use crate::motec::{LdMetadata, LdWriter, validate_ld_file, write_ldx};
use crate::telemetry::{EventSampling, build_lap_session};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExportMode {
    #[default]
    PerLap,
    Combined,
    SingleLap(u16),
}

#[derive(Clone, Copy, Debug)]
pub struct ConvertOptions {
    pub export_mode: ExportMode,
    pub export_setup: bool,
    pub include_partial: bool,
    pub event_frequency: u16,
    pub validate: bool,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            export_mode: ExportMode::PerLap,
            export_setup: false,
            include_partial: false,
            event_frequency: 100,
            validate: true,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConversionSummary {
    pub generated_count: usize,
    pub exported_lap_count: usize,
    pub setup_exported: bool,
    pub cancelled: bool,
}

pub fn convert_file_with_progress(
    input: &Path,
    output: &Path,
    options: ConvertOptions,
    mut on_file_started: impl FnMut(&Path),
    mut cancellation_requested: impl FnMut() -> bool,
) -> Result<ConversionSummary> {
    if options.event_frequency == 0 {
        bail!("event frequency must be greater than zero");
    }

    let database = LmuDatabase::open(input)?;
    let overview = database.overview()?;
    let venue_length_mm = database.estimate_venue_length_mm(&overview)?;
    let event_sampling = EventSampling {
        frequency: options.event_frequency,
    };
    let requested_lap = match options.export_mode {
        ExportMode::SingleLap(number) => Some(number),
        ExportMode::PerLap | ExportMode::Combined => None,
    };
    let combined_inlap_timebase = combined_inlap_timebase(
        &overview.laps,
        options.include_partial,
        event_sampling.frequency,
    );
    let laps = select_laps(&overview.laps, requested_lap, options.include_partial);

    if laps.is_empty() {
        if let Some(number) = requested_lap {
            bail!("lap {number} was not found, or it is partial");
        }
        bail!("no complete laps found");
    }

    let output_is_file = output
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ld"));
    if output_is_file {
        if let Some(parent) = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
    } else {
        std::fs::create_dir_all(output)
            .with_context(|| format!("failed to create {}", output.display()))?;
    }

    let exported_lap_count = laps.len();

    if options.export_mode == ExportMode::Combined {
        if cancellation_requested() {
            return Ok(ConversionSummary {
                generated_count: 0,
                exported_lap_count: 0,
                setup_exported: false,
                cancelled: true,
            });
        }
        let destination = if output_is_file {
            output.to_path_buf()
        } else {
            output.join(combined_output_name(&overview.metadata.track_name()))
        };
        on_file_started(&destination);
        let first = laps.first().expect("laps were checked above");
        let last = laps.last().expect("laps were checked above");
        let combined_lap = crate::lmu::Lap {
            number: first.number,
            start_ts: first.start_ts,
            end_ts: last.end_ts,
            official_duration: None,
            complete: last.complete,
        };
        let timebase = combined_session_timebase(&laps);
        let session_lap = standalone_session_lap(&combined_lap, timebase);
        let mut session = build_lap_session(&database, &overview, &session_lap, event_sampling)?;
        if let Some(timebase) = timebase {
            fit_channels_to_duration(&mut session.channels, timebase);
        }
        let metadata = LdMetadata::from_lmu_laps(&overview.metadata, first.number, last.number);
        write_ld_safely(&destination, &metadata, &session.channels, options.validate)?;
        write_ldx(
            &destination,
            &laps,
            &metadata.event_name,
            &metadata.venue,
            venue_length_mm,
        )?;
        let setup_exported = export_setup_if_requested(
            input,
            output,
            &overview.metadata,
            options.export_setup,
            &mut on_file_started,
        )?;
        return Ok(ConversionSummary {
            generated_count: 1,
            exported_lap_count,
            setup_exported,
            cancelled: false,
        });
    }

    let mut laps = laps.into_iter().peekable();
    let mut generated_count = 0usize;
    let mut cancelled = false;
    while let Some(lap) = laps.next() {
        if cancellation_requested() {
            cancelled = true;
            break;
        }

        let export_lap_number = match options.export_mode {
            ExportMode::SingleLap(number) => number,
            ExportMode::PerLap | ExportMode::Combined => lap.number,
        };
        let destination = if output_is_file {
            output.to_path_buf()
        } else {
            output.join(output_name(
                &overview.metadata.track_name(),
                export_lap_number,
            ))
        };
        on_file_started(&destination);
        let timebase = combined_inlap_timebase
            .filter(|(start_ts, _)| *start_ts == lap.start_ts)
            .map(|(_, timebase)| timebase)
            .or_else(|| standalone_timebase(&lap));
        let session_lap = standalone_session_lap(&lap, timebase);
        let mut session = build_lap_session(&database, &overview, &session_lap, event_sampling)?;
        if let Some(timebase) = timebase {
            fit_channels_to_duration(&mut session.channels, timebase);
        }
        let metadata = LdMetadata::from_lmu(&overview.metadata, export_lap_number);
        write_ld_safely(&destination, &metadata, &session.channels, options.validate)?;
        write_ldx(
            &destination,
            std::slice::from_ref(&lap),
            &metadata.event_name,
            &metadata.venue,
            venue_length_mm,
        )?;
        generated_count += 1;

        if laps.peek().is_some() && cancellation_requested() {
            cancelled = true;
            break;
        }
    }

    let setup_exported = if cancelled {
        false
    } else {
        export_setup_if_requested(
            input,
            output,
            &overview.metadata,
            options.export_setup,
            &mut on_file_started,
        )?
    };

    Ok(ConversionSummary {
        generated_count,
        exported_lap_count: generated_count,
        setup_exported,
        cancelled,
    })
}

fn standalone_duration(lap: &crate::lmu::Lap) -> Option<f64> {
    lap.official_duration
        .or_else(|| (lap.number == 0).then_some((lap.end_ts - lap.start_ts).max(0.0)))
}

#[derive(Clone, Copy, Debug)]
struct StandaloneTimebase {
    ticks: usize,
    frequency: u16,
}

fn standalone_timebase(lap: &crate::lmu::Lap) -> Option<StandaloneTimebase> {
    standalone_duration(lap).map(|duration| {
        let frequency = if lap.number == 0 { 2_000 } else { 1_000 };
        let ticks = if lap.number == 0 {
            // The outlap boundary is sourced from half-millisecond LMU
            // timestamps and should be preserved exactly.
            (duration * f64::from(frequency)).round()
        } else {
            // MoTeC displays beacon-to-beacon lap durations by truncating
            // sub-millisecond fractions. The beacon itself is first rounded
            // to the nearest microsecond, so use the exact same two steps.
            (seconds_to_microseconds(duration) / 1_000) as f64
        };
        StandaloneTimebase {
            ticks: ticks.max(1.0) as usize,
            frequency,
        }
    })
}

fn combined_session_timebase(laps: &[crate::lmu::Lap]) -> Option<StandaloneTimebase> {
    (laps.len() == 1)
        .then(|| laps.first())
        .flatten()
        .and_then(standalone_timebase)
}

fn standalone_session_lap(
    lap: &crate::lmu::Lap,
    timebase: Option<StandaloneTimebase>,
) -> crate::lmu::Lap {
    let mut session_lap = lap.clone();
    if let Some(timebase) = timebase {
        let duration = timebase.ticks as f64 / f64::from(timebase.frequency);
        session_lap.end_ts = session_lap.end_ts.max(session_lap.start_ts + duration);
    }
    session_lap
}

fn combined_inlap_timebase(
    laps: &[crate::lmu::Lap],
    include_partial: bool,
    event_frequency: u16,
) -> Option<(f64, StandaloneTimebase)> {
    let exported = select_laps(laps, None, include_partial);
    let first = exported.first()?;
    let last = exported.last()?;
    if exported.len() < 2 {
        return None;
    }

    let elapsed_microseconds = exported
        .windows(2)
        .map(|pair| {
            let lap = &pair[0];
            let next = &pair[1];
            seconds_to_microseconds(
                lap.official_duration
                    .unwrap_or(next.start_ts - lap.start_ts),
            )
        })
        .sum::<u64>();
    let raw_duration = (last.end_ts - first.start_ts).max(0.0);
    let event_sample_count = (raw_duration * f64::from(event_frequency)).ceil();
    let end_microseconds = seconds_to_microseconds(event_sample_count / f64::from(event_frequency));
    let inlap_microseconds = end_microseconds.saturating_sub(elapsed_microseconds);

    Some((
        last.start_ts,
        StandaloneTimebase {
            ticks: usize::try_from(inlap_microseconds / 1_000)
                .unwrap_or(usize::MAX)
                .max(1),
            frequency: 1_000,
        },
    ))
}

fn seconds_to_microseconds(seconds: f64) -> u64 {
    (seconds * 1_000_000.0).round().max(0.0) as u64
}

fn fit_channels_to_duration(
    channels: &mut [crate::telemetry::TelemetryChannel],
    timebase: StandaloneTimebase,
) {
    for channel in channels.iter_mut() {
        let numerator = timebase
            .ticks
            .saturating_mul(usize::from(channel.frequency));
        let denominator = usize::from(timebase.frequency);
        let maximum_count = numerator.saturating_add(denominator.saturating_sub(1)) / denominator;
        channel.values.truncate(maximum_count.max(1));
    }

    if let Some(lap_channel) = channels.iter_mut().find(|channel| channel.name == "Lap") {
        let source_frequency = usize::from(lap_channel.frequency);
        let source = lap_channel.values.clone();
        lap_channel.frequency = timebase.frequency;
        lap_channel.values = (0..timebase.ticks)
            .map(|index| {
                let source_index = (index.saturating_mul(source_frequency)
                    / usize::from(timebase.frequency))
                .min(source.len().saturating_sub(1));
                source.get(source_index).copied().unwrap_or(0.0)
            })
            .collect();
    }
}

fn select_laps(
    laps: &[crate::lmu::Lap],
    requested_lap: Option<u16>,
    include_partial: bool,
) -> Vec<crate::lmu::Lap> {
    laps.iter()
        .enumerate()
        .filter(|(index, _)| requested_lap.is_none_or(|number| usize::from(number) == index + 1))
        .map(|(_, lap)| lap)
        .filter(|lap| lap.complete || include_partial)
        .cloned()
        .collect()
}

fn export_setup_if_requested(
    input: &Path,
    output: &Path,
    metadata: &crate::lmu::LmuMetadata,
    requested: bool,
    on_file_started: &mut impl FnMut(&Path),
) -> Result<bool> {
    if !requested || metadata.get("CarSetup").trim().is_empty() {
        return Ok(false);
    }
    let destination = setup_output_path(input, output);
    on_file_started(&destination);
    crate::car_setup::export(metadata, &destination)
}

fn setup_output_path(input: &Path, output: &Path) -> PathBuf {
    if output
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ld"))
    {
        return output.with_extension("svm");
    }

    let mut filename = input
        .file_name()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("setup.duckdb"));
    filename.set_extension("svm");
    output.join(filename)
}

fn write_ld_safely(
    destination: &Path,
    metadata: &LdMetadata,
    channels: &[crate::telemetry::TelemetryChannel],
    validate: bool,
) -> Result<()> {
    let temporary = temporary_path(destination);
    if temporary.exists() {
        std::fs::remove_file(&temporary)
            .with_context(|| format!("failed to remove stale {}", temporary.display()))?;
    }

    let result = (|| {
        LdWriter::write(&temporary, metadata, channels)?;
        if validate {
            validate_ld_file(&temporary)?;
        }
        if destination.exists() {
            std::fs::remove_file(destination)
                .with_context(|| format!("failed to replace {}", destination.display()))?;
        }
        std::fs::rename(&temporary, destination).with_context(|| {
            format!(
                "failed to move {} to {}",
                temporary.display(),
                destination.display()
            )
        })
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn temporary_path(destination: &Path) -> PathBuf {
    let mut name = OsString::from(destination.as_os_str());
    name.push(".tmp");
    PathBuf::from(name)
}

pub fn output_name(track_name: &str, lap_number: u16) -> String {
    format!("{}_lap_{lap_number}.ld", output_stem(track_name))
}

pub fn combined_output_name(track_name: &str) -> String {
    format!("{}_all_laps.ld", output_stem(track_name))
}

fn output_stem(track_name: &str) -> String {
    track_name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn export_names_distinguish_per_lap_and_combined_files() {
        assert_eq!(output_name("Le Mans / 24h", 7), "Le_Mans___24h_lap_7.ld");
        assert_eq!(
            combined_output_name("Le Mans / 24h"),
            "Le_Mans___24h_all_laps.ld"
        );
    }

    #[test]
    fn specific_lap_one_selects_the_outlap() {
        let laps = vec![lap(0), lap(1), lap(2)];

        let selected = select_laps(&laps, Some(1), false);

        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].number, 0);
    }

    #[test]
    fn specific_lap_two_selects_the_first_timed_lap() {
        let laps = vec![lap(0), lap(1), lap(2)];

        let selected = select_laps(&laps, Some(2), false);

        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].number, 1);
    }

    #[test]
    fn standalone_outlap_data_keeps_its_exact_half_millisecond_duration() {
        let outlap = crate::lmu::Lap {
            number: 0,
            start_ts: 38.0675,
            end_ts: 243.36,
            official_duration: None,
            complete: true,
        };

        let session_lap = standalone_session_lap(&outlap, standalone_timebase(&outlap));

        assert_eq!(session_lap.end_ts, 243.36);
    }

    #[test]
    fn standalone_channels_end_exactly_on_the_millisecond_timebase() {
        let mut channels = vec![
            crate::telemetry::TelemetryChannel {
                name: "Speed".to_owned(),
                short_name: "SPD".to_owned(),
                unit: "km/h".to_owned(),
                frequency: 10,
                values: vec![1.0; 14],
            },
            crate::telemetry::TelemetryChannel {
                name: "Lap".to_owned(),
                short_name: "LAP".to_owned(),
                unit: String::new(),
                frequency: 100,
                values: vec![0.0; 126],
            },
        ];

        fit_channels_to_duration(
            &mut channels,
            StandaloneTimebase {
                ticks: 1_250,
                frequency: 1_000,
            },
        );

        assert_eq!(channels[0].values.len(), 13);
        assert_eq!(channels[1].frequency, 1_000);
        assert_eq!(channels[1].values.len(), 1_250);
    }

    #[test]
    fn standalone_outlap_uses_half_millisecond_timebase() {
        let outlap = crate::lmu::Lap {
            number: 0,
            start_ts: 38.0675,
            end_ts: 243.36,
            official_duration: None,
            complete: true,
        };

        let timebase = standalone_timebase(&outlap).unwrap();

        assert_eq!(timebase.frequency, 2_000);
        assert_eq!(timebase.ticks, 410_585);
    }

    #[test]
    fn standalone_timed_lap_truncates_like_combined_motec_display() {
        let timed_lap = crate::lmu::Lap {
            number: 3,
            start_ts: 438.78,
            end_ts: 534.42,
            official_duration: Some(95.6298828125),
            complete: true,
        };

        let timebase = standalone_timebase(&timed_lap).unwrap();

        assert_eq!(timebase.frequency, 1_000);
        assert_eq!(timebase.ticks, 95_629);
    }

    #[test]
    fn standalone_timed_lap_matches_beacon_rounding_at_millisecond_boundary() {
        let timed_lap = crate::lmu::Lap {
            number: 3,
            start_ts: 0.0,
            end_ts: 94.30,
            official_duration: Some(94.2969996),
            complete: true,
        };

        let timebase = standalone_timebase(&timed_lap).unwrap();

        assert_eq!(timebase.frequency, 1_000);
        assert_eq!(timebase.ticks, 94_297);
    }

    #[test]
    fn single_combined_outlap_can_use_the_precise_standalone_timebase() {
        let outlap = crate::lmu::Lap {
            number: 0,
            start_ts: 13.295,
            end_ts: 110.240,
            official_duration: None,
            complete: true,
        };

        let timebase = combined_session_timebase(std::slice::from_ref(&outlap)).unwrap();

        assert_eq!(timebase.frequency, 2_000);
        assert_eq!(timebase.ticks, 193_890);
    }

    #[test]
    fn standalone_inlap_matches_combined_end_minus_last_beacon() {
        let laps = vec![
            crate::lmu::Lap {
                number: 0,
                start_ts: 38.0675,
                end_ts: 243.36,
                official_duration: None,
                complete: true,
            },
            crate::lmu::Lap {
                number: 1,
                start_ts: 243.36,
                end_ts: 341.42,
                official_duration: Some(98.05760192871094),
                complete: true,
            },
            crate::lmu::Lap {
                number: 2,
                start_ts: 341.42,
                end_ts: 438.78,
                official_duration: None,
                complete: true,
            },
        ];

        let (start_ts, timebase) = combined_inlap_timebase(&laps, false, 100).unwrap();

        assert_eq!(start_ts, 341.42);
        assert_eq!(timebase.frequency, 1_000);
        assert_eq!(timebase.ticks, 97_369);
    }

    #[test]
    fn failed_ld_write_preserves_existing_destination() {
        let directory = tempdir().unwrap();
        let destination = directory.path().join("existing.ld");
        std::fs::write(&destination, b"existing data").unwrap();
        let metadata = LdMetadata {
            timestamp: Utc::now(),
            driver: String::new(),
            vehicle: String::new(),
            venue: String::new(),
            short_comment: String::new(),
            event_name: String::new(),
            event_session: String::new(),
            event_comment: String::new(),
            vehicle_id: String::new(),
            vehicle_type: String::new(),
        };

        let result = write_ld_safely(&destination, &metadata, &[], true);

        assert!(result.is_err());
        assert_eq!(std::fs::read(&destination).unwrap(), b"existing data");
        assert!(!temporary_path(&destination).exists());
    }

    fn lap(number: u16) -> crate::lmu::Lap {
        crate::lmu::Lap {
            number,
            start_ts: f64::from(number),
            end_ts: f64::from(number + 1),
            official_duration: None,
            complete: true,
        }
    }
}
