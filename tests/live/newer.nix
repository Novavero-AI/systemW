# The services of on.nix, run by another build of systemw.
{ systemw, ... }:
systemw.system {
  imports = [ ../mytest.nix { services.mytest = { enable = true; port = 9321; }; } ];
  systemw.package = systemw.overrideAttrs (old: { postInstall = "mkdir -p $prefix/share; echo newer > $prefix/share/build"; doCheck = false; });
}
