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
            packages = [
              pkgs.cargo-tops
              pkgs.rustc
              pkgs.cargo
              pkgs.clippy
              pkgs.rustfmt
            ];
          };
        }
      );

      checks = lib.recursiveUpdate (nix-tops.lib.mkChecks { inherit self systems; }) (
        forAllSystems (
          system:
          let
            pkgs = pkgsFor system;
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
          }
        )
      );
    };
}
