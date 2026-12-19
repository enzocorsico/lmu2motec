# lmu2motec

`lmu2motec` converts Le Mans Ultimate telemetry recordings (`.duckdb`) into
MoTeC Logged Data files (`.ld`) that can be opened in MoTeC i2.

The application provides a simple graphical interface and can export one MoTeC
file per completed lap, all completed laps in one file, or one specific lap.
All supported telemetry channels are included automatically.

## Download

Download the latest executable for your operating system from the
[GitHub Releases](../../releases) page.

No command-line interface or development environment is required.
The corresponding source code for each executable is available from the
source archives attached automatically to the same tagged release.

## LMU 1.5 compatibility

**lmu2motec 1.5.0 supports LMU 1.5.** This release aligns the converter's
version with the game. Like 0.1.4, it automatically exports supported channels
when present in a recording, including engine torque, tyre surface temperatures
and suspension forces.

### Regenerate the telemetry configuration

If you upgraded LMU and the new channels are missing, the game may still be
using an older `config.json`. To regenerate it with the current defaults, follow
these steps.

1. Close Le Mans Ultimate.
2. In Steam, right-click **Le Mans Ultimate** and select **Manage** →
   **Browse local files**.
3. Open `UserData/Telemetry` and rename `config.json` to `config.json.bak` to
   keep a backup. Leave your `.duckdb` recordings in place.
4. Restart LMU, enable [telemetry recording](https://guide.lemansultimate.com/hc/en-gb/articles/14524956311695-Telemetry-Recording)
   and drive at least one complete lap.
5. Check that LMU created a new `config.json` in the same folder. Convert the
   new `.duckdb` file and look for channels such as `EngineTorque` and
   `Susp Force FL` in MoTeC i2.

Only new recordings can contain the additional data. Re-exporting an older
recording cannot recover channels that LMU did not record. If you customized
sampling frequencies, reapply those settings to the new file with LMU closed.

## How to use

1. Open `lmu2motec`.
2. Select the folder containing your LMU `.duckdb` telemetry files.
3. Select one or more recordings from the list.
4. Choose an output folder.
5. Choose an export mode and, when needed, a lap number.
6. Optionally enable the LMU car setup (`.svm`) export.
7. Click **Convert selected**.

Each recording gets its own subfolder in the selected output folder. Depending
on the selected mode, it contains one `.ld` file per lap, a single `.ld` file
with all completed laps, or only the requested lap.

In specific-lap mode, lap 1 is the outlap, lap 2 is the first timed lap, and so
on, matching the lap order shown by MoTeC.

Each `.ld` export includes a matching `.ldx` sidecar containing the event,
venue and track length details used by MoTeC i2. Combined exports also store the
lap beacons in this file so MoTeC can split the single telemetry file into laps.
Keep each `.ld` and `.ldx` pair together when moving or sharing an export.

When the setup option is enabled and the recording contains `CarSetup`
metadata, a matching `.svm` file is created in the recording output folder. It
can be imported directly in LMU. This option is disabled by default.

You can stop a conversion at any time. The current `.ld` file will be completed
before the remaining laps are skipped.

### Missing car setup file

If setup export is enabled but no `.svm` file appears, the game language may
affect whether LMU records the setup. Try switching LMU to **English** before
recording a new session, then convert the new `.duckdb` file.

## Opening files in MoTeC i2

Open a generated `.ld` file in MoTeC i2 and add the channels you want to inspect
to a Time/Distance Graph, such as:

- `Ground Speed`
- `Engine RPM`
- `Throttle Pos`
- `Brake Pos`

Use time mode when viewing the current per-lap exports.

## Notes

- The final incomplete lap of a recording is not exported.
- Invalidated LMU laps are currently exported like other completed laps.
- All supported telemetry channels are exported automatically.
- The application remembers the last selected source and output folders.
- Car setup export is available only for recordings containing `CarSetup`
  metadata.

## Licenses

`lmu2motec` is free software released under the
[GNU General Public License version 3 only](LICENSE).

Copyright (C) 2026 Enzo CORSICO.

You may use, study, modify, and redistribute the application under the terms
of that license. Distributed modified versions must remain under GPLv3 and
provide their corresponding source code. The application is provided without
any warranty, to the extent permitted by law.

Third-party license information for Slint and DuckDB is available in
[THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
