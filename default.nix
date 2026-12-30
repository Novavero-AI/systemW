# systemw from this checkout, built and set up by nova-pkgs' package of it:
#
#   import C:/path/to/systemW { pkgs = import C:/path/to/nova-pkgs { }; }
{ pkgs }:
pkgs.systemw.override {
  # Only what cargo reads, so that a change to a test or a page builds nothing.
  src = builtins.path {
    name = "systemw-source";
    path = ./.;
    filter =
      path: _:
      let
        rest = builtins.substring (builtins.stringLength (toString ./.) + 1) (-1) (toString path);
      in
      builtins.elem (builtins.head (builtins.split "[/\\]" rest)) [
        "Cargo.toml"
        "Cargo.lock"
        "src"
      ];
  };
  lockFile = ./Cargo.lock;
}
