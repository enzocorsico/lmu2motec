use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::lmu::Lap;

pub fn write_ldx(
    ld_path: &Path,
    laps: &[Lap],
    event: &str,
    venue: &str,
    venue_length_mm: Option<u32>,
) -> Result<()> {
    let destination = ld_path.with_extension("ldx");
    let temporary = temporary_path(&destination);
    let contents = ldx_xml(laps, event, venue, venue_length_mm);

    if temporary.exists() {
        std::fs::remove_file(&temporary)
            .with_context(|| format!("failed to remove stale {}", temporary.display()))?;
    }

    let result = (|| {
        std::fs::write(&temporary, contents)
            .with_context(|| format!("failed to write {}", temporary.display()))?;
        if destination.exists() {
            std::fs::remove_file(&destination)
                .with_context(|| format!("failed to replace {}", destination.display()))?;
        }
        std::fs::rename(&temporary, &destination).with_context(|| {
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

fn ldx_xml(laps: &[Lap], event: &str, venue: &str, venue_length_mm: Option<u32>) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <LDXFile Version=\"1.6\" Locale=\"English\">\n\
         <Layers>\n\
         <Layer>\n\
         <MarkerBlock>\n\
         <MarkerGroup Name=\"Beacons\" Index=\"3\">\n",
    );

    if laps.len() > 1 {
        let mut elapsed_microseconds = 0u64;
        for (index, pair) in laps.windows(2).enumerate() {
            let lap = &pair[0];
            let next = &pair[1];
            // `Lap` event timestamps are quantized to LMU's telemetry update
            // interval. Use the official completed lap time when available so
            // MoTeC's beacon-to-beacon lap times retain millisecond precision.
            let lap_microseconds = microseconds(
                lap.official_duration
                    .unwrap_or(next.start_ts - lap.start_ts),
            );
            elapsed_microseconds = elapsed_microseconds.saturating_add(lap_microseconds);
            write_beacon(&mut xml, index + 1, elapsed_microseconds);
        }
    }

    write!(
        xml,
        "</MarkerGroup>\n\
         </MarkerBlock>\n\
         <RangeBlock/>\n\
         </Layer>\n\
         <Details>\n\
         <String Id=\"Event\" Value=\"{}\"/>\n\
         <String Id=\"Venue\" Value=\"{}\"/>\n",
        escape_xml_attribute(event),
        escape_xml_attribute(venue)
    )
    .expect("writing to a string cannot fail");
    if let Some(length) = venue_length_mm {
        writeln!(
            xml,
            "<Numeric Id=\"Venue Length\" Value=\"{}\" Unit=\"m\" DPS=\"1\"/>",
            metres_text(length)
        )
        .expect("writing to a string cannot fail");
    }
    write!(
        xml,
        "<String Id=\"Total Laps\" Value=\"{}\"/>\n\
         </Details>\n\
         </Layers>\n\
         </LDXFile>\n",
        laps.len()
    )
    .expect("writing to a string cannot fail");
    xml
}

fn microseconds(seconds: f64) -> u64 {
    (seconds * 1_000_000.0).round().max(0.0) as u64
}

fn write_beacon(xml: &mut String, index: usize, elapsed_microseconds: u64) {
    writeln!(
        xml,
        "<Marker Version=\"100\" ClassName=\"BCN\" Name=\"Manual.{index}\" Flags=\"77\" Time=\"{elapsed_microseconds}.000000\"/>"
    )
    .expect("writing to a string cannot fail");
}

fn metres_text(millimetres: u32) -> String {
    let metres = millimetres / 1_000;
    let remainder = millimetres % 1_000;
    if remainder == 0 {
        metres.to_string()
    } else {
        format!("{metres}.{remainder:03}")
            .trim_end_matches('0')
            .to_owned()
    }
}

fn escape_xml_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn temporary_path(destination: &Path) -> PathBuf {
    destination.with_extension("ldx.tmp")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combined_session_creates_beacons_between_laps() {
        let laps = vec![
            lap(0, 10.0, 110.0, None),
            lap(1, 110.0, 230.5, Some(120.4976)),
            lap(2, 230.5, 340.0, Some(109.4873)),
        ];

        let xml = ldx_xml(
            &laps,
            "Algarve International Circuit",
            "Algarve International Circuit",
            Some(4_653_000),
        );

        assert!(xml.contains("Name=\"Manual.1\" Flags=\"77\" Time=\"100000000.000000\""));
        assert!(xml.contains("Name=\"Manual.2\" Flags=\"77\" Time=\"220497600.000000\""));
        assert!(xml.contains("Id=\"Total Laps\" Value=\"3\""));
        assert!(xml.contains("<String Id=\"Event\" Value=\"Algarve International Circuit\"/>"));
        assert!(xml.contains("<String Id=\"Venue\" Value=\"Algarve International Circuit\"/>"));
        assert!(xml.contains("<Numeric Id=\"Venue Length\" Value=\"4653\" Unit=\"m\" DPS=\"1\"/>"));
        assert_eq!(xml.matches("ClassName=\"BCN\"").count(), 2);
    }

    #[test]
    fn details_escape_xml_and_keep_sub_metre_precision() {
        let xml = ldx_xml(
            &[lap(1, 0.0, 1.0, Some(1.0))],
            "A & B",
            "Test <Short>",
            Some(4_653_125),
        );

        assert!(xml.contains("Value=\"A &amp; B\""));
        assert!(xml.contains("Value=\"Test &lt;Short&gt;\""));
        assert!(xml.contains("Value=\"4653.125\" Unit=\"m\" DPS=\"1\""));
    }

    #[test]
    fn standalone_timed_lap_has_no_zero_length_outlap_or_inlap() {
        let xml = ldx_xml(
            &[lap(1, 100.0, 198.06, Some(98.05760192871094))],
            "Event",
            "Venue",
            None,
        );

        assert_eq!(xml.matches("ClassName=\"BCN\"").count(), 0);
    }

    #[test]
    fn standalone_outlap_has_no_beacon_or_following_inlap() {
        let xml = ldx_xml(&[lap(0, 38.0675, 243.36, None)], "Event", "Venue", None);

        assert_eq!(xml.matches("ClassName=\"BCN\"").count(), 0);
    }

    fn lap(number: u16, start_ts: f64, end_ts: f64, official_duration: Option<f64>) -> Lap {
        Lap {
            number,
            start_ts,
            end_ts,
            official_duration,
            complete: true,
        }
    }
}
