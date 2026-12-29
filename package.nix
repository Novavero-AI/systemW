# systemw: the services of a whole Windows PC, declared in one file with the
# options of NixOS and run by Windows' Service Control Manager.
#
#   pkgs.systemw.system { services.openssh.enable = true; }
#
# is a generation, which `systemw switch` brings the PC to.  README.md says how
# it is used, and docs/systemw-spec.md what is to come.
{
  pkgs,
  rustPlatform,
  stdenv,
}:
let
  # A program from the crate in a folder, of which only what cargo reads is taken,
  # so that a change to a test or a page builds nothing.
  crate =
    src: args:
    rustPlatform.buildRustPackage (
      {
        version = "0.1.0";
        src = builtins.path {
          name = "${args.pname}-source";
          path = src;
          filter =
            path: _:
            let
              root = toString src;
              rest = builtins.substring (builtins.stringLength root + 1) (-1) (toString path);
            in
            builtins.elem (builtins.head (builtins.split "[/\\]" rest)) [
              "Cargo.toml"
              "Cargo.lock"
              "src"
            ];
        };
        cargoLock.lockFile = src + "/Cargo.lock";
      }
      // args
    );

  package = crate ./. {
    pname = "systemw";
    doCheck = true;
    meta = {
      description = "Services of a Windows PC, declared in Nix";
      group = "Programs";
      homepage = "https://github.com/Novavero-AI/nova-pkgs";
      mainProgram = "systemw";
    };
  };

  # The program the live tests and the example run as their services.
  mytest = crate ./tests/mytest { pname = "mytest"; };

  moduleSystem = import ../../../../lib/module-system.nix;

  # The generation of a configuration, which is a module: a set, a function or a
  # file.
  system =
    configuration:
    let
      evaluated = moduleSystem.evalModules {
        modules = [
          ./nix/services.nix
          ./nix/openssh.nix
          ./nix/nova-nix.nix
          { systemw.package = moduleSystem.mkDefault package; }
          configuration
        ];
        specialArgs = { inherit pkgs; };
      };
    in
    stdenv.mkDerivation {
      name = "systemw-generation";
      dontUnpack = true;
      manifest = builtins.toJSON evaluated.config.system.manifest;
      passAsFile = [ "manifest" ];
      # nova-nix writes the store's directory into a derivation's text with the
      # backslashes of Windows, which JSON takes for escapes.
      installPhase = ''
        forward=''${out//\\//}
        forward=''${forward%/*}
        backward=''${forward//\//\\}
        text=$(<"$manifestPath")
        mkdir -p "$out"
        printf '%s\n' "''${text//"$backward"/$forward}" > "$out/manifest.json"
      '';
      passthru = { inherit (evaluated) config options; };
    };
in
package // { inherit system mytest; }
