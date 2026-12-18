<!-- Rust-TOPS adoption record (PROTOCOL.md §14.4). `cargo tops init` fills
the marks in double braces from the rust-tops.yaml it writes. Keep this file
current by hand: one row per rust-tops.yaml, every exemption in force, every
deviation. -->
# Rust-TOPS adoption record

This repository adopts the Rust-TOPS protocol from
[Hedronite/rust-tops](https://github.com/Hedronite/rust-tops).

| Item | Value |
| --- | --- |
| Protocol version | {{protocol}} |
| Spec | <https://github.com/Hedronite/rust-tops/blob/v{{cargo_tops}}/PROTOCOL.md> |
| cargo-tops | {{cargo_tops}} (`cargo install cargo-tops --version {{cargo_tops}} --locked`) |

## Crates and thresholds

One row per `rust-tops.yaml`. The numbers are that file's `gates`.

| Crate | Class | Instance | Line % | Region % | Per-file line % | CRAP agent | CRAP human |
| --- | --- | --- | --- | --- | --- | --- | --- |
| {{crate}} | {{class}} | `rust-tops.yaml` | {{line}} | {{region}} | {{per_file}} | {{agent}} | {{human}} |

## Run the gate locally

Run from the repository root:

```sh
{{commands}}
```

The gate fails when coverage is under a floor above, when a new production
function's CRAP is over the agent threshold, or when an existing function's
CRAP rises (PROTOCOL.md §2.1, §7.5, §16).

## CRAP baseline

{{baseline_section}}

## Exemptions in force

Copy each `exemptions` entry of each `rust-tops.yaml` here.

| Path | Symbol | Layer | Reason | Owner | Expires |
| --- | --- | --- | --- | --- | --- |
{{exemptions_section}}

## Known deviations

None recorded.
