{ pkgs
, lib
}:
let
  manifest = (lib.importTOML ./Cargo.toml).package;
  workspaceManifest = (lib.importTOML ../../Cargo.toml).workspace.package;
in
pkgs.rustPlatform.buildRustPackage rec {
  pname = manifest.name;
  inherit (workspaceManifest) version;

  nativeBuildInputs = with pkgs; [
    pkg-config
    makeWrapper
  ];

  postInstall = ''
    wrapProgram $out/bin/${pname} \
      --prefix PATH : ${lib.makeBinPath [ pkgs.masscan pkgs.lftp ]}
  '';

  cargoBuildFlags = [ "--package" pname ];

  src = lib.sourceByRegex ../.. [
    "^Cargo.toml$"
    "^Cargo.lock$"
    "^packages.*$"
  ];

  cargoLock.lockFile = ../../Cargo.lock;
}
