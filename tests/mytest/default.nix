# The program the live tests and the example run as their services.
{ pkgs }:
pkgs.rustPlatform.buildRustPackage {
  pname = "mytest";
  version = "0.1.0";
  src = builtins.path {
    name = "mytest-source";
    path = ./.;
    filter = path: _: baseNameOf path != "target" && baseNameOf path != "default.nix";
  };
  cargoLock.lockFile = ./Cargo.lock;
}
