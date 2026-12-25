{
  description = "Rust-TOPS kit overlay: cargo-tops and the table of the laws its laws layer judges.";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    # The Nix-TOPS gate. Its nixpkgs is not made to follow ours: its tools stay on its own pin.
    nix-tops.url = "github:Hedronite/nix-tops/616cd22c7ab0acb56f2b4bfa8b905424bed745f6";
  };

  outputs =
    {
      self,
      nixpkgs,
      nix-tops,
    }:
    let
      inherit (nixpkgs) lib;

      systems = [
        "aarch64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];

      forAllSystems = f: lib.genAttrs systems (system: f system);

      pkgsFor =
        system:
        import nixpkgs {
          inherit system;
          overlays = [ self.overlays.default ];
        };

      devShellPackages =
        pkgs:
        let
          lockTools = import ./nix/lock-tools.nix { inherit lib pkgs; };
        in
        [
          pkgs.cargo-tops
          pkgs.rustc
          lockTools.cargo
          pkgs.clippy
          pkgs.rustfmt
          lockTools.cargo-nextest
          pkgs.cargo-llvm-cov
          pkgs.cargo-mutants
          lockTools.cargo-deny
          lockTools.nushell
        ];
    in
    {
      overlays.default = import ./nix/overlay.nix;

      packages = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
        in
        {
          inherit (pkgs) cargo-tops rust-tops-laws;
          default = pkgs.cargo-tops;
        }
      );

      apps = forAllSystems (system: {
        cargo-tops = {
          type = "app";
          program = lib.getExe self.packages.${system}.cargo-tops;
        };
        nixtops = nix-tops.apps.${system}.nixtops;
      });

      devShells = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
        in
        {
          default = pkgs.mkShell {
            packages = devShellPackages pkgs;
          };
        }
      );

      checks = lib.recursiveUpdate (nix-tops.lib.mkChecks { inherit self systems; }) (
        forAllSystems (
          system:
          let
            pkgs = pkgsFor system;
            lockSrc = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./rust-tops.lock
                ./rust-tops.yaml
              ];
            };
          in
          {
            cargo-tops = self.packages.${system}.cargo-tops;
            rust-tops-laws = self.packages.${system}.rust-tops-laws;

            # Fast local check that the shipped table names the laws of
            # laws/NAMES, in order. lean-spec is what checks the spec.
            law-catalog-names =
              pkgs.runCommand "rust-tops-law-catalog-names" { nativeBuildInputs = [ pkgs.jq ]; }
                ''
                  set -eu
                  pack=${self.packages.${system}.rust-tops-laws}/share/rust-tops/laws
                  jq -r '.laws[].law' "$pack/laws.json" >names
                  diff -u "$pack/NAMES" names
                  echo ok >"$out"
                '';

            # Verify devShell tools match rust-tops.lock inside the sandbox.
            devshell-lock-verify =
              pkgs.runCommand "rust-tops-devshell-lock-verify" { nativeBuildInputs = devShellPackages pkgs; }
                ''
                  set -eu
                  export HOME="$TMPDIR"
                  cargo-tops lock --verify --max-tier 1 --path ${lockSrc}
                  test "$(cargo nextest --version | awk 'NR == 1 {print $2}')" = "0.9.145"
                  test "$(cargo deny --version | awk 'NR == 1 {print $2}')" = "0.18.9"
                  test "$(cargo --version | awk 'NR == 1 {print $2}')" = "1.99.1"
                  test "$(nu --version)" = "0.108.0"
                  echo ok >"$out"
                '';
          }
        )
      );
    };
}
