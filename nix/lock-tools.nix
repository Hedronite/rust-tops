# Pinned official release binaries for the rust-tops.lock tools whose reported
# versions differ from the locked nixpkgs snapshot (nixpkgs cargo-1.99.1 prints
# `cargo 1.99.0`, so doctor needs the official 1.99.1 release). Plugin tools use
# static musl tarballs on Linux; upstream cargo musl is dynamically linked, so
# Linux cargo uses the official gnu tarball patched via autoPatchelfHook.
{
  lib,
  pkgs,
}:
let
  system = pkgs.stdenv.hostPlatform.system;

  mkPinnedBin =
    {
      pname,
      version,
      mainProgram,
      description,
      homepage,
      license,
      sources,
      sourceRoot ? null,
      binPath ? mainProgram,
      autoPatchelf ? false,
    }:
    let
      srcInfo = sources.${system} or (throw "${pname} ${version}: unsupported system ${system}");
    in
    pkgs.stdenvNoCC.mkDerivation (
      {
        inherit pname version;

        src = pkgs.fetchurl {
          inherit (srcInfo) url hash;
        };

        nativeBuildInputs = lib.optionals (autoPatchelf && pkgs.stdenv.hostPlatform.isLinux) [
          pkgs.autoPatchelfHook
        ];
        buildInputs = lib.optionals (autoPatchelf && pkgs.stdenv.hostPlatform.isLinux) [
          pkgs.stdenv.cc.cc.lib
        ];

        dontConfigure = true;
        dontBuild = true;

        installPhase = ''
          runHook preInstall
          install -Dm755 ${binPath} "$out/bin/${mainProgram}"
          runHook postInstall
        '';

        meta = {
          inherit
            description
            homepage
            license
            mainProgram
            ;
          platforms = builtins.attrNames sources;
        };
      }
      // lib.optionalAttrs (sourceRoot != null) { inherit sourceRoot; }
    );
in
{
  cargo = mkPinnedBin {
    pname = "cargo";
    version = "1.99.1";
    mainProgram = "cargo";
    binPath = "cargo/bin/cargo";
    autoPatchelf = true;
    description = "Rust package manager (pinned to rust-toolchain.toml 1.99.1)";
    homepage = "https://www.rust-lang.org/";
    license = with lib.licenses; [
      mit
      asl20
    ];
    sources = {
      x86_64-linux = {
        url = "https://static.rust-lang.org/dist/cargo-1.99.1-x86_64-unknown-linux-gnu.tar.gz";
        hash = "sha256-R7q8AoJH4mV3+KG/OQsR9Eetm3q5P1yaDdoHiTX8FJs=";
      };
      aarch64-linux = {
        url = "https://static.rust-lang.org/dist/cargo-1.99.1-aarch64-unknown-linux-gnu.tar.gz";
        hash = "sha256-IB2+rBeVcTuYrq4ETgFpXnCuLqPe1CaD685aihyQ+KY=";
      };
      aarch64-darwin = {
        url = "https://static.rust-lang.org/dist/cargo-1.99.1-aarch64-apple-darwin.tar.gz";
        hash = "sha256-tcx2NPkZlJw+XhMRI/gTQW3Ef2uAmlNx0S8fWTWVrhM=";
      };
    };
  };

  cargo-nextest = mkPinnedBin {
    pname = "cargo-nextest";
    version = "0.9.145";
    mainProgram = "cargo-nextest";
    description = "Next-generation test runner for Rust (pinned to rust-tops.lock)";
    homepage = "https://github.com/nextest-rs/nextest";
    license = with lib.licenses; [
      mit
      asl20
    ];
    sourceRoot = ".";
    sources = {
      x86_64-linux = {
        url = "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.145/cargo-nextest-0.9.145-x86_64-unknown-linux-musl.tar.gz";
        hash = "sha256-zTyFGU6LKK0mZ20of0Hw1rTUVs71vZRwDe9d6o4yiIM=";
      };
      aarch64-linux = {
        url = "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.145/cargo-nextest-0.9.145-aarch64-unknown-linux-musl.tar.gz";
        hash = "sha256-EDqPaLIPsB7l2vLrTAN7VKzlUKBKKI7jV2HF57A1ExE=";
      };
      aarch64-darwin = {
        url = "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-0.9.145/cargo-nextest-0.9.145-universal-apple-darwin.tar.gz";
        hash = "sha256-Uuyu209a+SZ+9+0CvJN9KhWpT/lstmMIDoExH3mMmQU=";
      };
    };
  };

  cargo-deny = mkPinnedBin {
    pname = "cargo-deny";
    version = "0.18.9";
    mainProgram = "cargo-deny";
    description = "Cargo plugin for linting dependencies (pinned to rust-tops.lock)";
    homepage = "https://github.com/EmbarkStudios/cargo-deny";
    license = with lib.licenses; [
      mit
      asl20
    ];
    sources = {
      x86_64-linux = {
        url = "https://github.com/EmbarkStudios/cargo-deny/releases/download/0.18.9/cargo-deny-0.18.9-x86_64-unknown-linux-musl.tar.gz";
        hash = "sha256-SR0E5MBdfJJYLj1A7JQSbFJHKlRjJqbSlHOlpOc7q9I=";
      };
      aarch64-linux = {
        url = "https://github.com/EmbarkStudios/cargo-deny/releases/download/0.18.9/cargo-deny-0.18.9-aarch64-unknown-linux-musl.tar.gz";
        hash = "sha256-i8ZcyfVXPhU4+RSiJ+h/cFhqUJIrc9De8o/9b3RRSlM=";
      };
      aarch64-darwin = {
        url = "https://github.com/EmbarkStudios/cargo-deny/releases/download/0.18.9/cargo-deny-0.18.9-aarch64-apple-darwin.tar.gz";
        hash = "sha256-oG5surPVH1GZfFu5hlgOQSe2WsMj0vNUU1vMoKXZtn8=";
      };
    };
  };

  nushell = mkPinnedBin {
    pname = "nushell";
    version = "0.108.0";
    mainProgram = "nu";
    description = "Modern shell for skill scripts (pinned to rust-tops.lock)";
    homepage = "https://github.com/nushell/nushell";
    license = lib.licenses.mit;
    sources = {
      x86_64-linux = {
        url = "https://github.com/nushell/nushell/releases/download/0.108.0/nu-0.108.0-x86_64-unknown-linux-musl.tar.gz";
        hash = "sha256-OjaV0/uq4VUyKeJjFD7gI1n3A++8mCuxtHXSdp1P9tk=";
      };
      aarch64-linux = {
        url = "https://github.com/nushell/nushell/releases/download/0.108.0/nu-0.108.0-aarch64-unknown-linux-musl.tar.gz";
        hash = "sha256-yYBfLzEVyoZzaOZ8zg3DtaE8oWWiU3JifTHIvH3ud3o=";
      };
      aarch64-darwin = {
        url = "https://github.com/nushell/nushell/releases/download/0.108.0/nu-0.108.0-aarch64-apple-darwin.tar.gz";
        hash = "sha256-IaEbTrgE9Lt85nuxjZDSJ4JNJx4Z6fiNoVczaRiIuRY=";
      };
    };
  };
}
