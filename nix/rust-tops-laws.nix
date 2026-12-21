{
  lib,
  stdenvNoCC,
}:

stdenvNoCC.mkDerivation {
  pname = "rust-tops-laws";
  version = "0.10.0";

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../conformance/laws.json
      ../laws/NAMES
    ];
  };

  dontConfigure = true;
  dontBuild = true;

  installPhase = ''
    runHook preInstall
    mkdir -p $out/share/rust-tops/laws
    cp conformance/laws.json laws/NAMES $out/share/rust-tops/laws/
    runHook postInstall
  '';

  meta = {
    description = "rust-tops law table (H-01..H-53), the verdicts the laws layer of protocol 1.1.0 judges by";
    homepage = "https://github.com/Hedronite/rust-tops";
    license = with lib.licenses; [
      mit
      asl20
    ];
  };
}
