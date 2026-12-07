# Adopt the rust-tops floor

Floor for a workspace that adopts protocol 1.5.0 with `cargo-tops` 0.6.0. Coverage, CRAP, mutants, and the `laws` layer stay optional.

## Floor

These five are mandatory CI jobs:

1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets --all-features -- -D warnings` (the deny flag is on the clippy command, not `RUSTFLAGS`)
3. `cargo deny check`
4. `cargo nextest run --workspace --all-features --profile ci`
5. an MSRV job that installs this repo's toolchain and runs `cargo check --workspace --all-features --locked`

## Opt-in layers

Coverage, CRAP, mutants, and the `laws` layer are advisory. Do not add a line floor, a CRAP threshold, or a mutation kill-rate gate. A job that only checks a report file is nonempty may stay. Do not add `--fail-under-lines`.

`cargo tops gate` enforces the `gates.coverage` floors and the CRAP threshold of `rust-tops.yaml` whenever the `coverage` or `crap` layer is enabled. `cargo tops init` writes both enabled, with `enforce: ratchet`. To keep a layer advisory, set it `enabled: false`. To turn it on, run `cargo tops gate`, then `cargo tops baseline --init`, and commit `rust-tops-baseline.json` (PROTOCOL.md §2.3, §16.1).

Do not enable the `laws` layer. Plain `cargo tops init` writes it disabled; do not pass `--laws`. Do not run `init` at the root of a multi-class workspace. If a crate file already has `laws`, leave `enabled: false`.

## Class map

One `rust-tops.yaml` per crate, protocol 1.5.0, beside that crate. The repo root keeps one `RUST-TOPS.md` with a row per crate (PROTOCOL.md §14.4). A binary crate is `binary-cli`. A library crate is `library-core`. Do not add a root `workspace-root` file.

`crate.msrv` is that repo's own MSRV. Do not set a product toolchain to 1.99.1. That version is only the compiler that builds `cargo-tops`.

`parser-codec` stays only where the crate is a parser and the `laws` layer stays off. Turning the `laws` layer on for that class demands a fuzz job.

## Adopt with one command

`cargo tops adopt` and `cargo tops doctor` are not in a release yet; build `cargo-tops` from the kit's tree to use them. `adopt` writes protocol 1.6.0 and goes further than this floor: the `laws` layer and every tier 0 and tier 1 layer are on, under `enforce: ratchet`, so coverage, CRAP and mutation are judged. A repo that wants only the floor writes its instances as above.

At the workspace root:

1. `cargo tops adopt --plan` lists what would be written. It builds nothing, so which members would get a `test_filter` or a dated exemption is not verified.
2. `cargo tops adopt --yes --owner <who>` builds the tests, prints each class with its reason and each filter or exemption, writes, and stops with exit 1. `--class <package>=<class>` replaces a guess.
3. Commit what it lists, with the `git add ... && git commit` line it prints. It never commits, and the `lock_honesty` law refuses a lock git does not track at `HEAD`.
4. `cargo tops adopt --resume` gates each member, writes its baseline and gates again. It exits 0 when every gate is green. Commit the baselines.

On a quiet host the second gate can measure slightly differently, so `--resume` settles a second gate that failed only on coverage or CRAP: it keeps the lower coverage and the higher CRAP of the two gates, prints every metric that moved, and runs one confirmation gate, and a second failure leaves no baseline.

An instance or `.github/workflows/rust-tops.yml` that is already there stops `adopt` with exit 2 and nothing written; remove the files of an earlier hand adoption, or pass `--force` to replace those two kinds. `adopt` pins the kit's tool versions, and the exact toolchain from the members' `rust-version` (`1.89` means `1.89.0`; `rustup` counts `1.89` and `1.89.1` as other toolchains, so the one that is missing is named by its exact version in the install line), with its `clippy`, `rustfmt` and `llvm-tools-preview` components. A `rust-toolchain.toml` that is already there is held to the same: a toolchain it names that the host lacks is exit 3 with the install line, and nothing is installed. Every tool and component an enabled layer needs must be installed at its pin; otherwise `adopt` stops with exit 3 and the install command (`cargo install --locked <tool>@<version>`, or `rustup component add <component> --toolchain <toolchain>`), writing nothing. Interrupting step 2 (Ctrl-C) during the build or at its question can leave a `Cargo.lock` that was not there before.

`cargo tops init` has the same first-gate demand when the `laws` layer is on: commit `rust-tops.lock` and `Cargo.lock` before the gate.

In an instance that declares protocol 1.6.0, as `adopt` writes, a crate with no property or acceptance test takes a dated, owned exemption (PROTOCOL.md §19); a 1.5.0 instance gets no such excuse. The layer reports `exempt`, which does not fail the gate and counts for no law. A matching test that fails still fails.

## Doctor

Before the first gate, and when a gate stops on the environment, run `cargo tops doctor` at the repo root. It writes nothing and installs no toolchain. It judges the tools that the enabled layers at or below `--max-tier` (default 1) need, taken over the instance in that directory and, at a workspace root, every member's. Each instance is held to the nearest `rust-tops.lock` up to the workspace root. Other pins are listed as info, so a tool only a higher tier uses is no finding. It also reports the toolchain pin, a pin that is not a version, the base ref, a shallow clone, and relative links in the agent files that are not there, leave the repository or differ in letter case. `--json` prints one object.

Exit 0 is clean, 1 a repo finding, 2 a config or usage finding, 3 the environment; 2 wins over 3, and 3 over 1. With no instance anywhere it exits 2. When instances exist and none loads (an older protocol, say), it exits 2 and judges every pin.

## cargo-tops pin

`cargo-tops` 0.6.0 is not a dependency inside the product repo. On the build host:

```
cargo install cargo-tops --version 0.6.0 --locked
```

## CI operating systems

When a repo adds an OS, add Arch (Omarchy) and macOS first, then Nix, then Fedora, then Ubuntu. A green Ubuntu job that already exists stays. Do not delete it to match this order.

## MSRV

Each repo pins its own MSRV and tests that pin with the MSRV job. There is no single fleet compiler version.
